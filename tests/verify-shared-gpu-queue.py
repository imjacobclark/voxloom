"""Exercise the real HTTP queue using fake GPU services and a shared lock."""
import fcntl
import importlib.util
import json
import os
import socket
from pathlib import Path
from tempfile import TemporaryDirectory
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.request import Request, urlopen


speech = Path(__file__).resolve().parents[1] / 'nix/voxloom-nixos/speech'


def load(name):
    spec = importlib.util.spec_from_file_location(name, speech / f'{name}.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


queue = load('ollama-queue')
fish = load('fish-proxy')
calls = []
loaded = False
ollama_models = [{'name': 'qwen3.5:9b'}]


class Backend(BaseHTTPRequestHandler):
    def reply(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == '/v1/models':
            return self.reply({'data': [{'loaded': loaded}]})
        if self.path == '/api/ps':
            return self.reply({'models': ollama_models})
        self.reply({'models': []})

    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        calls.append((self.path, payload))
        if payload.get('keep_alive') == 0:
            ollama_models.clear()
        self.send_response(200)
        self.send_header('Content-Type', 'application/x-ndjson')
        self.end_headers()
        self.wfile.write(b'{"response":"first","done":false}\n')
        self.wfile.flush()
        self.wfile.write(b'{"response":"second","done":true}\n')

    def log_message(self, *_args):
        pass


def start(server):
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def chat(server, options):
    request = Request(f'http://127.0.0.1:{server.server_port}/api/chat',
                      data=json.dumps({'model': 'qwen3.5:9b', 'options': options}).encode(),
                      headers={'Content-Type': 'application/json'})
    with urlopen(request, timeout=10) as response:
        return [json.loads(line) for line in response]


with TemporaryDirectory() as directory:
    lock_path = str(Path(directory) / 'gpu.lock')
    backend = start(ThreadingHTTPServer(('127.0.0.1', 0), Backend))
    notebook = start(queue.create_server(0, backend.server_port, backend.server_port, lock_path, 32768))
    public = start(queue.create_server(0, backend.server_port, backend.server_port, lock_path))
    try:
        with open(lock_path, 'a') as lease:
            fcntl.flock(lease, fcntl.LOCK_EX)
            result = []
            request_thread = threading.Thread(target=lambda: result.extend(chat(notebook, {'num_ctx': 262144})))
            request_thread.start()
            time.sleep(0.2)
            assert not calls, 'Notebook generation bypassed the shared GPU lease'
            with urlopen(f'http://127.0.0.1:{public.server_port}/api/tags') as response:
                assert response.status == 200
        request_thread.join(10)
        assert result[-1]['done'] is True
        assert calls[-1][1]['options']['num_ctx'] == 32768
        assert calls[-1][1]['think'] is False
        assert chat(notebook, {'num_ctx': 4096})[-1]['done']
        assert calls[-1][1]['options']['num_ctx'] == 4096
        assert chat(public, {'num_ctx': 65536})[-1]['done']
        assert calls[-1][1]['options']['num_ctx'] == 65536
        assert 'think' not in calls[-1][1]

        count = len(calls)
        with open(lock_path, 'a') as lease:
            fcntl.flock(lease, fcntl.LOCK_EX)
            body = json.dumps({'model':'abandoned'}).encode()
            with socket.create_connection(('127.0.0.1', public.server_port)) as client:
                client.sendall(f'POST /api/chat HTTP/1.1\r\nHost: localhost\r\nContent-Length: {len(body)}\r\n\r\n'.encode() + body)
                time.sleep(0.2)
            time.sleep(0.2)
        time.sleep(0.2)
        assert len(calls) == count, 'Abandoned queued request reached the GPU backend'
        assert chat(public, {})[-1]['done']

        loaded = True
        count = len(calls)
        request_thread = threading.Thread(target=lambda: chat(public, {}))
        request_thread.start()
        time.sleep(0.25)
        assert len(calls) == count, 'Ollama began inference with a loaded Fish model'
        loaded = False
        request_thread.join(10)
        assert len(calls) == count + 1

        os.environ['OLLAMA_BACKEND_PORT'] = str(backend.server_port)
        assert fish.release_ollama()
        assert not ollama_models
        assert calls[-1] == ('/api/generate', {'model': 'qwen3.5:9b', 'keep_alive': 0})
        print('Shared GPU lease, Fish eviction, scoped context limit, Ollama eviction and streamed response verified')
    finally:
        for server in (notebook, public, backend):
            server.shutdown()

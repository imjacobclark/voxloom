"""Serialize local Ollama inference with the Fish GPU router.

The public listener preserves the Ollama API, including streaming responses.
The separate Notebook listener bounds its context allocation for production jobs.
"""
import fcntl
import http.client
import json
import os
import select
import threading
import time
from contextlib import nullcontext
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit


INFERENCE_PATHS = {
    '/api/chat', '/api/generate', '/api/embed', '/api/embeddings',
    '/v1/chat/completions', '/v1/completions', '/v1/embeddings', '/v1/responses',
}
HOP_HEADERS = {'connection', 'keep-alive', 'proxy-authenticate', 'proxy-authorization',
               'te', 'trailer', 'transfer-encoding', 'upgrade', 'expect'}
TIMEOUT = 604800


def fish_models(port):
    connection = http.client.HTTPConnection('127.0.0.1', port, timeout=5)
    try:
        connection.request('GET', '/v1/models')
        response = connection.getresponse()
        if response.status != 200:
            raise OSError(f'Fish models returned HTTP {response.status}')
        return json.loads(response.read())['data']
    except ConnectionRefusedError:
        # A stopped worker cannot have a resident model.
        return []
    finally:
        connection.close()


def wait_for_fish(port):
    deadline = time.monotonic() + 120
    while True:
        try:
            if not any(model.get('loaded') for model in fish_models(port)):
                return
        except (OSError, ValueError, KeyError, http.client.HTTPException):
            pass
        if time.monotonic() >= deadline:
            raise TimeoutError('Fish Audio did not release its GPU model')
        time.sleep(2)


def bounded_request(body, context_limit):
    request = json.loads(body)
    if 'qwen' in request.get('model', '').lower():
        request['think'] = False
    options = request.get('options') or {}
    request['options'] = options
    requested = options.get('num_ctx')
    options['num_ctx'] = min(requested, context_limit) if isinstance(requested, int) and requested > 0 else context_limit
    return json.dumps(request).encode()


class Handler(BaseHTTPRequestHandler):
    # Close-delimited responses also preserve streaming NDJSON and SSE from
    # Ollama without forwarding its upstream chunked transfer framing.
    protocol_version = 'HTTP/1.0'

    def chunks(self):
        if self.headers.get('Transfer-Encoding', '').lower() == 'chunked':
            while True:
                size = int(self.rfile.readline().split(b';', 1)[0], 16)
                if size == 0:
                    while self.rfile.readline().strip():
                        pass
                    return
                yield from self.read_chunks(size)
                self.rfile.read(2)
        else:
            yield from self.read_chunks(int(self.headers.get('Content-Length', '0')))

    def read_chunks(self, size):
        while size:
            chunk = self.rfile.read(min(size, 65536))
            if not chunk:
                raise OSError('Incomplete request body')
            size -= len(chunk)
            yield chunk

    def client_disconnected(self):
        # Linux reports a peer's FIN even if request bytes remain buffered.
        # Skip abandoned queued requests before allocating any GPU resources.
        closed = select.POLLRDHUP | select.POLLHUP | select.POLLERR
        poller = select.poll()
        poller.register(self.connection, closed)
        return any(events & closed for _, events in poller.poll(0))

    def proxy(self):
        route = urlsplit(self.path).path
        inference = self.command == 'POST' and route in INFERENCE_PATHS
        headers = {key: value for key, value in self.headers.items() if key.lower() not in HOP_HEADERS | {'host'}}
        body = self.chunks() if self.headers.get('Content-Length') or self.headers.get('Transfer-Encoding') else None
        if self.server.context_limit and route in {'/api/chat', '/api/generate'} and inference:
            try:
                body = bounded_request(b''.join(body or ()), self.server.context_limit)
            except (TypeError, ValueError, AttributeError):
                self.send_error(400, 'Invalid Ollama JSON request')
                return
            headers = {key: value for key, value in headers.items() if key.lower() != 'content-length'}
            headers['Content-Length'] = str(len(body))
        lock = open(self.server.lock_path, 'a') if inference else nullcontext()
        with lock as lease:
            if inference:
                fcntl.flock(lease, fcntl.LOCK_EX)
                if self.client_disconnected():
                    return
                try:
                    wait_for_fish(self.server.fish_port)
                except TimeoutError as error:
                    if not self.client_disconnected():
                        self.send_error(503, str(error))
                    return
                if self.client_disconnected():
                    return
            connection = http.client.HTTPConnection('127.0.0.1', self.server.backend_port, timeout=TIMEOUT)
            response_started = False
            try:
                connection.request(self.command, self.path, body=body, headers=headers)
                response = connection.getresponse()
                self.send_response(response.status)
                for key, value in response.getheaders():
                    if key.lower() not in HOP_HEADERS | {'server', 'date'}:
                        self.send_header(key, value)
                self.end_headers()
                response_started = True
                connected = True
                while chunk := response.read1(65536):
                    if connected:
                        try:
                            self.wfile.write(chunk)
                            self.wfile.flush()
                        except (BrokenPipeError, ConnectionResetError):
                            # Retain the lease until the backend completes even
                            # when its client disconnects mid-generation.
                            connected = False
            except (OSError, http.client.HTTPException):
                if not response_started:
                    self.send_error(502, 'Ollama backend unavailable')
            finally:
                connection.close()

    do_GET = do_POST = do_HEAD = do_DELETE = do_PUT = do_OPTIONS = proxy


def create_server(port, backend_port, fish_port, lock_path, context_limit=0):
    server = ThreadingHTTPServer(('127.0.0.1', port), Handler)
    server.backend_port = backend_port
    server.fish_port = fish_port
    server.lock_path = lock_path
    server.context_limit = context_limit
    return server


if __name__ == '__main__':
    backend = int(os.environ['OLLAMA_BACKEND_PORT'])
    fish = int(os.environ['FISH_BACKEND_PORT'])
    lock = os.environ['FISH_GPU_LOCK']
    notebook = create_server(int(os.environ['OLLAMA_NOTEBOOK_PORT']), backend, fish, lock,
                             int(os.environ['OLLAMA_NOTEBOOK_CONTEXT']))
    threading.Thread(target=notebook.serve_forever, daemon=True).start()
    create_server(int(os.environ['OLLAMA_QUEUE_PORT']), backend, fish, lock).serve_forever()

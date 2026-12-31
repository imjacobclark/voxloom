"""Test cloud speech request routing without spending OpenRouter credits."""
import importlib.util
import io
import json
import os
from pathlib import Path
import struct
import tempfile
import threading
from types import SimpleNamespace
from urllib.request import Request, urlopen
from urllib.error import HTTPError
import wave

path = Path(__file__).resolve().parents[1] / 'nix/voxloom-nixos/speech/fish-proxy.py'
spec = importlib.util.spec_from_file_location('fish_proxy', path)
fish = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fish)

with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    status = root / 'reset-status.json'
    status.write_text(json.dumps({'state':'completed','mode':'turbo'}))
    (root/'openrouter-key').write_text('fixture-key')
    for voice in ('studio_host_a','studio_host_b'):
        (root/(voice+'.wav')).write_bytes(voice.encode())
    os.environ.update(VOXLOOM_RESET_STATUS=str(status), CREDENTIALS_DIRECTORY=directory,
                      FISH_VOICES=directory, FISH_STUDIO_REFERENCE_TEXT='Synthetic reference', FFMPEG='fixture')
    requests = []
    def fake_open(request, timeout):
        payload = json.loads(request.data)
        assert request.full_url == 'https://openrouter.ai/api/v1/audio/speech'
        assert request.headers['Authorization'] == 'Bearer fixture-key'
        assert payload['model'] == 'fish-audio/s2-pro'
        assert payload['response_format'] == 'mp3'
        assert len(payload['input_references']) == 2
        requests.append(payload)
        return io.BytesIO(b'fake mp3')
    fish.urlopen = fake_open
    fish.subprocess.run = lambda *args, **kwargs: SimpleNamespace(stdout=struct.pack('<hhh',1,2,3))
    result = fish.render_cloud('<|speaker:0|>[excited] First.<|speaker:1|>Second.', 'studio_host_a',['studio_host_a','studio_host_b'])
    assert result[0] == 200
    with wave.open(io.BytesIO(result[2]), 'rb') as audio:
        assert audio.getnframes() == 6 and audio.getframerate() == 24000
    assert sorted(request['input'] for request in requests) == ['Second.','[excited] First.']
    assert len({r['input_references'][0]['input_audio']['data'] for r in requests}) == 2

    # Public/local listener cannot dispatch the paid model, even in Turbo Mode.
    server = fish.ThreadingHTTPServer(('127.0.0.1',0),fish.Handler)
    threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        request = Request(f'http://127.0.0.1:{server.server_port}/v1/audio/speech',json.dumps({'model':'fish-audio/s2-pro','input':'test'}).encode(),{'Content-Type':'application/json'})
        try:
            urlopen(request,timeout=2)
            raise AssertionError('Public listener accepted paid speech')
        except HTTPError as error:
            assert error.code == 400
    finally:
        server.shutdown()
    assert len(requests) == 2
    status.write_text(json.dumps({'state':'completed','mode':'local'}))
    assert fish.render_cloud('No charge','studio_host_a',None)[0] == 409
    assert len(requests) == 2
    print('Verified private Turbo dispatch, distinct synthetic voices, WAV output and local-mode rejection without paid requests.')

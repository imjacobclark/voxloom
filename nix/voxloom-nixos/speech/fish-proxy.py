import http.client
import base64
import fcntl
import io
import json
import os
import re
import subprocess
import threading
import time
import wave
import uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.request import Request, urlopen
from urllib.error import HTTPError
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


PORT = int(os.environ.get("FISH_PORT", "8890"))
GPU_PORT = PORT + 1
CPU_PORT = PORT + 2
GPU_MIN_FREE_MIB = int(os.environ.get("FISH_GPU_MIN_FREE_MIB", "8192"))
GPU_WAIT_SECONDS = 75
GPU_ONLY = os.environ.get("FISH_GPU_ONLY") == "1"
GPU_IDLE_SECONDS = 60
INFERENCE_TIMEOUT_SECONDS = 172800
MAX_REQUEST_BYTES = 1024 * 1024
MAX_GPU_TEXT_BYTES = int(os.environ.get('FISH_MAX_TEXT_BYTES', '600'))
LEGACY_VOICES = ('af_heart', 'am_michael')
STUDIO_VOICES = ('studio_host_a', 'studio_host_b', 'studio_narrator')
VOICES = LEGACY_VOICES + STUDIO_VOICES
TURBO_MODEL = 'fish-audio/s2-pro'
generation_lock = threading.Lock()
last_gpu_use = 0.0


def reference_text(voice):
    if voice in STUDIO_VOICES:
        return os.environ['FISH_STUDIO_REFERENCE_TEXT']
    return os.environ['FISH_REFERENCE_TEXT']


def available_gpu_memory():
    try:
        result = subprocess.run(
            [os.environ["NVIDIA_SMI"], "-i", os.environ["FISH_GPU_UUID"],
             "--query-gpu=memory.free", "--format=csv,noheader,nounits"],
            capture_output=True, text=True, timeout=5, check=True,
        )
        return int(result.stdout.strip())
    except (OSError, subprocess.SubprocessError, ValueError):
        return None


def gpu_available(deadline=None):
    # A successful request means the loaded model already fits. The GPU lease
    # prevents concurrent Ollama allocations and render_gpu handles OOM recovery.
    if last_gpu_use and time.monotonic() - last_gpu_use < GPU_IDLE_SECONDS - 5:
        return True
    if deadline is None:
        deadline = time.monotonic() + (INFERENCE_TIMEOUT_SECONDS if GPU_ONLY else GPU_WAIT_SECONDS)
    while True:
        free = available_gpu_memory()
        if free is None and not GPU_ONLY:
            return False
        if free is not None and free >= GPU_MIN_FREE_MIB:
            return True
        if time.monotonic() >= deadline:
            return False
        time.sleep(5)


def upstream(port, method, path, body=None, content_type="application/json"):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=INFERENCE_TIMEOUT_SECONDS if method == "POST" else 10)
    try:
        headers = {"Content-Type": content_type} if body is not None else {}
        connection.request(method, path, body=body, headers=headers)
        response = connection.getresponse()
        return response.status, response.getheader("Content-Type", "application/octet-stream"), response.read()
    except (OSError, http.client.HTTPException):
        return 502, "application/json", b'{"error":"Fish Audio worker unavailable"}'
    finally:
        connection.close()


def memory_error(result):
    return result[0] >= 500 and any(marker in result[2].lower() for marker in (
        b"out of memory", b"failed to allocate", b"allocation failed", b"cudamalloc",
    ))


def release_ollama():
    """Evict idle LLMs while holding the shared inference lease."""
    port = os.environ.get('OLLAMA_BACKEND_PORT')
    if not port:
        return True
    try:
        status, _, body = upstream(int(port), 'GET', '/api/ps')
        if status != 200:
            return status == 502 and available_gpu_memory() is not None
        for model in json.loads(body)['models']:
            request = json.dumps({'model': model['name'], 'keep_alive': 0}).encode()
            status, _, _ = upstream(int(port), 'POST', '/api/generate', request)
            if status != 200:
                return False
        return True
    except (ValueError, KeyError):
        return False


def split_input(text):
    if not isinstance(text, str) or len(text) < 40:
        return None
    # Prefer a sentence or clause boundary near the midpoint; otherwise use a word boundary.
    midpoint = len(text) // 2
    tags = list(re.finditer(r'<\|speaker:\d+\|>|\[[^\]]+\]', text))
    boundaries = [tag.start() for tag in tags if tag.group().startswith('<|speaker:') and tag.start() > 0]
    if boundaries:
        cut = min(boundaries, key=lambda index: abs(index - midpoint))
        return text[:cut].strip(), text[cut:].strip()
    def safe(index):
        return not any(tag.start() < index < tag.end() for tag in tags)
    candidates = [index + 1 for index, char in enumerate(text) if char in ".!?;:" and midpoint // 2 <= index <= midpoint * 3 // 2 and safe(index + 1)]
    if not candidates:
        candidates = [index for index, char in enumerate(text) if char.isspace() and midpoint // 2 <= index <= midpoint * 3 // 2 and safe(index)]
    if not candidates:
        return None
    cut = min(candidates, key=lambda index: abs(index - midpoint))
    continuation = next((tag.group() for tag in reversed(tags) if tag.group().startswith('<|speaker:') and tag.start() < cut), '')
    return text[:cut].strip(), (continuation + text[cut:].strip()).strip()


def join_wav(parts):
    output = io.BytesIO()
    with wave.open(output, "wb") as target:
        for index, part in enumerate(parts):
            with wave.open(io.BytesIO(part), "rb") as source:
                if index == 0:
                    target.setparams(source.getparams())
                elif (source.getnchannels(), source.getsampwidth(), source.getframerate(), source.getcomptype()) != (target.getnchannels(), target.getsampwidth(), target.getframerate(), target.getcomptype()):
                    raise ValueError("Fish Audio returned incompatible WAV formats")
                target.writeframes(source.readframes(source.getnframes()))
    return 200, "audio/wav", output.getvalue()


def render_pieces(payload, pieces, deadline):
    audio = []
    for piece in pieces:
        segment = render_gpu(json.dumps({**payload, "input": piece}).encode(), deadline)
        if segment[0] != 200:
            return segment
        audio.append(segment[2])
    try:
        return join_wav(audio)
    except (ValueError, wave.Error, EOFError):
        return 502, "application/json", b'{"error":"Fish Audio WAV concatenation failed"}'


def render_gpu(body, deadline):
    global last_gpu_use
    payload = json.loads(body)
    text = payload.get("input")
    # The DAC graph grows with generated duration. Bound each inference and
    # reassemble the original speech request in order before returning it.
    pieces = split_input(text) if isinstance(text, str) and len(text.encode('utf-8')) > MAX_GPU_TEXT_BYTES else None
    if pieces and all(pieces):
        return render_pieces(payload, pieces, deadline)
    failures = 0
    while gpu_available(deadline):
        result = upstream(GPU_PORT, "POST", "/v1/audio/speech", body)
        last_gpu_use = time.monotonic() if result[0] == 200 else 0.0
        worker_unavailable = result[0] == 502 and b"worker unavailable" in result[2]
        # The native server sometimes returns a generic 500 after a CUDA
        # allocation failure, with the actual error only in its journal.
        if result[0] < 500:
            return result
        # A CUDA allocation failure can terminate the backend before it returns
        # an HTTP error. Both cases deserve the same bounded recovery.
        pieces = split_input(text) if memory_error(result) or worker_unavailable or result[0] == 500 else None
        if pieces and all(pieces):
            return render_pieces(payload, pieces, deadline)
        failures += 1
        if failures >= 3:
            return result
        print(f"Fish CUDA request failed with HTTP {result[0]}; waiting for model eviction before retry", flush=True)
        time.sleep(min(GPU_IDLE_SECONDS + 5, max(0, deadline - time.monotonic())))
    return 503, "application/json", b'{"error":"Timed out waiting for Fish Audio GPU capacity"}'


def render(body):
    global last_gpu_use
    with generation_lock:
        if GPU_ONLY:
            # The audiobook runner takes the same lock for its native GPU worker.
            with open(os.environ["FISH_GPU_LOCK"], "a") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                if not release_ollama():
                    return 503, 'application/json', b'{"error":"Unable to release idle Ollama models"}'
                return render_gpu(body, time.monotonic() + INFERENCE_TIMEOUT_SECONDS)
        if gpu_available():
            result = upstream(GPU_PORT, "POST", "/v1/audio/speech", body)
            if result[0] < 500:
                if result[0] == 200:
                    last_gpu_use = time.monotonic()
                return result
            last_gpu_use = 0.0
        return upstream(CPU_PORT, "POST", "/v1/audio/speech", body)


def turbo_enabled(job):
    try:
        if str(uuid.UUID(job)) != job:
            return False
        state = json.loads((Path(os.environ['VOXLOOM_WORK_ROOT']) / job / 'generation-mode.json').read_text())
        return state.get('mode') == 'turbo' and bool(state.get('turbo_model_id'))
    except (OSError, KeyError, ValueError, TypeError, AttributeError):
        return False


def cloud_turn(text, voice, job):
    """Use one synthetic reference per turn; Fish cannot combine cloned references."""
    if not turbo_enabled(job):
        raise ValueError('Turbo Mode is no longer active')
    reference = Path(os.environ['FISH_VOICES']) / (voice + '.wav')
    key = (Path(os.environ['CREDENTIALS_DIRECTORY']) / 'openrouter-key').read_text().strip()
    payload = {'model': TURBO_MODEL, 'input': text, 'response_format': 'mp3',
               'provider': {'only': ['fish-audio']},
               'input_references': [{'type':'input_audio','input_audio':{'data':'data:audio/wav;base64,' + base64.b64encode(reference.read_bytes()).decode()}},
                                    {'type':'text','text':reference_text(voice)}]}
    request = Request('https://openrouter.ai/api/v1/audio/speech', json.dumps(payload).encode(),
                      {'Authorization':'Bearer ' + key, 'Content-Type':'application/json'})
    with urlopen(request, timeout=300) as response:
        mp3 = response.read(32*1024*1024 + 1)
    if not mp3 or len(mp3) > 32*1024*1024:
        raise ValueError('Invalid cloud speech length')
    pcm = subprocess.run([os.environ['FFMPEG'], '-nostdin', '-v', 'error', '-i', 'pipe:0', '-ac', '1', '-ar', '24000', '-f', 's16le', 'pipe:1'], input=mp3, capture_output=True, check=True, timeout=120).stdout
    output = io.BytesIO()
    with wave.open(output, 'wb') as target:
        target.setparams((1, 2, 24000, 0, 'NONE', 'not compressed'))
        target.writeframes(pcm)
    return output.getvalue()


def render_cloud(text, voice, voices, job):
    if not turbo_enabled(job):
        return 409, 'application/json', b'{"error":"Turbo Mode is not active"}'
    if voices:
        parts = re.split(r'<\|speaker:(\d+)\|>', text)
        turns = [(parts[i+1].strip(), voices[int(parts[i])]) for i in range(1,len(parts),2) if parts[i+1].strip()]
    else:
        turns = [(text, voice)]
    if not turns:
        return 400, 'application/json', b'{"error":"No speech turns"}'
    try:
        with ThreadPoolExecutor(max_workers=4) as executor:
            audio = list(executor.map(lambda turn: cloud_turn(*turn, job), turns))
        return join_wav(audio)
    except HTTPError as error:
        return error.code, 'application/json', json.dumps({'error': f'OpenRouter Fish returned HTTP {error.code}'}).encode()
    except (OSError, ValueError, subprocess.SubprocessError, wave.Error):
        return 502, 'application/json', b'{"error":"OpenRouter Fish speech request failed"}'


class Handler(BaseHTTPRequestHandler):
    def send_result(self, status, content_type, body):
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def error(self, status, message):
        self.send_result(status, "application/json", json.dumps({"error": message}).encode())

    def do_GET(self):
        result = upstream(GPU_PORT, "GET", self.path)
        if result[0] >= 500 and not GPU_ONLY:
            result = upstream(CPU_PORT, "GET", self.path)
        self.send_result(*result)

    def do_POST(self):
        if self.path == "/v1/audio/verify":
            return self.verify_audio()
        if self.path != "/v1/audio/speech":
            self.error(404, "Unknown speech endpoint")
            return
        try:
            size = int(self.headers.get("Content-Length", "0"))
            if not 0 < size <= MAX_REQUEST_BYTES:
                self.error(413, "Invalid request size")
                return
            body = json.loads(self.rfile.read(size))
        except (ValueError, UnicodeError):
            self.error(400, "Invalid speech request")
            return
        if not isinstance(body, dict) or body.get("stream") or body.get("stream_format"):
            self.error(400, "Only offline JSON speech requests are supported")
            return
        output_format = body.get("response_format", "mp3")
        if output_format not in ("wav", "mp3"):
            self.error(400, "Use wav or mp3 for response_format")
            return
        turbo = getattr(self.server, 'turbo', False)
        if body.get("model") != (TURBO_MODEL if turbo else "fish_audio_s2_pro"):
            self.error(400, f"Use model {TURBO_MODEL if turbo else 'fish_audio_s2_pro'}")
            return
        voices = body.get("voices")
        if body.get("voice") not in (None, "", *VOICES) or "voice_ref" in body or "reference_text" in body or "options" in body:
            self.error(400, "Choose one of the configured synthetic voices")
            return
        voice = body.get("voice") or "af_heart"
        text = body.get("input")
        if not isinstance(text, str) or not text.strip():
            self.error(400, "Input must be nonempty text")
            return
        if voices is not None:
            if not isinstance(voices, list) or not 1 <= len(voices) <= 2 or any(v not in VOICES for v in voices):
                self.error(400, "Choose one or two configured synthetic voices")
                return
            tags = re.findall(r'<\|speaker:(\d+)\|>', text)
            if not re.match(r'<\|speaker:\d+\|>', text) or any(int(tag) >= len(voices) for tag in tags):
                self.error(400, "Speaker tags must reference the configured voice list")
                return
        if turbo:
            status, content_type, audio = render_cloud(text, voice, voices, body.get('voxloom_job'))
        else:
            body = {
                "model": "fish_audio_s2_pro",
                "input": text,
                "response_format": "wav",
                "voice_ref": {"type": "path", "path": os.path.join(os.environ["FISH_VOICES"], voice + ".wav")},
                "reference_text": reference_text(voice),
            }
            if voices is not None:
                del body["voice_ref"]
                del body["reference_text"]
                body["options"] = {"multi_reference_cond": [{"audio": os.path.join(os.environ["FISH_VOICES"], v + ".wav"), "text": reference_text(v)} for v in voices], "text_chunk_mode": "tag_aware"}
            status, content_type, audio = render(json.dumps(body).encode())
        if status == 200 and output_format == "mp3":
            try:
                audio = subprocess.run(
                    [os.environ["FFMPEG"], "-nostdin", "-v", "error", "-i", "pipe:0", "-f", "mp3", "pipe:1"],
                    input=audio, capture_output=True, check=True, timeout=3600,
                ).stdout
            except (OSError, subprocess.SubprocessError):
                self.error(502, "Fish Audio MP3 conversion failed")
                return
            content_type = "audio/mpeg"
        self.send_result(status, content_type, audio)

    def verify_audio(self):
        if os.environ.get("FISH_QUALITY_CHECK") != "1":
            return self.error(404, "Speech verification is disabled")
        try:
            size = int(self.headers.get("Content-Length", "0"))
            if not 0 < size <= 32 * 1024 * 1024:
                return self.error(413, "Invalid verification request size")
            request = json.loads(self.rfile.read(size))
            wav = base64.b64decode(request["audio"], validate=True)
            with wave.open(io.BytesIO(wav), "rb") as decoded:
                if decoded.getnframes() / decoded.getframerate() > 180:
                    return self.error(400, "Verification is limited to three minutes per clip")
        except (ValueError, KeyError, TypeError, wave.Error, EOFError):
            return self.error(400, "Invalid WAV verification input")
        boundary = "voxloom-" + os.urandom(12).hex()
        body = (f'--{boundary}\r\nContent-Disposition: form-data; name="model"\r\n\r\nvoxloom_asr\r\n'
                f'--{boundary}\r\nContent-Disposition: form-data; name="file"; filename="speech.wav"\r\nContent-Type: audio/wav\r\n\r\n').encode() + wav + f'\r\n--{boundary}--\r\n'.encode()
        with generation_lock, open(os.environ["FISH_GPU_LOCK"], "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            if not release_ollama():
                return self.error(503, 'Unable to release idle Ollama models')
            if not gpu_available(time.monotonic() + INFERENCE_TIMEOUT_SECONDS):
                return self.error(503, "Timed out waiting for verification GPU")
            result = upstream(GPU_PORT, "POST", "/v1/audio/transcriptions", body, f"multipart/form-data; boundary={boundary}")
        self.send_result(*result)


if __name__ == "__main__":
    if os.getenv('FISH_TURBO_PORT'):
        turbo = ThreadingHTTPServer(('127.0.0.1', int(os.environ['FISH_TURBO_PORT'])), Handler)
        turbo.turbo = True
        threading.Thread(target=turbo.serve_forever, daemon=True).start()
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()

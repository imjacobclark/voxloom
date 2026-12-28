import http.client
import fcntl
import json
import os
import subprocess
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


PORT = int(os.environ.get("FISH_PORT", "8890"))
GPU_PORT = PORT + 1
CPU_PORT = PORT + 2
GPU_MIN_FREE_MIB = 8192
GPU_WAIT_SECONDS = 75
GPU_ONLY = os.environ.get("FISH_GPU_ONLY") == "1"
GPU_IDLE_SECONDS = 60
INFERENCE_TIMEOUT_SECONDS = 172800
MAX_REQUEST_BYTES = 1024 * 1024
generation_lock = threading.Lock()
last_gpu_use = 0.0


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


def gpu_available():
    if last_gpu_use and time.monotonic() - last_gpu_use < GPU_IDLE_SECONDS - 5:
        return True
    deadline = time.monotonic() + GPU_WAIT_SECONDS
    while True:
        free = available_gpu_memory()
        if free is None and not GPU_ONLY:
            return False
        if free is not None and free >= GPU_MIN_FREE_MIB:
            return True
        if not GPU_ONLY and time.monotonic() >= deadline:
            return False
        time.sleep(5)


def upstream(port, method, path, body=None):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=INFERENCE_TIMEOUT_SECONDS if method == "POST" else 10)
    try:
        headers = {"Content-Type": "application/json"} if body is not None else {}
        connection.request(method, path, body=body, headers=headers)
        response = connection.getresponse()
        return response.status, response.getheader("Content-Type", "application/octet-stream"), response.read()
    except (OSError, http.client.HTTPException):
        return 502, "application/json", b'{"error":"Fish Audio worker unavailable"}'
    finally:
        connection.close()


def render(body):
    global last_gpu_use
    with generation_lock:
        if GPU_ONLY:
            # The audiobook runner takes the same lock for its native GPU worker.
            with open(os.environ["FISH_GPU_LOCK"], "a") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                gpu_available()
                result = upstream(GPU_PORT, "POST", "/v1/audio/speech", body)
                last_gpu_use = time.monotonic() if result[0] == 200 else 0.0
                return result
        if gpu_available():
            result = upstream(GPU_PORT, "POST", "/v1/audio/speech", body)
            if result[0] < 500:
                if result[0] == 200:
                    last_gpu_use = time.monotonic()
                return result
            last_gpu_use = 0.0
        return upstream(CPU_PORT, "POST", "/v1/audio/speech", body)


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
        if body.get("model") != "fish_audio_s2_pro":
            self.error(400, "Use model fish_audio_s2_pro")
            return
        if body.get("voice") not in (None, "", "af_heart", "am_michael") or "voice_ref" in body or "reference_text" in body:
            self.error(400, "Choose one of the configured synthetic voices: af_heart or am_michael")
            return
        voice = body.get("voice") or "af_heart"
        body = {
            "model": "fish_audio_s2_pro",
            "input": body.get("input"),
            "response_format": "wav",
            "voice_ref": {"type": "path", "path": os.path.join(os.environ["FISH_VOICES"], voice + ".wav")},
            "reference_text": os.environ["FISH_REFERENCE_TEXT"],
        }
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


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()

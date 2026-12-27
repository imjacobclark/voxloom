# Configuration reference

Voxloom reads one TOML file (`voxloom serve -c FILE` or `VOXLOOM_CONFIG`). Unknown keys are rejected. Validate with
`voxloom check-config -c FILE`. Examples live in [`config/examples`](../../config/examples).

Secrets are **references**: `{ file = "/path" }` (for example a systemd credential) or `{ env = "NAME" }`. Never inline.

| Section | Key | Default | Notes |
| --- | --- | --- | --- |
| `[server]` | `bind` | `127.0.0.1:8787` | Loopback or LAN interface; non-loopback requires `[auth].token` |
| | `public_base_url` | unset | External URL behind a reverse proxy |
| | `allowed_origins` | `[]` | Explicit CORS origins; `*` is rejected |
| | `request_timeout_secs`, `max_body_bytes` | 60, 1 MiB | |
| `[auth]` | `token` | unset | Bearer token secret reference |
| | `allow_unauthenticated_non_loopback` | `false` | Only behind an authenticating reverse proxy |
| `[storage]` | `data_dir` | required, absolute | SQLite database lives here |
| | `work_dir` | `<data_dir>/work` | Per-job scratch and output |
| | `max_ebook_bytes` | 200 MiB | |
| `[worker]` | `concurrency` | 1 | Parallel jobs (1–64); size to GPU/CPU/RAM |
| | `poll_interval_secs` | 5 | |
| | `max_attempts`, `retry_base_secs`, `retry_max_secs` | 3, 30, 3600 | Exponential backoff |
| | `window_start_hour`, `window_end_hour` | 0, 0 | UTC processing schedule; equal = always; may wrap midnight |
| | `sync_interval_secs` | 0 | Background library polling (0 = manual `POST /books/sync`) |
| | `auto_generate` | `[]` | `audiobook`, `podcast`, `podcast_series` for new books |
| `[source]` | `kind = "folder"` | | `path` |
| | `kind = "bookorbit"` | | `base_url`, `api_key`, `library_ids`, `skip_if_audiobook` |
| `[audiobookshelf]` | `base_url`, `api_token`, `*_library_id`, `*_folder_id`, `public_base_url` | | Publishing target |
| `[providers.<name>]` | `kind` (`ollama`, `openai_compatible`, `tts`, `open_notebook`), `base_url`, `api_key` | | Probed by `/providers?check=true`; referenced by name from profiles |
| `[generators.<kind>]` | `command.program` (absolute), `command.args`, `command.timeout_secs`, `command.env`, `command.env_passthrough`, `ffprobe` | | `<kind>` = `audiobook`, `podcast`, `podcast_series` |
| `[telemetry]` | `log_format` (`json`/`text`), `log_filter`, `otlp_endpoint`, `service_name`, `gpu_metrics`, `nvidia_smi` | `json`, `info` | |

Service user/group, file permissions (`umask`), GPU devices, CPU/memory limits and firewall exposure are systemd-level and
are set through the NixOS module, not this file.

# Validating upstream contracts

Voxloom's adapters encode assumptions about upstream HTTP APIs. Before each release, and whenever you upgrade an upstream:

| Upstream | What to check | Where |
| --- | --- | --- |
| Audiobookshelf | `POST /api/upload` field names (`title`, `author`, `library`, `folder`), 409 on an existing folder, `GET /api/libraries/{id}/search` shape, `POST /api/libraries/{id}/scan` | `tests/contract/mod.rs` |
| Open Notebook | `POST /api/podcasts/generate`, `GET /api/podcasts/jobs/{id}`, episodes list/audio/delete, `/health` (verified from source) | `tests/contract/mod.rs` |
| BookOrbit | `/api/docs-json` for `POST /libraries/{id}/books`, `BookCard`, file download route | `tests/contract/mod.rs` |
| ebook2audiobook / podcast-creator | Your `args` template matches the installed version's headless flags | your config |

If a contract differs, update the adapter **and** its contract test together; never loosen a test to match a guess.

## Status of each contract

| Upstream | State |
| --- | --- |
| Audiobookshelf | **Exercised against a real server** (current `ghcr.io/advplyr/audiobookshelf`, Docker): upload, 409-on-repeat idempotency, search and item link all work via `live_audiobookshelf_publish` (set `VOXLOOM_LIVE_ABS_*`; skipped otherwise). That run found that items are indexed asynchronously, so the publisher now polls. Also verified from source: multipart upload (409 on conflict, 403 without upload permission), `/ping`, library search. The library **scan needs an admin token**; uploads need the upload permission. |
| BookOrbit | Verified from its API: bearer `bok_` tokens, paged `POST /libraries/{id}/books`, file download, `/auth/me`. No webhooks, so Voxloom polls. Upload back to BookOrbit is unverified and unused. |
| Open Notebook | **Exercised against a real server** (`lfnovo/open_notebook:v1-latest-single`, Docker): `/health`, bearer auth (401 without it), episode and profile listing, and submit/failure mapping via `live_open_notebook_submit_and_failure_mapping` (`VOXLOOM_LIVE_ON_*`). This found that `speaker_profile` is **required** by `POST /api/podcasts/generate` (now required in config) and that 4xx errors carry an actionable `detail`, now surfaced. Audio synthesis was not run (no LLM/TTS models configured in the test instance). |
| ebook2audiobook | Flags verified from its README (`--headless --ebook --language <ISO-639-3> --output_dir --output_format`). Not run end to end in CI (needs GBs of models). |
| podcast-creator | Python library; `tools/podcast-creator/voxloom_podcast_creator.py` wraps `create_podcast` (signature verified from source). Not run against the real library in CI. |

Also exercised for real: `scripts/fetch-models.sh` downloaded `hexgrad/Kokoro-82M` from Hugging Face, and `hf download --dry-run` resolved `fishaudio/s2-pro` (about 9 GB, not downloaded). A real Kokoro-FastAPI CPU server synthesised speech, and podcast-creator 0.13.1 installs and loads the wrapper (it needs the `langchain_ollama` extra for Ollama). A full LLM podcast run was not completed on the development machine, and the ebook2audiobook image did not fit on its Docker disk, so neither is claimed as verified.

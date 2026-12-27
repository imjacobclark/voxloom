# Voxloom

Voxloom is a self-hosted integration layer that turns ebooks into

1. complete, unabridged **audiobooks**,
2. source-grounded, multi-speaker conversational **podcasts**, and
3. optional chapter-level podcast **series**,

then publishes them to [Audiobookshelf](https://www.audiobookshelf.org/) for playback, sync and RSS.

Voxloom does not reimplement ebook conversion, speech synthesis, LLM inference, playback or RSS. It composes upstream
open-source tools (ebook2audiobook, podcast-creator / Open Notebook, Ollama or any OpenAI-compatible API, FFmpeg,
Audiobookshelf) and adds what is missing between them: durable job orchestration, retries and recovery, a library
source ([BookOrbit](https://github.com/bookorbit/bookorbit) or a watched folder), publishing, and observability.

Production target: **native Linux / NixOS**. Docker is for development, CI and integration tests only.

## Packages

| Name | Role |
| --- | --- |
| `voxloom` | CLI (`serve`, `check-config`, `openapi`) |
| `voxloom-core` | Domain and application core (catalogue, audiobook, podcast, media, workflow, configuration) |
| `voxloom-adapters` | SQLite persistence, BookOrbit, folder source, Audiobookshelf, process runner, provider probes |
| `voxloom-server` | Axum HTTP API, worker, metrics, composition root |
| `voxloom-nixos` | Nix package, NixOS module, systemd hardening, VM test (`nix/voxloom-nixos`) |

## Status

Voxloom is early (0.1). What is verified, and how:

| Capability | State |
| --- | --- |
| Detect new books (BookOrbit API, watched folder) | Implemented; contract-tested against synthetic BookOrbit-shaped responses. Not yet run against a live BookOrbit server. |
| Durable workflow: idempotency, retries with backoff, cancel, regenerate, restart recovery, checkpoints | Implemented; unit, property, SQLite integration and crash-recovery tests pass. |
| Audiobook / podcast generation | Run through a **configurable command** wrapping upstream tools. End-to-end tests use stand-in shell scripts; real ebook2audiobook and podcast-creator runs are not exercised in CI (they need multi-GB models). A native Open Notebook HTTP adapter ([ADR-0007](docs/adr/0007-open-notebook-adapter.md)) is contract-tested against its source-verified API with wiremock. Calibre-based text extraction feeds chapter-level series. |
| Publish to Audiobookshelf | Implemented; endpoints verified from Audiobookshelf source and covered by wiremock contract tests. Re-validate against your pinned Audiobookshelf version ([docs](docs/operations/upstream-validation.md)). |
| iOS consumption | Provided by Audiobookshelf's iOS app and standard podcast clients via its RSS feeds; not tested by this repository ([docs](docs/operations/ios-clients.md)). |
| NixOS deployment | Flake, package and module evaluate (`nix flake check`) and the package builds (`nix build`), run in Docker on aarch64-linux. The NixOS VM test is evaluated but **not run** here (needs KVM). Models can be auto-pulled from Hugging Face (`services.voxloom.models`), gated on explicit licence acceptance ([licences](docs/security/licences.md)). |
| GPU | `deviceAllow` and GPU-utilisation metric exist; an optional smoke script is in `tests/gpu-smoke.sh`. Not exercised in CI. |

## Quick start (development)

```sh
cargo test --workspace            # CPU-only: unit, property, contract, integration, end-to-end
cp config/examples/minimal.toml my-config.toml   # edit paths; keep it out of git (*.local.toml is ignored)
cargo run -p voxloom -- check-config -c my-config.toml
cargo run -p voxloom -- serve -c my-config.toml
```

Building needs a system SQLite and libclang (`libsqlite3-dev libclang-dev pkg-config` on Debian/Ubuntu). SQLite 3.54.0 or
newer is recommended (see [ADR-0006](docs/adr/0006-system-sqlite.md)).

Open `http://127.0.0.1:8787/` for the small operations console (jobs, failures, retry/cancel/regenerate, integration
health). The REST API is under `/api/v1`; the OpenAPI document is at `/api/v1/openapi.json`.

```sh
curl -X POST http://127.0.0.1:8787/api/v1/books/sync
curl -X POST http://127.0.0.1:8787/api/v1/books/<book-id>/generate     # audiobook + podcast, returns job ids
curl http://127.0.0.1:8787/api/v1/jobs?state=failed
```

## Safe by default

* Binds to loopback; a non-loopback bind requires an API token or an explicit opt-out. No firewall port is ever opened implicitly.
* Secrets are only ever referenced by file or environment variable, never written into configuration.
* Ebooks and generated text are treated as untrusted: no shell, cleared child environment, timeouts, bounded output, path-traversal and size checks. See the [threat model](docs/security/threat-model.md).
* The NixOS module applies systemd sandboxing and resource limits.

## Documentation

* [Architecture](docs/architecture/overview.md) and [ADRs](docs/adr/)
* [Configuration](docs/operations/configuration.md) · [NixOS deployment](docs/operations/deployment-nixos.md) · [BookOrbit](docs/operations/bookorbit-integration.md) · [Observability](docs/operations/observability.md)
* [Threat model](docs/security/threat-model.md) · [Licences](docs/security/licences.md) · [Dependency exceptions](docs/security/dependency-exceptions.md)

## Licence

Voxloom's own code is licensed under the [Apache License 2.0](LICENSE). Upstream applications, models and voices keep
their own licences, some of which restrict commercial use or redistribution; see [licences](docs/security/licences.md).
Voxloom never bundles or redistributes model weights or voice samples.

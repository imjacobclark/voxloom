# Changelog

All notable changes are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/) and the project
uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- Native Open Notebook production profiles with chapter research notes, source provenance, multi-speaker Fish dialogue and ASR quality checks.
- Reading-order EPUB chapter manifests shared with audiobook narration, plus configurable original production cues.
- Import searchable ebook sources into persistent Open Notebook notebooks, use their context for whole-book podcasts, and link both media types to their source notebook.
- Workspace: `voxloom`, `voxloom-core`, `voxloom-adapters`, `voxloom-server`, plus `voxloom-nixos` Nix packaging.
- Workflow state machine (Discovered → Queued → Extracting → Generating → Validating → Publishing → Completed; Failed, Cancelled) with retry/backoff, recovery and checkpoints, covered by property tests.
- SQLite persistence with idempotent submission, optimistic concurrency and atomic claiming.
- BookOrbit and watched-folder book sources; Audiobookshelf publisher; configurable command generators.
- REST API `/api/v1` with OpenAPI, Prometheus metrics, OpenTelemetry tracing, JSON logs and a minimal operations console.
- NixOS module with systemd sandboxing; CI, security scanning and release workflows.
- Optional Fish Audio S2 Pro GGUF speech service with NVIDIA GPU selection, CPU fallback, and synthetic reference voices for podcasts and audiobooks.
- Optional reconciliation of published Audiobookshelf audiobooks into linked BookOrbit editions, including existing completed jobs.
- Active job API includes reported generation progress and selected audiobook device for monitoring.

### Fixed
- Reserve sufficient P100 capacity for Fish Audio and retry GPU memory failures with smaller speech chunks. Enable native CUDA narration even when the bundled Torch runtime lacks CUDA support.
- ebook2audiobook narration and chapter metadata clean up letter-spaced headings, internal pause markers, and explicitly marked title and cover pages.
- Skip contents documents and sections and combine consecutive spine fragments into logical audiobook chapters. Podcast briefings omit navigation and contents pages.
- Hide API token controls on deployments that use unauthenticated loopback access.
- Preserve audiobook synthesis sessions across retries and GPU/CPU fallback, wait for suitable GPU memory, and serialize access to the shared ebook2audiobook runtime.
- Optional whole-book podcast source budgets sample excerpts in reading order across the book rather than sending a very large prompt. Log numeric generator progress during long-running commands.
- Allow up to 48 hours for a native speech inference request and seven days for an audiobook conversion on slow local hardware.
- Wait for transient Open Notebook API errors and reconcile uncertain submissions by episode name; allow up to an hour for individual API requests.
- Optional GPU-only Fish Audio mode serializes speech on the selected CUDA GPU and waits for capacity without CPU synthesis fallback.
- Give whole-book discussions more concrete source-grounded guidance and retain the generated outline as podcast show notes. Confirm the Audiobookshelf item by exact title and library, and publish episode titles, dates, authors and notes for Open Notebook podcasts.
- Optional two-pass FFmpeg loudness mastering makes speech podcasts consistently audible with true-peak headroom before publication.

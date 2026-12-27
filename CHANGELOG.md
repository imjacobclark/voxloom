# Changelog

All notable changes are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/) and the project
uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- Workspace: `voxloom`, `voxloom-core`, `voxloom-adapters`, `voxloom-server`, plus `voxloom-nixos` Nix packaging.
- Workflow state machine (Discovered → Queued → Extracting → Generating → Validating → Publishing → Completed; Failed, Cancelled) with retry/backoff, recovery and checkpoints, covered by property tests.
- SQLite persistence with idempotent submission, optimistic concurrency and atomic claiming.
- BookOrbit and watched-folder book sources; Audiobookshelf publisher; configurable command generators.
- REST API `/api/v1` with OpenAPI, Prometheus metrics, OpenTelemetry tracing, JSON logs and a minimal operations console.
- NixOS module with systemd sandboxing; CI, security scanning and release workflows.

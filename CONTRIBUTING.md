# Contributing to Voxloom

Thanks for helping. Please read the [architecture overview](docs/architecture/overview.md) first.

## Ground rules

* **Compose, do not reimplement.** New capability should reuse an upstream tool unless that capability is genuinely missing (record the reasoning in an ADR).
* **Keep the domain pure.** `voxloom-core` must not depend on Axum, SQLx, reqwest or any external application. Talk to the outside world through a port in `voxloom-core::ports`.
* **Never invent upstream APIs.** Cite the upstream documentation or source for every endpoint you call, and add a contract test.
* **Nothing private in the repository.** No real hostnames, IPs, usernames, filesystem paths, API keys or personal book data. Use `example.com`/`.invalid`, `192.0.2.0/24`, and synthetic fixtures.

## Setup

```sh
git config core.hooksPath .githooks
```

The hooks require `gitleaks`, `talisman`, `cargo-deny` and `cargo-audit`. Missing tools fail the hook; do not bypass it with `--no-verify`.

## Checks (all must pass)

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny --locked check && cargo audit
gitleaks git --config .gitleaks.toml --redact
nix flake check            # if you touch nix/ or Cargo.lock
```

## Commits and pull requests

Small, coherent commits with imperative subjects. Update `CHANGELOG.md` for user-visible changes. Security issues go through [SECURITY.md](SECURITY.md), not public issues.

By contributing you agree your contribution is licensed under Apache-2.0.

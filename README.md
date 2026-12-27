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
| NixOS deployment | Flake, package and module evaluate (`nix flake check`) and the package builds (`nix build`), run in Docker on aarch64-linux. The NixOS VM test (module boots, unit starts, loopback binding) **runs and passes in GitHub Actions** on x86_64 (`voxloom-nix` workflow). Models can be auto-pulled from Hugging Face (`services.voxloom.models`), gated on explicit licence acceptance ([licences](docs/security/licences.md)). |
| GPU | `deviceAllow` and GPU-utilisation metric exist; an optional smoke script is in `tests/gpu-smoke.sh`. Not exercised in CI. |

## Quick start (NixOS)

Voxloom's production target is a native NixOS host. Everything below uses placeholders; nothing is assumed about your network.

### 1. What must already be on the box

Voxloom composes upstream tools and does not bundle them. Install or run these yourself (the module never installs them silently):

| Needed for | Software |
| --- | --- |
| Always | NixOS with flakes enabled (`nix.settings.experimental-features = [ "nix-command" "flakes" ]`) |
| Publishing and playback | [Audiobookshelf](https://www.audiobookshelf.org/) (`services.audiobookshelf`), an admin API token, and a book library and a podcast library created in it |
| Audiobooks | [ebook2audiobook](https://github.com/DrewThomasson/ebook2audiobook) (Apache-2.0), run headless |
| Non-text ebooks | Calibre (`ebook-convert`) and `ffmpeg`/`ffprobe` on the generator's path |
| Podcasts | [Open Notebook](https://github.com/lfnovo/open-notebook) (preferred, native adapter) or `podcast-creator` via `tools/podcast-creator/` |
| Script writing (LLM) | A local [Ollama](https://ollama.com/) (`services.ollama`) or an OpenAI-compatible API such as OpenRouter |
| Speech | A TTS engine reachable by your generators: Kokoro, XTTS or Fish S2 Pro (see step 4) |
| Optional | NVIDIA drivers and container toolkit for GPU; Tailscale (`services.tailscale`) for remote access |

### 2. Consume the flake and enable the module

```nix
# flake.nix of your NixOS configuration
{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  inputs.voxloom.url = "github:imjacobclark/voxloom";
  inputs.voxloom.inputs.nixpkgs.follows = "nixpkgs";

  outputs = { nixpkgs, voxloom, ... }: {
    nixosConfigurations.media = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        voxloom.nixosModules.default
        ({ ... }: {
          services.voxloom = {
            enable = true;
            # Secrets are files provisioned by you (agenix, sops-nix, ...), never inline values.
            credentials.api-token = "/run/secrets/voxloom-api-token";
            credentials.abs-token = "/run/secrets/audiobookshelf-token";
            readOnlyPaths = [ "/srv/library/ebooks" ];
            supplementaryGroups = [ "library" ];          # group that can read the ebooks
            settings = {
              source = { kind = "folder"; path = "/srv/library/ebooks"; };   # or kind = "bookorbit" (see config/examples/openrouter.toml)
              audiobookshelf = {
                base_url = "http://127.0.0.1:13378";
                api_token.file = "/run/credentials/voxloom.service/abs-token";
                audiobook_library_id = "<library id>"; audiobook_folder_id = "<folder id>";
                podcast_library_id   = "<library id>"; podcast_folder_id   = "<folder id>";
              };
              generators.audiobook.command = {
                program = "/path/to/ebook2audiobook";     # absolute path
                args = [ "--headless" "--ebook" "{input}" "--language" "{language3}"
                         "--output_dir" "{output_dir}" "--output_format" "m4b" ];
                timeout_secs = 86400;
              };
              # Podcasts via Open Notebook; see config/examples/audiobook-podcast-full.toml
            };
          };
        })
      ];
    };
  };
}
```

Then `sudo nixos-rebuild switch --flake .#media`. The service listens on `127.0.0.1:8787`; the firewall is not touched.
Check it with `systemctl status voxloom`, `journalctl -u voxloom -f` and `curl http://127.0.0.1:8787/api/v1/health/live`.
Every option is documented in [`nix/voxloom-nixos/module.nix`](nix/voxloom-nixos/module.nix), and full config keys in [docs/operations/configuration.md](docs/operations/configuration.md).

### 3. Pick the models you want available

* **Ollama models** (script writing): `services.ollama = { enable = true; loadModels = [ "<model name>" ]; };`, then add
  `settings.providers.ollama = { kind = "ollama"; base_url = "http://127.0.0.1:11434"; };`. Voxloom probes it and refers to it by name in profiles.
* **OpenRouter or any OpenAI-compatible API**: `settings.providers.openrouter = { kind = "openai_compatible"; base_url = "https://openrouter.ai/api/v1"; api_key.file = "/run/credentials/voxloom.service/openrouter-key"; }` (see `config/examples/openrouter.toml`; add the key under `credentials`).
* **Speech weights from Hugging Face**, downloaded by the host on first start and never redistributed by Voxloom:

  ```nix
  services.voxloom.models = {
    huggingface = [ "hexgrad/Kokoro-82M" "fishaudio/s2-pro" ];
    acceptedLicences = [ "apache-2.0" "fish-audio-research-license" ];
  };
  ```

  Evaluation **fails** unless every model's licence is listed, so you accept it knowingly. Fish S2 Pro is open-weight but under the
  Fish Audio Research License (research and non-commercial; commercial use needs a licence from Fish Audio). Files land in
  `/var/lib/voxloom/models` (change with `models.directory`). Optional gated-model token: `credentials.hf-token`.
  This downloads weights only: you still run a TTS server for them (for example Kokoro-FastAPI, or vLLM-Omni / s2.cpp for S2 Pro) and
  point your generator at it. Details: [licences](docs/security/licences.md).
* Non-Nix hosts: `scripts/fetch-models.sh --accept-licence <id> <repo>`.

### 4. Reach it over Tailscale

Voxloom has no Tailscale-specific code. Two safe options, both leaving the public firewall closed:

**A. Keep Voxloom on loopback and let Tailscale proxy it (simplest, gives HTTPS):**

```nix
services.tailscale.enable = true;   # then once: sudo tailscale up
# After the node is up:  sudo tailscale serve --bg 8787
```

Set `services.voxloom.publicBaseUrl = "https://<your-node>.<your-tailnet>.ts.net";` and
`allowedOrigins = [ "https://<your-node>.<your-tailnet>.ts.net" ];` so links and CORS match.

> **Set an API token here too.** Through `tailscale serve`, requests reach Voxloom from loopback, so the
> loopback-only safety check does not apply and every device on your tailnet could otherwise use the API
> unauthenticated. Add `credentials.api-token` (and `settings.auth.token.file`, which the module sets for you).

**B. Bind to the Tailscale address and open the port on that interface only:**

```nix
services.voxloom = {
  listenAddress = "<this node's tailscale IPv4, from `tailscale ip -4`>";
  credentials.api-token = "/run/secrets/voxloom-api-token";   # required for any non-loopback bind
};
networking.firewall.interfaces."tailscale0".allowedTCPPorts = [ 8787 ];   # not openFirewall
systemd.services.voxloom = { after = [ "tailscaled.service" ]; wants = [ "tailscaled.service" ]; };
```

Use `openFirewall = true` only if you really want the port open on all interfaces. Send the token as `Authorization: Bearer ...`.
For Audiobookshelf on iOS, point its app at your Audiobookshelf URL the same way ([iOS notes](docs/operations/ios-clients.md)).

Full reference and hardening notes: [docs/operations/deployment-nixos.md](docs/operations/deployment-nixos.md).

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

# Deploying on NixOS

> The package builds and the module evaluates (`nix flake check`, `nix build`, run in Docker on aarch64-linux). The NixOS VM test
> runs in CI (GitHub Actions, x86_64) and passes. Treat any failure as a bug. A step-by-step quick start is in the [README](../../README.md#quick-start-nixos).

Add the flake and enable the module (all values are placeholders):

```nix
{
  inputs.voxloom.url = "github:imjacobclark/voxloom";
  outputs = { nixpkgs, voxloom, ... }: {
    nixosConfigurations.media = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        voxloom.nixosModules.default
        {
          services.voxloom = {
            enable = true;
            listenAddress = "127.0.0.1";            # default; put a reverse proxy in front for LAN access
            credentials.api-token = "/run/secrets/voxloom-api-token";
            credentials.abs-token = "/run/secrets/audiobookshelf-token";
            readOnlyPaths = [ "/srv/library/ebooks" ];
            supplementaryGroups = [ "library" ];     # grants read access to the ebooks
            resources = { memoryMax = "16G"; cpuQuota = "400%"; };
            deviceAllow = [ "/dev/nvidia0 rw" "/dev/nvidiactl rw" "/dev/nvidia-uvm rw" ];  # optional GPU
            settings = {
              source = { kind = "folder"; path = "/srv/library/ebooks"; };
              audiobookshelf = {
                base_url = "http://127.0.0.1:13378";
                api_token.file = "/run/credentials/voxloom.service/abs-token";
                audiobook_library_id = "…"; audiobook_folder_id = "…";
                podcast_library_id = "…";   podcast_folder_id = "…";
              };
              generators.audiobook.command = { program = "/run/current-system/sw/bin/ebook2audiobook-headless"; args = [ "…" ]; };
            };
          };
        }
      ];
    };
  };
}
```

Notes

* **Loopback by default; the firewall is untouched** unless you set `openFirewall = true`. Binding to a LAN address
  requires `credentials.api-token` (asserted at evaluation time).
* Secrets use `LoadCredential`, appearing under `/run/credentials/voxloom.service/`; never place secret values in `settings` (the Nix store is world-readable).
* The unit runs as an unprivileged user with `ProtectSystem=strict`, empty capability set, syscall filter, private /tmp and users, and `DevicePolicy=closed` with only the devices you list.
* Generators (ebook2audiobook, podcast-creator, ffmpeg) are separate programs. Package them with Nix or make them available on `readOnlyPaths`, and give `program` as an absolute path.
* Tailscale, a reverse proxy or a VPN are optional ways to reach the loopback service; none is assumed.
* Run Audiobookshelf with the NixOS `services.audiobookshelf` module or your preferred method; Voxloom only needs its URL and an API token.

## Managed audiobook and Fish Audio generation

The optional `services.voxloom.ebook2audiobook` module packages a pinned upstream source tree with narration fixes and configures the command generator. Set `source` to a pinned ebook2audiobook flake's `outPath`, and `directory` to its persistent runtime directory. Its wrapper chooses GPUs by free VRAM and retries on CPU if necessary. The upstream launcher manages its own model and Python environment.

To use Fish Audio S2 Pro for both audiobooks and podcasts, enable `services.voxloom.fishAudio`, accept `fish-audio-research-license` in `models.acceptedLicences`, and configure `gpuUuid`, `nvidiaSmi`, and `directory`. The module downloads the pinned Q8 GGUF and prepares synthetic reference voices using a compatible Kokoro endpoint (`referenceUrl`, with optional `referenceServices` for startup ordering). It serves the OpenAI-compatible speech endpoint on loopback port 8890 by default. Configure Open Notebook's TTS credential to reach that endpoint and use model `fish_audio_s2_pro`. Native Voxloom production uses the two distinct `studio_host_a` and `studio_host_b` references and `studio_narrator` for audiobooks. The legacy `af_heart` and `am_michael` IDs remain available for comparisons and other callers. A reverse proxy or container bridge is deployment-specific.

V3 mastering includes an original instrumental studio theme, packaged losslessly with Voxloom. Override `services.voxloom.nativeNotebook.originalCue` with a locally accessible recording or set it to `null` for speech-only output. The renderer uses short excerpts at the opening, ending and selected transitions, with speech-triggered attenuation. Both native podcasts and chapter-indexed audiobooks use measured two-pass loudness normalization. Run `tools/verify-expressive-audio.py` against the deployed Fish router to produce comparison clips and a speech/mastering report before a catalogue reset.

Fish Audio requires an x86-64 Linux CUDA 12 runtime for the packaged server. The GPU needs at least 8 GiB free for the Q8 model; smaller GPUs remain available for other inference, and the speech service falls back to CPU when there is insufficient free VRAM. Allow the service user write access to any runtime directories outside the default state directory.

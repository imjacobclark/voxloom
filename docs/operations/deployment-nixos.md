# Deploying on NixOS

> The Nix package, module and VM test have not yet been evaluated on a Nix machine by the author of this repository.
> Run `nix flake check` and treat any failure as a bug to report.

Add the flake and enable the module (all values are placeholders):

```nix
{
  inputs.voxloom.url = "github:OWNER/voxloom";   # replace OWNER with the repository owner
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

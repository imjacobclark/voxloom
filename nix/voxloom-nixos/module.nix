# NixOS module: services.voxloom
self:
{ config, lib, pkgs, ... }:

let
  cfg = config.services.voxloom;
  tomlFormat = pkgs.formats.toml { };

  # Typed options are merged under the free-form `settings` so any config key remains reachable.
  base = {
    server =
      { bind = "${cfg.listenAddress}:${toString cfg.port}"; }
      // lib.optionalAttrs (cfg.publicBaseUrl != null) { public_base_url = cfg.publicBaseUrl; }
      // lib.optionalAttrs (cfg.allowedOrigins != [ ]) { allowed_origins = cfg.allowedOrigins; };
    storage.data_dir = "/var/lib/${cfg.stateDirectoryName}";
  }
  // lib.optionalAttrs (cfg.credentials ? api-token) {
    auth.token.file = "/run/credentials/voxloom.service/api-token";
  };
  generated = lib.recursiveUpdate base cfg.settings;

  configFile = tomlFormat.generate "voxloom.toml" generated;
  service = import ./service.nix { inherit lib cfg configFile; };
in
{
  options.services.voxloom = {
    enable = lib.mkEnableOption "Voxloom, the self-hosted ebook to audiobook and podcast service";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.voxloom;
      defaultText = lib.literalExpression "voxloom flake package";
      description = "The voxloom package to run.";
    };

    listenAddress = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1";
      description = ''
        Address to bind. Loopback by default. Binding elsewhere requires an API token
        (`credentials.api-token`) unless `settings.auth.allow_unauthenticated_non_loopback` is set.
      '';
    };

    port = lib.mkOption {
      type = lib.types.port;
      default = 8787;
      description = "HTTP port.";
    };

    openFirewall = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Open the HTTP port in the host firewall. Off by default; Voxloom never does this implicitly.";
    };

    publicBaseUrl = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      example = "https://voxloom.example.com";
      description = "External URL when served behind a reverse proxy.";
    };

    allowedOrigins = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "https://voxloom.example.com" ];
      description = "Browser origins allowed by CORS. Empty disables CORS.";
    };

    user = lib.mkOption { type = lib.types.str; default = "voxloom"; description = "Service user."; };
    group = lib.mkOption { type = lib.types.str; default = "voxloom"; description = "Service group."; };

    supplementaryGroups = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Extra groups, for example one that grants read access to the ebook library.";
    };

    stateDirectoryName = lib.mkOption {
      type = lib.types.str;
      default = "voxloom";
      description = "Directory name under /var/lib (systemd StateDirectory).";
    };

    umask = lib.mkOption {
      type = lib.types.str;
      default = "0027";
      description = "File creation mask. Use 0007/0002 if a media server in another group must read output.";
    };

    credentials = lib.mkOption {
      type = lib.types.attrsOf lib.types.path;
      default = { };
      example = lib.literalExpression ''{ api-token = "/run/secrets/voxloom-api-token"; }'';
      description = ''
        Secret files loaded with systemd `LoadCredential`, readable by the service as
        `/run/credentials/voxloom.service/<name>`. Reference them from `settings` via `{ file = ...; }`.
        A credential named `api-token` is wired to `[auth].token` automatically.
      '';
    };

    environment = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      default = { };
      description = "Non-secret environment variables.";
    };

    environmentFile = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      description = "Optional systemd EnvironmentFile for secrets referenced with `{ env = ...; }`.";
    };

    readWritePaths = lib.mkOption {
      type = lib.types.listOf lib.types.path;
      default = [ ];
      description = "Extra writable paths (for example a shared audiobook folder).";
    };

    readOnlyPaths = lib.mkOption {
      type = lib.types.listOf lib.types.path;
      default = [ ];
      description = "Extra read-only paths such as the ebook library and tool installations.";
    };

    deviceAllow = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "/dev/nvidia0 rw" "/dev/nvidiactl rw" "/dev/nvidia-uvm rw" ];
      description = "GPU or other device nodes the service and its child tools may use. Nothing by default.";
    };

    ipAddressAllow = lib.mkOption {
      type = lib.types.nullOr (lib.types.listOf lib.types.str);
      default = null;
      example = [ "localhost" "192.0.2.0/24" ];
      description = "Restrict outbound/inbound IPs. Null leaves networking unrestricted (apart from address families).";
    };

    resources = {
      memoryMax = lib.mkOption { type = lib.types.nullOr lib.types.str; default = null; example = "16G"; description = "systemd MemoryMax."; };
      cpuQuota = lib.mkOption { type = lib.types.nullOr lib.types.str; default = null; example = "400%"; description = "systemd CPUQuota."; };
      tasksMax = lib.mkOption { type = lib.types.nullOr lib.types.int; default = 512; description = "systemd TasksMax."; };
    };

    settings = lib.mkOption {
      type = tomlFormat.type;
      default = { };
      description = ''
        Free-form contents of the Voxloom TOML configuration (see config/examples). Never put secret
        values here: the file lands in the world-readable Nix store. Use `{ file = ...; }` references.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    users.users = lib.mkIf (cfg.user == "voxloom") {
      voxloom = { isSystemUser = true; group = cfg.group; description = "Voxloom service user"; };
    };
    users.groups = lib.mkIf (cfg.group == "voxloom") { voxloom = { }; };

    systemd.services.voxloom = service;

    networking.firewall.allowedTCPPorts = lib.mkIf cfg.openFirewall [ cfg.port ];

    assertions = [
      {
        assertion = cfg.listenAddress == "127.0.0.1" || cfg.listenAddress == "::1" || cfg.credentials ? api-token
          || (cfg.settings.auth.allow_unauthenticated_non_loopback or false);
        message = "services.voxloom: binding to a non-loopback address requires credentials.api-token.";
      }
    ];
  };
}

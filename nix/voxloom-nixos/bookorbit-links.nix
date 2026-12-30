{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.voxloom;
  links = cfg.bookorbitLinks;
in
{
  options.services.voxloom.bookorbitLinks.enable =
    lib.mkEnableOption "reconcile published audiobooks into linked BookOrbit editions";
  config = lib.mkIf (cfg.enable && links.enable) {
    assertions = [
      {
        assertion =
          (cfg.settings.source.kind or null) == "bookorbit"
          && cfg.settings ? audiobookshelf
          && lib.all (name: cfg.credentials ? ${name}) [
            "bookorbit-key"
            "abs-token"
          ];
        message = "BookOrbit edition linking needs a BookOrbit source, Audiobookshelf target and their API credentials.";
      }
    ];
    systemd.services.voxloom-bookorbit-links = {
      description = "Link published audiobooks to their original BookOrbit editions";
      after = [ "voxloom.service" ];
      environment = {
        VOXLOOM_URL = "http://${cfg.listenAddress}:${toString cfg.port}";
        BOOKORBIT_URL = cfg.settings.source.base_url;
        ABS_URL = cfg.settings.audiobookshelf.base_url;
        ABS_LIBRARY_ID = cfg.settings.audiobookshelf.audiobook_library_id;
        CURL = "${pkgs.curl}/bin/curl";
        VOXLOOM_STATE_DIR = "/var/lib/${cfg.stateDirectoryName}";
        VOXLOOM_TRACE_HELPER = toString ../../tools/voxloom-pipeline-trace.py;
        VOXLOOM_TRACE_DIR = "${cfg.settings.storage.work_dir or ((cfg.settings.storage.data_dir or "/var/lib/${cfg.stateDirectoryName}") + "/work")}/.pipeline-traces";
      };
      serviceConfig = {
        Type = "oneshot";
        User = cfg.user;
        Group = cfg.group;
        PrivateTmp = true;
        NoNewPrivileges = true;
        LoadCredential = map (name: "${name}:${cfg.credentials.${name}}") ([
          "bookorbit-key"
          "abs-token"
        ] ++ lib.optional (cfg.credentials ? api-token) "api-token");
        ExecStart = "${pkgs.python3}/bin/python3 ${../../tools/bookorbit-link-audiobooks.py}";
        TimeoutStartSec = "4h";
      };
    };
    systemd.timers.voxloom-bookorbit-links = {
      wantedBy = [ "timers.target" ];
      timerConfig = {
        OnBootSec = "2min";
        OnUnitInactiveSec = "5min";
      };
    };
  };
}

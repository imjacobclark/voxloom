{ config, lib, pkgs, ... }:
let
  cfg = config.services.voxloom;
  linkding = cfg.linkdingExport;
  tokenFile = "/run/voxloom-linkding/bookmark-token";
  browserPython = pkgs.python3.withPackages (ps: [ ps.selenium ]);
  provisionToken = pkgs.writeShellScript "voxloom-linkding-token" ''
    exec ${lib.getExe' config.services.linkding.package "linkding"} shell \
      --command ${lib.escapeShellArg "exec(compile(open('${../../tools/provision-linkding-token.py}').read(), 'provision-linkding-token.py', 'exec'))"}
  '';
  exportCommand = pkgs.writeShellScript "voxloom-linkding-export" ''
    set -euo pipefail
    ${lib.getExe' config.services.linkding.package "linkding"} shell \
      --command ${lib.escapeShellArg "exec(compile(open('${../../tools/export-linkding-content.py}').read(), 'export-linkding-content.py', 'exec'))"}
    export VOXLOOM_RENDER_RUN="$(${pkgs.coreutils}/bin/date +%s%N)-$$"
    if ${lib.getExe pkgs.xvfb-run} -a -s "-screen 0 1600x1200x24" \
      ${browserPython}/bin/python3 ${../../tools/scrape-linkding-content.py}; then
      exit 0
    fi
    # xvfb-run can fail its final kill after the renderer completed. Only
    # accept a successful completion marker from this exact invocation.
    ${lib.getExe pkgs.jq} -e --arg run "$VOXLOOM_RENDER_RUN" '.run == $run and .state == "ok"' "$VOXLOOM_LINKDING_EXPORT/render-health.json" > /dev/null
  '';
in {
  options.services.voxloom.linkdingExport.enable = lib.mkEnableOption "render Linkding URLs in Firefox and import EPUBs into BookOrbit";
  options.services.voxloom.linkdingExport.bookmarkOwner = lib.mkOption {
    type = lib.types.str;
    default = "";
    description = "Linkding account for bookmarks added through Voxloom. A sole active account is detected automatically.";
  };
  config = lib.mkIf (cfg.enable && linkding.enable) {
    assertions = [{
      assertion = config.services.linkding.enable && cfg.settings ? linkding
        && (cfg.settings.source.kind or null) == "bookorbit"
        && (cfg.settings.source.library_ids or [ ]) != [ ]
        && cfg.credentials ? bookorbit-key;
      message = "Voxloom Linkding export requires Linkding, a BookOrbit library and its API credential.";
    }];
    systemd.tmpfiles.rules = [
      "d ${cfg.settings.linkding.directory} 2770 linkding ${cfg.group} -"
      "d ${cfg.settings.linkding.directory}/import-requests 2770 linkding ${cfg.group} -"
      "d /run/voxloom-linkding 2750 linkding ${cfg.group} -"
    ];
    services.voxloom.settings.linkding = {
      api_base_url = "http://127.0.0.1:${toString config.services.linkding.port}";
      api_token_file = tokenFile;
    };
    services.voxloom.readWritePaths = [ cfg.settings.linkding.directory ];
    systemd.services.voxloom-linkding-token = {
      description = "Provision the Linkding bookmark API credential for Voxloom";
      wantedBy = [ "multi-user.target" ];
      after = [ "linkding.service" ];
      requires = [ "linkding.service" ];
      before = [ "voxloom.service" ];
      environment = {
        VOXLOOM_LINKDING_OWNER = linkding.bookmarkOwner;
        VOXLOOM_LINKDING_TOKEN_FILE = tokenFile;
      };
      serviceConfig = lib.removeAttrs config.systemd.services.linkding-background-tasks.serviceConfig [
        "ExecStart" "Restart" "RestartSec" "Type" "UMask" "ReadWritePaths"
        "StateDirectory" "StateDirectoryMode" "BindPaths"
      ] // {
        Type = "oneshot";
        RemainAfterExit = true;
        UMask = "0027";
        ReadWritePaths = (config.systemd.services.linkding-background-tasks.serviceConfig.ReadWritePaths or [ ]) ++ [ "/run/voxloom-linkding" ];
        ExecStart = provisionToken;
      };
    };
    systemd.services.voxloom-linkding-export = {
      description = "Render Linkding bookmarks in Firefox for Voxloom";
      after = [ "linkding-background-tasks.service" ];
      requires = [ "linkding-background-tasks.service" ];
      unitConfig.RequiresMountsFor = cfg.settings.linkding.directory;
      environment = {
        VOXLOOM_LINKDING_EXPORT = cfg.settings.linkding.directory;
        VOXLOOM_LINKDING_OWNER = linkding.bookmarkOwner;
        VOXLOOM_MAX_TEXT_BYTES = toString (cfg.settings.extraction.max_chars or 600000);
        VOXLOOM_FIREFOX = lib.getExe pkgs.firefox;
        VOXLOOM_GECKODRIVER = lib.getExe pkgs.geckodriver;
      };
      serviceConfig = lib.removeAttrs config.systemd.services.linkding-background-tasks.serviceConfig [
        "ExecStart" "Restart" "RestartSec" "Type" "UMask" "ReadWritePaths"
        "StateDirectory" "StateDirectoryMode" "BindPaths"
      ] // {
        Type = "oneshot";
        UMask = "0027";
        ReadWritePaths = (config.systemd.services.linkding-background-tasks.serviceConfig.ReadWritePaths or [ ]) ++ [ cfg.settings.linkding.directory ];
        ExecStart = exportCommand;
        TimeoutStartSec = "infinity";
      };
    };
    systemd.timers.voxloom-linkding-export = {
      wantedBy = [ "timers.target" ];
      timerConfig = {
        OnBootSec = "30s";
        OnUnitInactiveSec = "5min";
        Unit = "voxloom-linkding-export.service";
      };
    };
    systemd.services.voxloom-linkding-bookorbit-import = {
      description = "Package rendered Linkding pages as EPUBs and import into BookOrbit";
      after = [ "voxloom.service" ];
      unitConfig.RequiresMountsFor = cfg.settings.linkding.directory;
      environment = {
        VOXLOOM_LINKDING_EXPORT = cfg.settings.linkding.directory;
        BOOKORBIT_URL = cfg.settings.source.base_url;
        BOOKORBIT_LIBRARY_ID = toString (builtins.head cfg.settings.source.library_ids);
        CURL = lib.getExe pkgs.curl;
      };
      serviceConfig = {
        Type = "oneshot";
        User = cfg.user;
        Group = cfg.group;
        UMask = "0027";
        NoNewPrivileges = true;
        PrivateTmp = true;
        ProtectSystem = "strict";
        ReadWritePaths = [ cfg.settings.linkding.directory ];
        LoadCredential = [ "bookorbit-key:${cfg.credentials.bookorbit-key}" ];
        ExecStart = "${pkgs.python3}/bin/python3 ${../../tools/import-linkding-epubs.py}";
        TimeoutStartSec = "infinity";
      };
    };
    systemd.timers.voxloom-linkding-bookorbit-import = {
      wantedBy = [ "timers.target" ];
      timerConfig = {
        OnBootSec = "45s";
        OnUnitInactiveSec = "1min";
        Unit = "voxloom-linkding-bookorbit-import.service";
      };
    };
  };
}

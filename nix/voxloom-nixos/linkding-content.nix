{ config, lib, pkgs, ... }:
let
  cfg = config.services.voxloom;
  linkding = cfg.linkdingExport;
  browserPython = pkgs.python3.withPackages (ps: [ ps.selenium ]);
  exportCommand = pkgs.writeShellScript "voxloom-linkding-export" ''
    set -euo pipefail
    ${lib.getExe' config.services.linkding.package "linkding"} shell \
      --command ${lib.escapeShellArg "exec(compile(open('${../../tools/export-linkding-content.py}').read(), 'export-linkding-content.py', 'exec'))"}
    exec ${lib.getExe pkgs.xvfb-run} -a -s "-screen 0 1600x1200x24" \
      ${browserPython}/bin/python3 ${../../tools/scrape-linkding-content.py}
  '';
in {
  options.services.voxloom.linkdingExport.enable = lib.mkEnableOption "render saved Linkding URLs in Firefox and ingest the content";
  config = lib.mkIf (cfg.enable && linkding.enable) {
    assertions = [{
      assertion = config.services.linkding.enable && cfg.settings ? linkding;
      message = "Voxloom Linkding export requires Linkding and a configured content export directory.";
    }];
    systemd.tmpfiles.rules = [
      "d ${cfg.settings.linkding.directory} 2750 linkding ${cfg.group} -"
    ];
    systemd.services.voxloom-linkding-export = {
      description = "Render Linkding bookmarks in Firefox for Voxloom";
      after = [ "linkding-background-tasks.service" ];
      requires = [ "linkding-background-tasks.service" ];
      unitConfig.RequiresMountsFor = cfg.settings.linkding.directory;
      environment = {
        VOXLOOM_LINKDING_EXPORT = cfg.settings.linkding.directory;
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
  };
}

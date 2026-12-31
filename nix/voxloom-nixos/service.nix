# Systemd unit definition for voxloom, shared by the NixOS module. Pure function: no host assumptions.
{ lib, cfg, configFile }:

let
  dropNulls = lib.filterAttrs (_: v: v != null);
in
{
  description = "Voxloom ebook to audiobook and podcast service";
  wantedBy = [ "multi-user.target" ];
  after = [ "network-online.target" ];
  wants = [ "network-online.target" ];

  environment = cfg.environment // { VOXLOOM_CONFIG = toString configFile; };

  serviceConfig = dropNulls ({
    ExecStart = "${lib.getExe cfg.package} serve";
    Restart = "on-failure";
    RestartSec = "5s";
    # Let the worker checkpoint and requeue before terminating converter children.
    KillMode = "mixed";
    TimeoutStopSec = "${toString ((cfg.settings.worker.shutdown_grace_secs or 30) + 15)}s";

    User = cfg.user;
    Group = cfg.group;
    SupplementaryGroups = cfg.supplementaryGroups;
    StateDirectory = cfg.stateDirectoryName;
    StateDirectoryMode = "0750";
    UMask = cfg.umask;
    LoadCredential = lib.mapAttrsToList (name: path: "${name}:${path}") cfg.credentials;
    EnvironmentFile = lib.optional (cfg.environmentFile != null) cfg.environmentFile;

    # Resource limits (null leaves the limit unset).
    MemoryMax = cfg.resources.memoryMax;
    CPUQuota = cfg.resources.cpuQuota;
    TasksMax = cfg.resources.tasksMax;

    # Sandboxing and least privilege.
    NoNewPrivileges = true;
    PrivateTmp = true;
    PrivateUsers = true;
    ProtectSystem = "strict";
    ProtectHome = true;
    ProtectKernelTunables = true;
    ProtectKernelModules = true;
    ProtectKernelLogs = true;
    ProtectControlGroups = true;
    ProtectClock = true;
    ProtectHostname = true;
    ProtectProc = "invisible";
    ProcSubset = "pid";
    RestrictNamespaces = true;
    RestrictRealtime = true;
    RestrictSUIDSGID = true;
    LockPersonality = true;
    MemoryDenyWriteExecute = false; # inference runtimes started as child tools need JIT
    RemoveIPC = true;
    CapabilityBoundingSet = "";
    AmbientCapabilities = "";
    SystemCallArchitectures = "native";
    SystemCallFilter = [ "@system-service" "~@privileged" ];
    RestrictAddressFamilies = [ "AF_UNIX" "AF_INET" "AF_INET6" ];
    ReadWritePaths = cfg.readWritePaths;
    ReadOnlyPaths = cfg.readOnlyPaths;

    # GPU access is opt-in and per device: nothing is allowed unless listed.
    DevicePolicy = "closed";
    DeviceAllow = cfg.deviceAllow;
  } // lib.optionalAttrs (cfg.ipAddressAllow != null) {
    IPAddressDeny = "any";
    IPAddressAllow = cfg.ipAddressAllow;
  });
}

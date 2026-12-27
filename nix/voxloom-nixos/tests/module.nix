# NixOS VM test: a clean machine with only `services.voxloom` enabled comes up healthy,
# stays on loopback, and runs sandboxed. Synthetic configuration only.
{ pkgs, self }:

pkgs.testers.runNixOSTest {
  name = "voxloom-module";

  nodes.machine = { pkgs, ... }: {
    imports = [ self.nixosModules.voxloom ];
    services.voxloom = {
      enable = true;
      settings = {
        source = { kind = "folder"; path = "/srv/ebooks"; };
      };
    };
    systemd.tmpfiles.rules = [ "d /srv/ebooks 0755 root root -" ];
    systemd.services.voxloom.serviceConfig.ReadOnlyPaths = [ "/srv/ebooks" ];
    environment.systemPackages = [ pkgs.curl ];
  };

  testScript = ''
    machine.wait_for_unit("voxloom.service")
    machine.wait_for_open_port(8787)
    machine.succeed("curl -sf http://127.0.0.1:8787/api/v1/health/ready")
    machine.succeed("curl -sf http://127.0.0.1:8787/api/v1/openapi.json | grep -q '/api/v1/jobs'")
    # Loopback only; nothing opened in the firewall.
    machine.succeed("ss -ltn | grep '127.0.0.1:8787'")
    machine.fail("ss -ltn | grep -E '(0.0.0.0|\\[::\\]):8787'")
    # Sandboxing is in effect.
    out = machine.succeed("systemd-analyze security voxloom.service --no-pager")
    print(out)
    machine.succeed("systemctl show voxloom.service -p NoNewPrivileges | grep yes")
  '';
}

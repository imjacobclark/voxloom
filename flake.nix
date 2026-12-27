{
  description = "Voxloom: self-hosted ebook to audiobook and podcast platform";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f system nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (system: pkgs: rec {
        voxloom = pkgs.callPackage ./nix/voxloom-nixos/package.nix { };
        voxloom-nixos = voxloom;
        default = voxloom;
      });

      overlays.default = final: _prev: {
        voxloom = final.callPackage ./nix/voxloom-nixos/package.nix { };
      };

      nixosModules = {
        voxloom = import ./nix/voxloom-nixos/module.nix self;
        default = self.nixosModules.voxloom;
      };

      checks = forAll (system: pkgs: {
        package = self.packages.${system}.voxloom;
        module-test = import ./nix/voxloom-nixos/tests/module.nix { inherit pkgs self; };
        # Evaluation-only: a configuration that enables model fetching with an accepted licence must evaluate.
        # A model whose licence has not been accepted must fail evaluation with a clear message.
        models-licence-refused =
          let
            sys = nixpkgs.lib.nixosSystem {
              inherit system;
              modules = [
                self.nixosModules.voxloom
                {
                  boot.loader.grub.enable = false;
                  fileSystems."/" = { device = "none"; fsType = "tmpfs"; };
                  system.stateVersion = "25.05";
                  services.voxloom = {
                    enable = true;
                    settings.source = { kind = "folder"; path = "/srv/ebooks"; };
                    models.huggingface = [ "fishaudio/s2-pro" ];
                  };
                }
              ];
            };
            failed = builtins.filter (a: !a.assertion) sys.config.assertions;
          in
          assert builtins.length failed == 1;
          assert nixpkgs.lib.hasInfix "fish-audio-research-license" (builtins.head failed).message;
          pkgs.writeText "models-licence-refused" "ok";
        models-eval =
          let
            sys = nixpkgs.lib.nixosSystem {
              inherit system;
              modules = [
                self.nixosModules.voxloom
                {
                  boot.loader.grub.enable = false;
                  fileSystems."/" = { device = "none"; fsType = "tmpfs"; };
                  system.stateVersion = "25.05";
                  services.voxloom = {
                    enable = true;
                    settings.source = { kind = "folder"; path = "/srv/ebooks"; };
                    models.huggingface = [ "fishaudio/s2-pro" ];
                    models.acceptedLicences = [ "fish-audio-research-license" ];
                  };
                }
              ];
            };
          in
          pkgs.writeText "models-eval" (builtins.unsafeDiscardStringContext sys.config.system.build.toplevel.drvPath);
      });

      devShells = forAll (_system: pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc clippy rustfmt cargo-deny cargo-audit ffmpeg gitleaks ];
        };
      });

      formatter = forAll (_system: pkgs: pkgs.nixpkgs-fmt);
    };
}

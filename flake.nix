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
      });

      devShells = forAll (_system: pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc clippy rustfmt cargo-deny cargo-audit ffmpeg gitleaks ];
        };
      });

      formatter = forAll (_system: pkgs: pkgs.nixpkgs-fmt);
    };
}

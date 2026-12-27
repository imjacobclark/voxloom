# voxloom-nixos: package entry point. The NixOS module needs the flake (`nixosModules.voxloom`).
{ pkgs ? import <nixpkgs> { } }:
{
  package = pkgs.callPackage ./package.nix { };
}

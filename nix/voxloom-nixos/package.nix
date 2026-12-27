{ lib, rustPlatform, pkg-config, sqlite }:

let
  workspace = ../..;
  manifest = builtins.fromTOML (builtins.readFile (workspace + "/Cargo.toml"));
in
rustPlatform.buildRustPackage {
  pname = "voxloom";
  version = manifest.workspace.package.version;

  src = lib.fileset.toSource {
    root = workspace;
    fileset = lib.fileset.unions [
      (workspace + "/Cargo.toml")
      (workspace + "/Cargo.lock")
      (workspace + "/crates")
      (workspace + "/tests")
      (workspace + "/clippy.toml")
    ];
  };
  cargoLock.lockFile = workspace + "/Cargo.lock";

  # sqlx is built with `sqlite-unbundled`: link nixpkgs' patched SQLite (see ADR-0006).
  nativeBuildInputs = [ pkg-config rustPlatform.bindgenHook ];
  buildInputs = [ sqlite ];
  cargoBuildFlags = [ "-p" "voxloom" "-p" "voxloom-server" ];

  # CPU-only unit, contract, integration and end-to-end tests (no network, GPU or models needed).
  doCheck = true;
  cargoTestFlags = [ "--workspace" ];

  meta = {
    description = "Self-hosted ebook to audiobook and podcast platform";
    license = lib.licenses.asl20;
    mainProgram = "voxloom";
    platforms = lib.platforms.linux;
  };
}

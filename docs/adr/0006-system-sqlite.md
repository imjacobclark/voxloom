# ADR-0006: Link the system SQLite

**Status:** accepted

`sqlx 0.9` pins `libsqlite3-sys 0.30`, whose bundled SQLite predates 3.54.0 and is affected by CVE-2026-119375 (RUSTSEC-2026-0459).
Voxloom builds sqlx with `sqlite-unbundled`, so no vulnerable C copy is compiled in; the system library is linked (nixpkgs on NixOS).
At startup Voxloom logs a warning if the linked SQLite is older than 3.54.0. The database directory is private to the service user.

Because `cargo audit` and `cargo deny` still flag the crate by version, the advisory is ignored with this justification
(`.cargo/audit.toml`, `deny.toml`). **Exit condition:** sqlx adopts `libsqlite3-sys >= 0.39`.

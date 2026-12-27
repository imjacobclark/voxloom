# Dependency advisory exceptions

| Advisory | Crate | Why ignored | Exit condition |
| --- | --- | --- | --- |
| RUSTSEC-2026-0459 (CVE-2026-119375) | `libsqlite3-sys` 0.30.x | Concerns the *bundled* C SQLite. Voxloom builds sqlx with `sqlite-unbundled` and links the system SQLite, warns at startup if it is older than 3.54.0, and keeps the database in a service-private directory. See [ADR-0006](../adr/0006-system-sqlite.md). | sqlx uses `libsqlite3-sys >= 0.39` |
| RUSTSEC-2026-0543 | `chrono` | Marked unmaintained; no vulnerability. | Migrate timestamps to `time` or `jiff` |

Exceptions are mirrored in `.cargo/audit.toml` and `deny.toml`. OSV-Scanner and Trivy are expected to report the same two
items; they are reviewed here rather than silenced globally.

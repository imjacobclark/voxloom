# ADR-0002: Durable workflow state in SQLite

**Status:** accepted

Jobs, books, profiles and media metadata are stored in SQLite (WAL, SQLx). One process claims work, so a table with an
atomic compare-and-swap claim gives durable queueing, restart recovery and idempotent submission without Redis, Kafka or
a workflow platform. Migrations are an append-only list applied in a transaction.

**Revisit when:** more than one Voxloom process must claim work, or throughput outgrows a single SQLite writer.

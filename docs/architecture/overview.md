# Architecture overview

Voxloom is a **modular monolith** in Rust using pragmatic domain-driven design with ports and adapters.

```
            ┌───────────────────────────── voxloom-server ─────────────────────────────┐
 HTTP ────▶ │ api (Axum, utoipa)   worker (claims jobs)   metrics   telemetry   config │
            └───────────────┬───────────────────────────────┬──────────────────────────┘
                            │ composition root (only place concrete adapters are chosen)
            ┌───────────────▼──────────────┐        ┌───────▼──────────────────────────────┐
            │         voxloom-core         │◀ports─▶│           voxloom-adapters           │
            │ catalogue · audiobook        │        │ sqlite · bookorbit · folder source   │
            │ podcast · media · workflow   │        │ audiobookshelf · process runner      │
            │ configuration · application  │        │ provider probes (ollama, openrouter, │
            └──────────────────────────────┘        │ tts, open notebook)                  │
                                                    └──────────────────────────────────────┘
```

## Bounded contexts (`voxloom-core::domain`)

| Context | Responsibility |
| --- | --- |
| `catalogue` | Books, source names, external ids, content hashes |
| `audiobook` | Audiobook output formats |
| `podcast` | Speakers and podcast constraints |
| `media` | Published media and links to the target item |
| `workflow` | Job state machine, retry policy, checkpoints, idempotency |
| `configuration` | Generation profiles and the processing window |

## Workflow

`Discovered → Queued → Extracting → Generating → Validating → Publishing → Completed`, with explicit `Failed`
(retryable or permanent) and `Cancelled`. Every transition goes through `Job::apply`, a pure function covered by property
tests: terminal states are never left, a failed command never mutates the job, the attempt budget is respected.

* **Idempotency** – submission is keyed (default: kind + book + profile); the same key returns the existing job.
* **Checkpointing** – each finished stage is stored in the job; resume skips completed stages.
* **Retry** – retryable failures are rescheduled with exponential backoff until the attempt budget is spent; operators can force a retry.
* **Cancellation** – idle jobs cancel immediately; running jobs stop at the next stage boundary.
* **Recovery** – at startup, jobs left in an active state are re-queued (a crash loop that exhausts the budget is failed).
* **Atomic output** – generators write to `output.partial` and rename to `output` on success; publishing is idempotent.
* **Concurrency control** – jobs carry a version; saves are compare-and-swap, claims are atomic.

State lives in SQLite (WAL). No Redis, Kafka or workflow engine: a single-node queue with a durable table is sufficient
for this workload (see [ADR-0002](../adr/0002-sqlite-workflow-state.md)).

## Ports

`BookSource`, `MediaGenerator`, `MediaPublisher`, `ProviderProbe`, `JobRepository`, `BookRepository`,
`ProfileRepository`, `MediaRepository`, `Clock`, `EventSink`. Replace an integration by implementing the port and
changing the composition root; domain code is untouched.

## What Voxloom does not do

Ebook conversion, speech synthesis, LLM inference, playback and RSS are delegated to upstream tools. Voxloom's custom UI
is limited to operations: job status, failures, retry/cancel/regenerate and integration health.

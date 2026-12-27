# Observability

* **Logs:** structured JSON on stdout (journald-compatible). `telemetry.log_format = "text"` for development.
* **Traces:** OpenTelemetry over OTLP/HTTP when `telemetry.otlp_endpoint` is set (spans per job via `tracing`).
* **Metrics:** Prometheus text at `GET /api/v1/metrics` (bearer-protected when auth is on).

| Metric | Meaning |
| --- | --- |
| `voxloom_queue_depth`, `voxloom_jobs{state}` | Queue depth and jobs per state |
| `voxloom_job_duration_seconds_{sum,count}{kind}` | End-to-end job duration |
| `voxloom_stage_duration_seconds_{sum,count}{kind,stage}` | Per-stage duration |
| `voxloom_job_failures_total{kind,stage,retryable}`, `voxloom_job_retries_total`, `voxloom_jobs_recovered_total` | Failure, retry and recovery rates |
| `voxloom_publications_total{kind,target,result}` | Publication success |
| `voxloom_audio_seconds_generated_total{kind}` | Audio produced (needs `ffprobe`); TTS throughput = `rate(audio_seconds) / rate(stage_duration_sum{stage="generating"})` |
| `voxloom_work_dir_bytes` | Storage used by scratch and output |
| `voxloom_gpu_utilization_percent{gpu}` | When `telemetry.gpu_metrics = true` (uses `nvidia-smi`) |

**LLM usage and cost** are not reported: inference happens inside upstream tools. Use the provider's own dashboards (for
example OpenRouter's) or have the upstream tool report usage.

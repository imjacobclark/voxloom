//! Prometheus-compatible metrics, fed by domain events and refreshed gauges at scrape time.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Mutex;

use voxloom_core::domain::workflow::JobState;
use voxloom_core::events::{DomainEvent, EventSink};

#[derive(Default)]
struct Inner {
    counters: BTreeMap<String, f64>,
    sums: BTreeMap<String, (f64, u64)>,
}

#[derive(Default)]
pub struct Metrics {
    inner: Mutex<Inner>,
}

/// Point-in-time values collected when `/metrics` is scraped.
#[derive(Default)]
pub struct Gauges {
    pub jobs_by_state: Vec<(JobState, u64)>,
    pub storage_bytes: Option<u64>,
    pub gpu_utilization: Vec<(String, f64)>,
}

impl Metrics {
    fn inc(&self, series: String, by: f64) {
        if let Ok(mut g) = self.inner.lock() {
            *g.counters.entry(series).or_insert(0.0) += by;
        }
    }
    fn observe(&self, series: String, value: f64) {
        if let Ok(mut g) = self.inner.lock() {
            let e = g.sums.entry(series).or_insert((0.0, 0));
            e.0 += value;
            e.1 += 1;
        }
    }

    pub fn render(&self, gauges: &Gauges) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# HELP voxloom_build_info Build information.\n# TYPE voxloom_build_info gauge\nvoxloom_build_info{{version=\"{}\"}} 1", env!("CARGO_PKG_VERSION"));
        let _ = writeln!(
            out,
            "# HELP voxloom_jobs Jobs by workflow state.\n# TYPE voxloom_jobs gauge"
        );
        for s in JobState::ALL {
            let n = gauges
                .jobs_by_state
                .iter()
                .find(|(st, _)| *st == s)
                .map_or(0, |(_, n)| *n);
            let _ = writeln!(out, "voxloom_jobs{{state=\"{s}\"}} {n}");
        }
        let queued = gauges
            .jobs_by_state
            .iter()
            .find(|(s, _)| *s == JobState::Queued)
            .map_or(0, |(_, n)| *n);
        let _ = writeln!(out, "# HELP voxloom_queue_depth Jobs waiting to run.\n# TYPE voxloom_queue_depth gauge\nvoxloom_queue_depth {queued}");
        if let Some(b) = gauges.storage_bytes {
            let _ = writeln!(out, "# HELP voxloom_work_dir_bytes Bytes used by the work directory.\n# TYPE voxloom_work_dir_bytes gauge\nvoxloom_work_dir_bytes {b}");
        }
        if !gauges.gpu_utilization.is_empty() {
            let _ = writeln!(out, "# HELP voxloom_gpu_utilization_percent GPU utilisation from nvidia-smi.\n# TYPE voxloom_gpu_utilization_percent gauge");
            for (i, v) in &gauges.gpu_utilization {
                let _ = writeln!(out, "voxloom_gpu_utilization_percent{{gpu=\"{i}\"}} {v}");
            }
        }
        if let Ok(g) = self.inner.lock() {
            let mut last = "";
            for (series, v) in &g.counters {
                let name = series.split('{').next().unwrap_or(series);
                if name != last {
                    let _ = writeln!(out, "# TYPE {name} counter");
                    last = name;
                }
                let _ = writeln!(out, "{series} {v}");
            }
            for (series, (sum, count)) in &g.sums {
                let (name, labels) = series
                    .split_once('{')
                    .map_or((series.as_str(), String::new()), |(n, l)| {
                        (n, format!("{{{l}"))
                    });
                let _ = writeln!(
                    out,
                    "{name}_sum{labels} {sum}\n{name}_count{labels} {count}"
                );
            }
        }
        out
    }
}

impl EventSink for Metrics {
    fn emit(&self, event: &DomainEvent) {
        match event {
            DomainEvent::JobSubmitted { kind, .. } => self.inc(
                format!("voxloom_jobs_submitted_total{{kind=\"{}\"}}", kind.as_str()),
                1.0,
            ),
            DomainEvent::JobStarted { kind, attempt, .. } => {
                self.inc(
                    format!("voxloom_jobs_started_total{{kind=\"{}\"}}", kind.as_str()),
                    1.0,
                );
                if *attempt > 1 {
                    self.inc(
                        format!("voxloom_job_retries_total{{kind=\"{}\"}}", kind.as_str()),
                        1.0,
                    );
                }
            }
            DomainEvent::StageCompleted {
                kind,
                stage,
                took,
                audio_secs,
                ..
            } => {
                self.observe(
                    format!(
                        "voxloom_stage_duration_seconds{{kind=\"{}\",stage=\"{stage}\"}}",
                        kind.as_str()
                    ),
                    took.as_secs_f64(),
                );
                if let (JobState::Validating, Some(s)) = (stage, audio_secs) {
                    self.inc(
                        format!(
                            "voxloom_audio_seconds_generated_total{{kind=\"{}\"}}",
                            kind.as_str()
                        ),
                        *s,
                    );
                }
            }
            DomainEvent::JobCompleted { kind, took, .. } => {
                self.inc(
                    format!("voxloom_jobs_completed_total{{kind=\"{}\"}}", kind.as_str()),
                    1.0,
                );
                self.observe(
                    format!("voxloom_job_duration_seconds{{kind=\"{}\"}}", kind.as_str()),
                    took.as_secs_f64(),
                );
            }
            DomainEvent::JobFailed {
                kind,
                stage,
                retryable,
                will_retry,
                ..
            } => {
                self.inc(format!("voxloom_job_failures_total{{kind=\"{}\",stage=\"{stage}\",retryable=\"{retryable}\"}}", kind.as_str()), 1.0);
                if *will_retry {
                    self.inc(
                        format!(
                            "voxloom_job_retries_scheduled_total{{kind=\"{}\"}}",
                            kind.as_str()
                        ),
                        1.0,
                    );
                }
            }
            DomainEvent::JobCancelled { kind, .. } => self.inc(
                format!("voxloom_jobs_cancelled_total{{kind=\"{}\"}}", kind.as_str()),
                1.0,
            ),
            DomainEvent::JobRecovered { kind, .. } => self.inc(
                format!("voxloom_jobs_recovered_total{{kind=\"{}\"}}", kind.as_str()),
                1.0,
            ),
            DomainEvent::Published {
                kind,
                target,
                success,
                ..
            } => self.inc(
                format!(
                    "voxloom_publications_total{{kind=\"{}\",target=\"{target}\",result=\"{}\"}}",
                    kind.as_str(),
                    if *success { "success" } else { "failure" }
                ),
                1.0,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use voxloom_core::domain::workflow::{JobId, JobKind};

    #[test]
    fn renders_counters_and_gauges() {
        let m = Metrics::default();
        m.emit(&DomainEvent::JobCompleted {
            job: JobId::new(),
            kind: JobKind::Audiobook,
            took: Duration::from_secs(2),
        });
        m.emit(&DomainEvent::Published {
            job: JobId::new(),
            kind: JobKind::Podcast,
            target: "audiobookshelf".into(),
            success: true,
        });
        let text = m.render(&Gauges {
            jobs_by_state: vec![(JobState::Queued, 3)],
            ..Default::default()
        });
        assert!(text.contains("voxloom_queue_depth 3"));
        assert!(text.contains("voxloom_jobs_completed_total{kind=\"audiobook\"} 1"));
        assert!(text.contains("voxloom_job_duration_seconds_sum{kind=\"audiobook\"} 2"));
        assert!(text.contains("voxloom_publications_total{kind=\"podcast\",target=\"audiobookshelf\",result=\"success\"} 1"));
    }
}

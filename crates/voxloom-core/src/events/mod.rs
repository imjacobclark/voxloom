//! Domain events, emitted for metrics, logging and future subscribers.

use std::time::Duration;

use crate::domain::workflow::{JobId, JobKind, JobState};

#[derive(Debug, Clone)]
pub enum DomainEvent {
    JobSubmitted {
        job: JobId,
        kind: JobKind,
    },
    JobStarted {
        job: JobId,
        kind: JobKind,
        attempt: u32,
    },
    StageCompleted {
        job: JobId,
        kind: JobKind,
        stage: JobState,
        took: Duration,
        audio_secs: Option<f64>,
    },
    JobCompleted {
        job: JobId,
        kind: JobKind,
        took: Duration,
    },
    JobFailed {
        job: JobId,
        kind: JobKind,
        stage: JobState,
        retryable: bool,
        will_retry: bool,
    },
    JobCancelled {
        job: JobId,
        kind: JobKind,
    },
    JobRecovered {
        job: JobId,
        kind: JobKind,
    },
    Published {
        job: JobId,
        kind: JobKind,
        target: String,
        success: bool,
    },
}

pub trait EventSink: Send + Sync {
    fn emit(&self, event: &DomainEvent);
}

/// Discards events.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullSink;
impl EventSink for NullSink {
    fn emit(&self, _event: &DomainEvent) {}
}

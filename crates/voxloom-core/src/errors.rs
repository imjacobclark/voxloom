//! Error types shared across the core.

use thiserror::Error;

/// A value failed domain validation.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum ValidationError {
    #[error("{field} must not be empty")]
    Empty { field: &'static str },
    #[error("{field} is longer than {max} characters")]
    TooLong { field: &'static str, max: usize },
    #[error("{field} contains disallowed characters")]
    BadCharacters { field: &'static str },
    #[error("{field} is malformed: {reason}")]
    Malformed { field: &'static str, reason: String },
}

/// A workflow command was not legal in the job's current state.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum TransitionError {
    #[error("command `{command}` is not allowed while job is `{state}`")]
    Illegal {
        command: &'static str,
        state: String,
    },
    #[error("job has no retry budget left ({attempt}/{max})")]
    RetriesExhausted { attempt: u32, max: u32 },
    #[error("job failure is not retryable; use a forced retry")]
    NotRetryable,
}

/// Persistence failure, independent of the storage technology.
#[derive(Debug, Error)]
pub enum RepoError {
    #[error("record not found")]
    NotFound,
    /// Optimistic-concurrency failure: someone else changed the record first.
    #[error("record was modified concurrently")]
    Conflict,
    #[error("storage backend error: {0}")]
    Backend(String),
}

/// Failure of one workflow stage. `retryable` drives the retry policy.
#[derive(Debug, Clone, Error)]
#[error("{message}")]
pub struct StageError {
    pub message: String,
    pub retryable: bool,
    pub deferred_until: Option<chrono::DateTime<chrono::Utc>>,
}

impl StageError {
    pub fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
            deferred_until: None,
        }
    }
    pub fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
            deferred_until: None,
        }
    }
    /// An upstream dependency is not ready. Waiting does not spend a generation attempt.
    pub fn deferred(message: impl Into<String>, until: chrono::DateTime<chrono::Utc>) -> Self {
        Self { message: message.into(), retryable: true, deferred_until: Some(until) }
    }
}

/// Top-level error of application services.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error(transparent)]
    Validation(#[from] ValidationError),
    #[error(transparent)]
    Transition(#[from] TransitionError),
    #[error(transparent)]
    Repository(#[from] RepoError),
    #[error("{0} not found")]
    NotFound(String),
    #[error("source error: {0}")]
    Source(String),
}

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::RetryPolicy;
use crate::domain::{catalogue::BookId, configuration::ProfileId};
use crate::errors::{TransitionError, ValidationError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(pub Uuid);

impl JobId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}
impl Default for JobId {
    fn default() -> Self {
        Self::new()
    }
}
impl std::fmt::Display for JobId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::str::FromStr for JobId {
    type Err = ValidationError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s)
            .map(Self)
            .map_err(|e| ValidationError::Malformed {
                field: "job_id",
                reason: e.to_string(),
            })
    }
}

/// What a job produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Audiobook,
    Podcast,
    Research,
    /// One podcast episode per chapter.
    PodcastSeries,
}

impl JobKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Audiobook => "audiobook",
            Self::Podcast => "podcast",
            Self::Research => "research",
            Self::PodcastSeries => "podcast_series",
        }
    }
}
impl std::str::FromStr for JobKind {
    type Err = ValidationError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "audiobook" => Ok(Self::Audiobook),
            "podcast" => Ok(Self::Podcast),
            "research" => Ok(Self::Research),
            "podcast_series" => Ok(Self::PodcastSeries),
            other => Err(ValidationError::Malformed {
                field: "kind",
                reason: format!("unknown kind `{other}`"),
            }),
        }
    }
}

/// Client-supplied or derived key that makes submission idempotent.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        if value.is_empty() {
            return Err(ValidationError::Empty {
                field: "idempotency_key",
            });
        }
        if value.len() > 200 {
            return Err(ValidationError::TooLong {
                field: "idempotency_key",
                max: 200,
            });
        }
        if !value.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(ValidationError::BadCharacters {
                field: "idempotency_key",
            });
        }
        Ok(Self(value.to_owned()))
    }

    /// Natural key: one job per (kind, book, profile).
    pub fn natural(kind: JobKind, book: &BookId, profile: &ProfileId) -> Self {
        Self(format!("{}:{}:{}", kind.as_str(), book, profile))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for IdempotencyKey {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(&value)
    }
}
impl From<IdempotencyKey> for String {
    fn from(v: IdempotencyKey) -> Self {
        v.0
    }
}

/// Explicit workflow state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Discovered,
    Queued,
    Extracting,
    Generating,
    Validating,
    Publishing,
    Completed,
    Failed,
    Cancelled,
}

impl JobState {
    pub const ALL: [JobState; 9] = [
        Self::Discovered,
        Self::Queued,
        Self::Extracting,
        Self::Generating,
        Self::Validating,
        Self::Publishing,
        Self::Completed,
        Self::Failed,
        Self::Cancelled,
    ];
    /// States in which a worker is (or was, before a crash) executing the job.
    pub const ACTIVE: [JobState; 4] = [
        Self::Extracting,
        Self::Generating,
        Self::Validating,
        Self::Publishing,
    ];

    pub fn is_active(self) -> bool {
        Self::ACTIVE.contains(&self)
    }
    /// No further transition is possible except operator-forced ones.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled)
    }
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Discovered => "discovered",
            Self::Queued => "queued",
            Self::Extracting => "extracting",
            Self::Generating => "generating",
            Self::Validating => "validating",
            Self::Publishing => "publishing",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
    fn next(self) -> Option<Self> {
        match self {
            Self::Extracting => Some(Self::Generating),
            Self::Generating => Some(Self::Validating),
            Self::Validating => Some(Self::Publishing),
            Self::Publishing => Some(Self::Completed),
            _ => None,
        }
    }
}
impl std::fmt::Display for JobState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
impl std::str::FromStr for JobState {
    type Err = ValidationError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|st| st.as_str() == s)
            .ok_or_else(|| ValidationError::Malformed {
                field: "state",
                reason: format!("unknown state `{s}`"),
            })
    }
}

/// Why a job is in [`JobState::Failed`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// The active state in which the failure happened.
    pub stage: JobState,
    pub message: String,
    pub retryable: bool,
}

/// Durable progress record. Stages listed in `completed` are skipped on resume.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub completed: Vec<JobState>,
    pub artifacts: BTreeMap<String, String>,
}

impl Checkpoint {
    pub fn is_done(&self, stage: JobState) -> bool {
        self.completed.contains(&stage)
    }
    pub fn mark_done(&mut self, stage: JobState) {
        if !self.is_done(stage) {
            self.completed.push(stage);
        }
    }
    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        self.artifacts.insert(key.to_owned(), value.into());
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.artifacts.get(key).map(String::as_str)
    }
}

/// Everything that can happen to a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobCommand {
    Enqueue,
    Start,
    Advance,
    Fail {
        message: String,
        retryable: bool,
    },
    /// Wait for an upstream dependency without spending a generation attempt.
    Defer { message: String, until: DateTime<Utc> },
    /// Move a failed job back to the queue. `force` overrides "not retryable" and the attempt budget.
    Retry {
        force: bool,
        policy: RetryPolicy,
    },
    Cancel,
    /// Restart recovery: an active job found after a crash goes back to the queue.
    Recover,
    /// A controlled shutdown interrupted work without a generation failure.
    PauseForShutdown,
}

impl JobCommand {
    fn name(&self) -> &'static str {
        match self {
            Self::Enqueue => "enqueue",
            Self::Start => "start",
            Self::Advance => "advance",
            Self::Fail { .. } => "fail",
            Self::Defer { .. } => "defer",
            Self::Retry { .. } => "retry",
            Self::Cancel => "cancel",
            Self::Recover => "recover",
            Self::PauseForShutdown => "pause for shutdown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    pub kind: JobKind,
    pub book_id: BookId,
    pub profile_id: ProfileId,
    pub idempotency_key: IdempotencyKey,
    pub state: JobState,
    /// Number of runs started so far.
    pub attempt: u32,
    pub max_attempts: u32,
    /// Earliest time the job may be claimed again (retry backoff).
    pub not_before: Option<DateTime<Utc>>,
    pub checkpoint: Checkpoint,
    pub failure: Option<Failure>,
    /// Cooperative cancellation flag, honoured at stage boundaries.
    pub cancel_requested: bool,
    /// Optimistic-concurrency token maintained by the repository.
    pub version: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Job {
    pub fn new(
        kind: JobKind,
        book_id: BookId,
        profile_id: ProfileId,
        idempotency_key: IdempotencyKey,
        max_attempts: u32,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            id: JobId::new(),
            kind,
            book_id,
            profile_id,
            idempotency_key,
            state: JobState::Discovered,
            attempt: 0,
            max_attempts: max_attempts.max(1),
            not_before: None,
            checkpoint: Checkpoint::default(),
            failure: None,
            cancel_requested: false,
            version: 0,
            created_at: now,
            updated_at: now,
        }
    }

    /// Apply a command. On error the job is left unchanged.
    pub fn apply(
        &mut self,
        command: JobCommand,
        now: DateTime<Utc>,
    ) -> Result<(), TransitionError> {
        use JobState as S;
        let illegal = |c: &JobCommand, s: S| TransitionError::Illegal {
            command: c.name(),
            state: s.to_string(),
        };

        match (&command, self.state) {
            (JobCommand::Enqueue, S::Discovered) => self.state = S::Queued,
            (JobCommand::Start, S::Queued) => {
                self.state = S::Extracting;
                self.attempt += 1;
                self.not_before = None;
                self.failure = None;
            }
            (JobCommand::Advance, s) if s.is_active() => {
                let next = s.next().ok_or_else(|| illegal(&command, s))?;
                self.state = next;
                if next == S::Completed {
                    self.failure = None;
                }
            }
            (JobCommand::Fail { message, retryable }, s) if s.is_active() => {
                self.failure = Some(Failure {
                    stage: s,
                    message: message.clone(),
                    retryable: *retryable,
                });
                self.state = S::Failed;
            }
            (JobCommand::Defer { message, until }, s) if s.is_active() => {
                self.failure = Some(Failure { stage: s, message: message.clone(), retryable: true });
                self.attempt = self.attempt.saturating_sub(1);
                self.not_before = Some(*until);
                self.state = S::Queued;
            }
            (JobCommand::Retry { force, policy }, S::Failed) => {
                let retryable = self.failure.as_ref().is_some_and(|f| f.retryable);
                if !*force {
                    if !retryable {
                        return Err(TransitionError::NotRetryable);
                    }
                    if self.attempt >= self.max_attempts {
                        return Err(TransitionError::RetriesExhausted {
                            attempt: self.attempt,
                            max: self.max_attempts,
                        });
                    }
                }
                self.not_before = if *force {
                    None
                } else {
                    let delay = policy.delay_after(self.attempt.max(1));
                    chrono::Duration::from_std(delay)
                        .ok()
                        .and_then(|d| now.checked_add_signed(d))
                };
                if *force {
                    self.attempt = 0;
                }
                self.state = S::Queued;
            }
            (JobCommand::Cancel, s) if !s.is_terminal() => {
                self.state = S::Cancelled;
                self.not_before = None;
            }
            (JobCommand::Recover, s) if s.is_active() => {
                if self.attempt >= self.max_attempts {
                    // Crash loop: every attempt died mid-run. Stop burning resources.
                    self.failure = Some(Failure {
                        stage: s,
                        message: "interrupted by restart too many times".into(),
                        retryable: false,
                    });
                    self.state = S::Failed;
                } else {
                    self.state = S::Queued;
                }
            }
            (JobCommand::PauseForShutdown, s) if s.is_active() => {
                self.attempt = self.attempt.saturating_sub(1);
                self.not_before = None;
                self.state = S::Queued;
            }
            (_, s) => return Err(illegal(&command, s)),
        }
        self.updated_at = now;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::time::Duration;

    fn job(max_attempts: u32) -> Job {
        Job::new(
            JobKind::Audiobook,
            BookId::new(),
            ProfileId::new("default").unwrap(),
            IdempotencyKey::new("k").unwrap(),
            max_attempts,
            Utc::now(),
        )
    }

    fn policy() -> RetryPolicy {
        RetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_secs(10),
            max_delay: Duration::from_secs(100),
        }
    }

    #[test]
    fn happy_path() {
        let now = Utc::now();
        let mut j = job(3);
        for cmd in [JobCommand::Enqueue, JobCommand::Start] {
            j.apply(cmd, now).unwrap();
        }
        for expected in [
            JobState::Generating,
            JobState::Validating,
            JobState::Publishing,
            JobState::Completed,
        ] {
            j.apply(JobCommand::Advance, now).unwrap();
            assert_eq!(j.state, expected);
        }
        assert!(
            j.apply(JobCommand::Cancel, now).is_err(),
            "completed jobs cannot be cancelled"
        );
    }

    #[test]
    fn retryable_failure_backs_off() {
        let now = Utc::now();
        let mut j = job(3);
        j.apply(JobCommand::Enqueue, now).unwrap();
        j.apply(JobCommand::Start, now).unwrap();
        j.apply(
            JobCommand::Fail {
                message: "boom".into(),
                retryable: true,
            },
            now,
        )
        .unwrap();
        assert_eq!(j.failure.as_ref().unwrap().stage, JobState::Extracting);
        j.apply(
            JobCommand::Retry {
                force: false,
                policy: policy(),
            },
            now,
        )
        .unwrap();
        assert_eq!(j.state, JobState::Queued);
        assert_eq!(j.not_before, Some(now + chrono::Duration::seconds(10)));
    }

    #[test]
    fn permanent_failure_needs_force() {
        let now = Utc::now();
        let mut j = job(3);
        j.apply(JobCommand::Enqueue, now).unwrap();
        j.apply(JobCommand::Start, now).unwrap();
        j.apply(
            JobCommand::Fail {
                message: "bad input".into(),
                retryable: false,
            },
            now,
        )
        .unwrap();
        assert_eq!(
            j.apply(
                JobCommand::Retry {
                    force: false,
                    policy: policy()
                },
                now
            ),
            Err(TransitionError::NotRetryable)
        );
        j.apply(
            JobCommand::Retry {
                force: true,
                policy: policy(),
            },
            now,
        )
        .unwrap();
        assert_eq!(j.attempt, 0);
    }

    #[test]
    fn retry_budget_is_enforced() {
        let now = Utc::now();
        let mut j = job(1);
        j.apply(JobCommand::Enqueue, now).unwrap();
        j.apply(JobCommand::Start, now).unwrap();
        j.apply(
            JobCommand::Fail {
                message: "x".into(),
                retryable: true,
            },
            now,
        )
        .unwrap();
        assert!(matches!(
            j.apply(
                JobCommand::Retry {
                    force: false,
                    policy: policy()
                },
                now
            ),
            Err(TransitionError::RetriesExhausted { .. })
        ));
    }

    #[test]
    fn recovery_requeues_then_gives_up_on_crash_loops() {
        let now = Utc::now();
        let mut j = job(2);
        j.apply(JobCommand::Enqueue, now).unwrap();
        j.apply(JobCommand::Start, now).unwrap();
        j.apply(JobCommand::Recover, now).unwrap();
        assert_eq!(j.state, JobState::Queued);
        j.apply(JobCommand::Start, now).unwrap();
        j.apply(JobCommand::Recover, now).unwrap();
        assert_eq!(j.state, JobState::Failed);
        assert!(!j.failure.as_ref().unwrap().retryable);
    }

    #[test]
    fn controlled_shutdown_preserves_checkpoints_and_retry_budget() {
        let now = Utc::now();
        let mut j = job(1);
        j.apply(JobCommand::Enqueue, now).unwrap();
        j.apply(JobCommand::Start, now).unwrap();
        j.checkpoint.mark_done(JobState::Extracting);
        j.apply(JobCommand::Advance, now).unwrap();
        j.apply(JobCommand::PauseForShutdown, now).unwrap();
        assert_eq!(j.state, JobState::Queued);
        assert_eq!(j.attempt, 0);
        assert!(j.checkpoint.is_done(JobState::Extracting));
        j.apply(JobCommand::Start, now).unwrap();
        assert_eq!(j.attempt, 1);
    }

    #[test]
    fn upstream_source_wait_does_not_consume_attempts() {
        let now = Utc::now();
        let mut j = job(1);
        j.apply(JobCommand::Enqueue, now).unwrap();
        let until = now + chrono::Duration::minutes(10);
        for _ in 0..3 {
            j.apply(JobCommand::Start, now).unwrap();
            j.apply(JobCommand::Defer { message: "Waiting for primary web source".into(), until }, now).unwrap();
            assert_eq!(j.state, JobState::Queued);
            assert_eq!(j.attempt, 0);
            assert_eq!(j.not_before, Some(until));
            assert!(j.failure.as_ref().unwrap().retryable);
        }
        j.apply(JobCommand::Start, until).unwrap();
        assert_eq!(j.attempt, 1);
        assert!(j.failure.is_none());
    }

    #[test]
    fn state_string_round_trip() {
        for s in JobState::ALL {
            assert_eq!(s.as_str().parse::<JobState>().unwrap(), s);
        }
    }

    fn command() -> impl Strategy<Value = JobCommand> {
        prop_oneof![
            Just(JobCommand::Enqueue),
            Just(JobCommand::Start),
            Just(JobCommand::Advance),
            any::<bool>().prop_map(|r| JobCommand::Fail {
                message: "e".into(),
                retryable: r
            }),
            any::<bool>().prop_map(|f| JobCommand::Retry {
                force: f,
                policy: RetryPolicy::default()
            }),
            Just(JobCommand::Cancel),
            Just(JobCommand::Recover),
            Just(JobCommand::PauseForShutdown),
        ]
    }

    proptest! {
        /// Whatever sequence of commands arrives, invariants hold.
        #[test]
        fn invariants_hold_for_any_command_sequence(cmds in proptest::collection::vec(command(), 0..60), max in 1u32..5) {
            let now = Utc::now();
            let mut j = job(max);
            let mut was_cancelled = false;
            for c in cmds {
                let before = j.clone();
                match j.apply(c, now) {
                    Err(_) => prop_assert_eq!(&before, &j, "failed commands must not mutate"),
                    Ok(()) => {
                        // Cancelled and Completed are never left except via nothing at all.
                        prop_assert!(!before.state.is_terminal(), "terminal state was left: {:?} -> {:?}", before.state, j.state);
                    }
                }
                if j.state == JobState::Cancelled { was_cancelled = true; }
                if was_cancelled { prop_assert_eq!(j.state, JobState::Cancelled); }
                // Failed always carries a failure record; Completed never does.
                if j.state == JobState::Failed { prop_assert!(j.failure.is_some()); }
                if j.state == JobState::Completed { prop_assert!(j.failure.is_none()); }
                // Unforced operation never exceeds the attempt budget.
                prop_assert!(j.attempt <= j.max_attempts);
            }
        }
    }
}

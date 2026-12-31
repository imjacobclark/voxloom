use std::sync::Arc;

use chrono::Utc;

use crate::domain::{
    catalogue::BookId,
    configuration::ProfileId,
    workflow::{IdempotencyKey, Job, JobCommand, JobId, JobKind, JobState, RetryPolicy},
};
use crate::errors::{CoreError, RepoError};
use crate::events::{DomainEvent, EventSink};
use crate::ports::{BookRepository, Clock, JobFilter, JobRepository, ProfileRepository};

#[derive(Debug, Clone)]
pub struct SubmitRequest {
    pub kind: JobKind,
    pub book_id: BookId,
    pub profile_id: ProfileId,
    /// Defaults to the natural key `(kind, book, profile)`.
    pub idempotency_key: Option<IdempotencyKey>,
}

/// Submission, cancellation, retry, regeneration and restart recovery.
#[derive(Clone)]
pub struct JobService {
    pub jobs: Arc<dyn JobRepository>,
    pub books: Arc<dyn BookRepository>,
    pub profiles: Arc<dyn ProfileRepository>,
    pub events: Arc<dyn EventSink>,
    pub clock: Arc<dyn Clock>,
    pub policy: RetryPolicy,
}

const CAS_RETRIES: usize = 5;

impl JobService {
    /// Idempotent submission. Returns the job and whether it was newly created.
    pub async fn submit(&self, req: SubmitRequest) -> Result<(Job, bool), CoreError> {
        if self.books.get(&req.book_id).await?.is_none() {
            return Err(CoreError::NotFound(format!("book {}", req.book_id)));
        }
        let profile = self
            .profiles
            .get(&req.profile_id)
            .await?
            .ok_or_else(|| CoreError::NotFound(format!("profile {}", req.profile_id)))?;
        let expected = match req.kind {
            JobKind::Audiobook => crate::domain::configuration::ProfileKind::Audiobook,
            JobKind::Research => crate::domain::configuration::ProfileKind::Research,
            JobKind::Podcast | JobKind::PodcastSeries => {
                crate::domain::configuration::ProfileKind::Podcast
            }
        };
        if profile.kind != expected {
            return Err(CoreError::Validation(
                crate::errors::ValidationError::Malformed {
                    field: "profile_id",
                    reason: format!(
                        "profile `{}` cannot be used for `{}` jobs",
                        profile.id,
                        req.kind.as_str()
                    ),
                },
            ));
        }
        let now = self.clock.now();
        let key = req
            .idempotency_key
            .unwrap_or_else(|| IdempotencyKey::natural(req.kind, &req.book_id, &req.profile_id));
        let mut job = Job::new(
            req.kind,
            req.book_id,
            req.profile_id,
            key,
            self.policy.max_attempts,
            now,
        );
        job.apply(JobCommand::Enqueue, now)?;
        let (stored, created) = self.jobs.insert_if_absent(&job).await?;
        if created {
            self.events.emit(&DomainEvent::JobSubmitted {
                job: stored.id,
                kind: stored.kind,
            });
        }
        Ok((stored, created))
    }

    pub async fn get(&self, id: &JobId) -> Result<Job, CoreError> {
        self.jobs
            .get(id)
            .await?
            .ok_or_else(|| CoreError::NotFound(format!("job {id}")))
    }

    pub async fn list(&self, filter: JobFilter) -> Result<Vec<Job>, CoreError> {
        Ok(self.jobs.list(&filter).await?)
    }

    /// Cancel a job. Idle jobs are cancelled immediately; running jobs stop at the next stage boundary.
    pub async fn cancel(&self, id: &JobId) -> Result<Job, CoreError> {
        for _ in 0..CAS_RETRIES {
            let mut job = self.get(id).await?;
            if job.state.is_active() {
                self.jobs.set_cancel_requested(id).await?;
                job.cancel_requested = true;
                return Ok(job);
            }
            job.apply(JobCommand::Cancel, self.clock.now())?;
            match self.jobs.save(&job).await {
                Ok(saved) => {
                    self.events.emit(&DomainEvent::JobCancelled {
                        job: saved.id,
                        kind: saved.kind,
                    });
                    return Ok(saved);
                }
                Err(RepoError::Conflict) => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(RepoError::Conflict.into())
    }

    /// Retry a failed job, resuming from its checkpoint.
    pub async fn retry(&self, id: &JobId, force: bool) -> Result<Job, CoreError> {
        for _ in 0..CAS_RETRIES {
            let mut job = self.get(id).await?;
            let policy = self.policy;
            job.apply(JobCommand::Retry { force, policy }, self.clock.now())?;
            // An operator-triggered retry should not wait out the backoff.
            job.not_before = None;
            match self.jobs.save(&job).await {
                Ok(saved) => return Ok(saved),
                Err(RepoError::Conflict) => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(RepoError::Conflict.into())
    }

    /// Start over from scratch as a **new** job (fresh checkpoint, fresh idempotency key).
    pub async fn regenerate(&self, id: &JobId) -> Result<Job, CoreError> {
        let old = self.get(id).await?;
        let key = IdempotencyKey::new(&format!("regen:{}:{}", old.id, uuid::Uuid::new_v4()))?;
        let (job, _) = self
            .submit(SubmitRequest {
                kind: old.kind,
                book_id: old.book_id,
                profile_id: old.profile_id,
                idempotency_key: Some(key),
            })
            .await?;
        Ok(job)
    }

    /// Run once at startup: requeue jobs that were mid-flight when the process died.
    pub async fn recover_interrupted(&self) -> Result<u64, CoreError> {
        self.requeue_interrupted(JobCommand::Recover).await
    }

    pub async fn pause_for_shutdown(&self) -> Result<u64, CoreError> {
        self.requeue_interrupted(JobCommand::PauseForShutdown).await
    }

    async fn requeue_interrupted(&self, command: JobCommand) -> Result<u64, CoreError> {
        let active = self
            .jobs
            .list(&JobFilter {
                states: JobState::ACTIVE.to_vec(),
                ..Default::default()
            })
            .await?;
        let mut n = 0;
        for mut job in active {
            let now = Utc::now();
            if job.apply(command.clone(), now).is_ok() {
                match self.jobs.save(&job).await {
                    Ok(saved) => {
                        n += 1;
                        self.events.emit(&DomainEvent::JobRecovered {
                            job: saved.id,
                            kind: saved.kind,
                        });
                    }
                    Err(RepoError::Conflict) => {}
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Ok(n)
    }
}

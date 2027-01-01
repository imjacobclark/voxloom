use std::sync::Arc;
use std::time::Instant;

use tracing::{info, warn};

use crate::domain::media::{MediaId, MediaItem};
use crate::domain::workflow::{Job, JobCommand, JobState, RetryPolicy};
use crate::errors::{RepoError, StageError};
use crate::events::{DomainEvent, EventSink};
use crate::ports::{
    BookRepository, Clock, GeneratorRegistry, JobRepository, MediaPublisher, MediaRepository,
    ProfileRepository, StageContext,
};

/// Executes one claimed job through its stages, checkpointing after each.
#[derive(Clone)]
pub struct Engine {
    pub jobs: Arc<dyn JobRepository>,
    pub books: Arc<dyn BookRepository>,
    pub profiles: Arc<dyn ProfileRepository>,
    pub media: Arc<dyn MediaRepository>,
    pub generators: GeneratorRegistry,
    pub publisher: Arc<dyn MediaPublisher>,
    pub events: Arc<dyn EventSink>,
    pub clock: Arc<dyn Clock>,
    pub policy: RetryPolicy,
}

const STAGES: [JobState; 4] = [
    JobState::Extracting,
    JobState::Generating,
    JobState::Validating,
    JobState::Publishing,
];

impl Engine {
    /// Run a job that has just been claimed (state `Extracting`). Never panics on stage failure;
    /// every outcome is persisted as a state.
    #[tracing::instrument(skip_all, fields(job = %job.id, kind = job.kind.as_str(), attempt = job.attempt))]
    pub async fn run(&self, mut job: Job) {
        let started = Instant::now();
        self.events.emit(&DomainEvent::JobStarted {
            job: job.id,
            kind: job.kind,
            attempt: job.attempt,
        });
        if let Err(e) = self.drive(&mut job, started).await {
            // Persistence trouble: leave the job in its active state. Restart recovery requeues it.
            warn!(error = %e, "stopped driving job; it will be recovered");
        }
    }

    async fn drive(&self, job: &mut Job, started: Instant) -> Result<(), RepoError> {
        let Some(book) = self.books.get(&job.book_id).await? else {
            return self
                .fail(job, StageError::permanent("book no longer exists"))
                .await;
        };
        let Some(profile) = self.profiles.get(&job.profile_id).await? else {
            return self
                .fail(job, StageError::permanent("profile no longer exists"))
                .await;
        };
        let Some(generator) = self.generators.get(job.kind).cloned() else {
            return self
                .fail(
                    job,
                    StageError::permanent(format!(
                        "no generator configured for {}",
                        job.kind.as_str()
                    )),
                )
                .await;
        };

        for stage in STAGES {
            debug_assert_eq!(job.state, stage);
            if !job.checkpoint.is_done(stage) {
                if self.jobs.is_cancel_requested(&job.id).await? {
                    return self.cancel(job).await;
                }
                let t = Instant::now();
                let mut checkpoint = job.checkpoint.clone();
                let result = {
                    let ctx = StageContext {
                        job,
                        book: &book,
                        profile: &profile,
                        checkpoint: &mut checkpoint,
                    };
                    match stage {
                        JobState::Extracting => generator.extract(ctx).await,
                        JobState::Generating => generator.generate(ctx).await,
                        JobState::Validating => generator.validate(ctx).await,
                        _ => self.publish(ctx).await,
                    }
                };
                job.checkpoint = checkpoint;
                if let Err(e) = result {
                    // Keep whatever partial progress the stage recorded.
                    return self.fail(job, e).await;
                }
                job.checkpoint.mark_done(stage);
                let audio_secs = job
                    .checkpoint
                    .get("duration_secs")
                    .and_then(|v| v.parse().ok());
                self.events.emit(&DomainEvent::StageCompleted {
                    job: job.id,
                    kind: job.kind,
                    stage,
                    took: t.elapsed(),
                    audio_secs,
                });
            }
            job.apply(JobCommand::Advance, self.clock.now())
                .map_err(|e| RepoError::Backend(e.to_string()))?;
            *job = self.jobs.save(job).await?;
        }
        info!("job completed");
        self.events.emit(&DomainEvent::JobCompleted {
            job: job.id,
            kind: job.kind,
            took: started.elapsed(),
        });
        Ok(())
    }

    async fn publish(&self, ctx: StageContext<'_>) -> Result<(), StageError> {
        if ctx.job.kind == crate::domain::workflow::JobKind::Research {
            return Ok(());
        }
        let (job_id, kind, book_id) = (ctx.job.id, ctx.job.kind, ctx.book.id);
        let duration = ctx
            .checkpoint
            .get("duration_secs")
            .and_then(|v| v.parse().ok());
        let outcome = self.publisher.publish(ctx).await;
        self.events.emit(&DomainEvent::Published {
            job: job_id,
            kind,
            target: self.publisher.name().to_owned(),
            success: outcome.is_ok(),
        });
        let published = outcome?;
        let item = MediaItem {
            id: MediaId::new(),
            job_id,
            book_id,
            kind,
            published,
            duration_secs: duration,
            created_at: self.clock.now(),
        };
        self.media
            .record(&item)
            .await
            .map_err(|e| StageError::retryable(format!("recording media: {e}")))
    }

    async fn cancel(&self, job: &mut Job) -> Result<(), RepoError> {
        job.apply(JobCommand::Cancel, self.clock.now())
            .map_err(|e| RepoError::Backend(e.to_string()))?;
        *job = self.jobs.save(job).await?;
        self.events.emit(&DomainEvent::JobCancelled {
            job: job.id,
            kind: job.kind,
        });
        Ok(())
    }

    async fn fail(&self, job: &mut Job, error: StageError) -> Result<(), RepoError> {
        let stage = job.state;
        if let Some(until) = error.deferred_until {
            info!(stage = %stage, %until, "Waiting for dependency: {}", error.message);
            job.apply(JobCommand::Defer { message: error.message, until }, self.clock.now())
                .map_err(|e| RepoError::Backend(e.to_string()))?;
            *job = self.jobs.save(job).await?;
            return Ok(());
        }
        warn!(stage = %stage, retryable = error.retryable, "stage failed: {}", error.message);
        job.apply(
            JobCommand::Fail {
                message: error.message.clone(),
                retryable: error.retryable,
            },
            self.clock.now(),
        )
        .map_err(|e| RepoError::Backend(e.to_string()))?;
        *job = self.jobs.save(job).await?;
        let will_retry = error.retryable && job.attempt < job.max_attempts;
        self.events.emit(&DomainEvent::JobFailed {
            job: job.id,
            kind: job.kind,
            stage,
            retryable: error.retryable,
            will_retry,
        });
        if will_retry {
            let policy = self.policy;
            job.apply(
                JobCommand::Retry {
                    force: false,
                    policy,
                },
                self.clock.now(),
            )
            .map_err(|e| RepoError::Backend(e.to_string()))?;
            *job = self.jobs.save(job).await?;
        }
        Ok(())
    }
}

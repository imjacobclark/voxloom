//! Background job runner: claims queued jobs and drives them with bounded concurrency.

use std::sync::Arc;
use std::path::PathBuf;
use std::time::Duration;

use chrono::Timelike;
use tokio::sync::{watch, Notify, Semaphore};
use tokio::task::JoinSet;
use tracing::{info, warn};
use voxloom_core::application::{Engine, JobService};
use voxloom_core::domain::configuration::ProcessingWindow;
use voxloom_core::domain::workflow::{JobCommand, JobState};
use voxloom_core::ports::{Clock, JobFilter, JobRepository};

pub struct Worker {
    pub reset: Arc<crate::reset::ResetControl>,
    pub jobs: Arc<dyn JobRepository>,
    pub engine: Engine,
    pub service: JobService,
    pub clock: Arc<dyn Clock>,
    pub concurrency: usize,
    pub poll: Duration,
    pub window: ProcessingWindow,
    pub wake: Arc<Notify>,
    pub grace: Duration,
    pub work_dir: PathBuf,
}

impl Worker {
    async fn recover_legacy_failures(&self) -> Result<(), voxloom_core::errors::CoreError> {
        let mut failed = Vec::new();
        for offset in (0..).step_by(500) {
            let page = self.jobs.list(&JobFilter { states: vec![JobState::Failed], limit: Some(500), offset: Some(offset), ..Default::default() }).await?;
            let complete = page.len() < 500;
            failed.extend(page);
            if complete { break; }
        }
        for mut job in failed {
            let recoverable = job.failure.as_ref().is_some_and(|failure| {
                failure.message.contains("Editorial evidence audit failed after two revisions")
                    || failure.message.starts_with("Primary web source requires a successful render")
                    || failure.message.starts_with("Waiting for a fresh primary web render")
                    || failure.message.starts_with("Waiting for the refreshed primary EPUB")
            });
            if !recoverable || job.cancel_requested || job.checkpoint.get("recovery_v6").is_some() {
                continue;
            }
            job.apply(JobCommand::Retry { force: true, policy: self.service.policy }, self.clock.now())?;
            job.checkpoint.set("recovery_v6", "true");
            self.jobs.save(&job).await?;
            info!(job = %job.id, "Requeued legacy editorial or source failure");
        }
        Ok(())
    }

    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        if !self.reset.paused() {
            if let Err(error) = self.recover_legacy_failures().await {
                warn!(%error, "Legacy failure recovery could not finish");
            }
            match self.service.recover_interrupted().await {
                Ok(0) => {}
                Ok(n) => info!(
                    recovered = n,
                    "requeued jobs interrupted by the previous shutdown"
                ),
                Err(e) => warn!(error = %e, "restart recovery failed"),
            }
        }
        let permits = Arc::new(Semaphore::new(self.concurrency.max(1)));
        let mut running = JoinSet::new();
        let mut reset = self.reset.subscribe();
        let mut maintenance = self.reset.subscribe_maintenance();
        while !*shutdown.borrow() {
            if self.reset.paused() {
                running.abort_all();
                while running.join_next().await.is_some() {}
                tokio::select! { _ = reset.changed() => {}, _ = shutdown.changed() => {} }
                continue;
            }
            let now = self.clock.now();
            if !self.reset.maintaining() && self.window.contains_hour(now.hour() as u8) {
                while let Ok(permit) = permits.clone().try_acquire_owned() {
                    let Ok(guard) = self.reset.gate.clone().try_read_owned() else {
                        break;
                    };
                    if self.reset.paused() || self.reset.maintaining() {
                        break;
                    }
                    match self.jobs.claim_next(now).await {
                        Ok(Some(job)) => {
                            let engine = self.engine.clone();
                            let jobs = self.jobs.clone();
                            let checkpoints = voxloom_adapters::pipeline::root(&self.work_dir).join(job.id.to_string()).join("checkpoints");
                            running.spawn(async move {
                                let id = job.id;
                                engine.run(job).await;
                                if jobs.get(&id).await.ok().flatten().is_some_and(|job| job.state == JobState::Completed) {
                                    let _ = tokio::fs::remove_dir_all(checkpoints).await;
                                }
                                drop(guard);
                                drop(permit);
                            });
                        }
                        Ok(None) => break,
                        Err(e) => {
                            warn!(error = %e, "claiming a job failed");
                            break;
                        }
                    }
                }
            }
            while running.try_join_next().is_some() {}
            tokio::select! {
                () = tokio::time::sleep(self.poll) => {}
                () = self.wake.notified() => {}
                _ = reset.changed() => {}
                _ = maintenance.changed() => {}
                _ = shutdown.changed() => {}
            }
        }
        info!("worker shutting down; waiting for running jobs");
        let drain = async { while running.join_next().await.is_some() {} };
        if tokio::time::timeout(self.grace, drain).await.is_err() {
            warn!("grace period elapsed; checkpointing running jobs for restart");
            running.abort_all();
            while running.join_next().await.is_some() {}
            if !self.reset.paused() {
                match self.service.pause_for_shutdown().await {
                    Ok(n) => info!(requeued = n, "jobs paused without consuming retry attempts"),
                    Err(e) => warn!(error = %e, "shutdown recovery will be attempted on restart"),
                }
            }
        }
    }
}

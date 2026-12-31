//! Background job runner: claims queued jobs and drives them with bounded concurrency.

use std::sync::Arc;
use std::time::Duration;

use chrono::Timelike;
use tokio::sync::{watch, Notify, Semaphore};
use tokio::task::JoinSet;
use tracing::{info, warn};
use voxloom_core::application::{Engine, JobService};
use voxloom_core::domain::configuration::ProcessingWindow;
use voxloom_core::ports::{Clock, JobRepository};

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
}

impl Worker {
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        if !self.reset.paused() {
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
                            running.spawn(async move {
                                engine.run(job).await;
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

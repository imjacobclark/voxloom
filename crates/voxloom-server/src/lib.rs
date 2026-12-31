//! `voxloom-server`: HTTP API, background worker and composition root.

pub mod api;
pub mod composition;
pub mod config;
pub mod error;
pub mod metrics;
pub mod pastes;
pub mod reset;
pub mod turbo;
pub mod state;
pub mod telemetry;
pub mod ui;
pub mod worker;

use std::time::Duration;

use tokio::sync::watch;
use tracing::{error, info};

pub use api::ApiDoc;
pub use config::Config;

/// Run the server until SIGINT/SIGTERM.
pub async fn run(config: Config) -> Result<(), Box<dyn std::error::Error>> {
    let app = composition::build(config).await?;
    let bind = app.config.server.bind;
    let router = api::router(app.state.clone(), &app.config.server);

    let (stop_tx, stop_rx) = watch::channel(false);
    let mut worker_stop = stop_rx.clone();
    let queue_state = app.state.clone();
    let worker = tokio::spawn(async move {
        if !queue_state.reset.paused() {
            let guard = queue_state.reset.gate.read().await;
            if !queue_state.reset.paused() {
                let result = tokio::select! {
                    result = crate::turbo::measure_queue(&queue_state, None) => Some(result),
                    _ = worker_stop.changed() => None,
                };
                if let Some(Err(error)) = result {
                    tracing::warn!(%error, "Could not measure queue");
                }
            }
            drop(guard);
        }
        app.worker.run(worker_stop).await;
    });
    app.state.reset.resume(app.state.clone()).await;

    let sync_every = app.config.worker.sync_interval_secs;
    if sync_every > 0 {
        let state = app.state.clone();
        let mut stop = stop_rx.clone();
        tokio::spawn(async move {
            let mut reset = state.reset.subscribe();
            let mut maintenance = state.reset.subscribe_maintenance();
            loop {
                if state.reset.paused() || state.reset.maintaining() {
                    tokio::select! { _ = reset.changed() => {}, _ = maintenance.changed() => {}, _ = stop.changed() => break }
                    continue;
                }
                let guard = state.reset.gate.read().await;
                if state.reset.paused() || state.reset.maintaining() {
                    drop(guard);
                    continue;
                }
                let result = tokio::select! { result = state.sync_and_enqueue() => Some(result), _ = reset.changed() => None, _ = maintenance.changed() => None, _ = stop.changed() => break };
                drop(guard);
                match result {
                    Some(Ok((r, n))) if !r.new_books.is_empty() => info!(
                        new = r.new_books.len(),
                        jobs = n,
                        "library sync found new books"
                    ),
                    Some(Err(e)) => error!(error = %e, "library sync failed"),
                    _ => {}
                }
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(sync_every)) => {}
                    _ = stop.changed() => break,
                    _ = reset.changed() => {},
                    _ = maintenance.changed() => {},
                }
            }
        });
    }

    if let Some(library) = app.state.notebook_library.clone() {
        let mut stop = stop_rx.clone();
        let control = app.state.reset.clone();
        tokio::spawn(async move {
            let mut reset = control.subscribe();
            let mut maintenance = control.subscribe_maintenance();
            loop {
                if control.paused() || control.maintaining() {
                    tokio::select! { _ = reset.changed() => {}, _ = maintenance.changed() => {}, _ = stop.changed() => break }
                    continue;
                }
                let guard = control.gate.read().await;
                if control.paused() || control.maintaining() {
                    drop(guard);
                    continue;
                }
                tokio::select! {
                    result = library.sync_all() => {
                        if let Err(e) = result { error!(error = %e.message, "notebook library sync failed"); }
                    }
                    _ = stop.changed() => break,
                    _ = reset.changed() => {},
                    _ = maintenance.changed() => {},
                }
                drop(guard);
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(sync_every.max(300))) => {}
                    _ = stop.changed() => break,
                    _ = reset.changed() => {},
                    _ = maintenance.changed() => {},
                }
            }
        });
    }

    if app.state.linkding_public.is_some() {
        let state = app.state.clone();
        let mut stop = stop_rx.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    result = state.reset.reconcile_pending(&state) => { if let Err(e) = result { error!(error=%e,"Linkding reconciliation failed"); } },
                    _ = stop.changed() => break,
                }
                tokio::select! { _ = tokio::time::sleep(Duration::from_secs(15)) => {}, _ = stop.changed() => break }
            }
        });
    }

    if let Some(pastes) = app.state.pastes.clone() {
        let state = app.state.clone();
        let mut stop = stop_rx.clone();
        tokio::spawn(async move {
            loop {
                if !state.reset.paused() && !state.reset.maintaining() {
                    if let Ok(true) = pastes.needs_sync(&state).await {
                        let guard = state.reset.gate.read().await;
                        if !state.reset.paused() && !state.reset.maintaining() {
                            if let Err(e) = state.sync_and_enqueue().await { error!(error=%e, "paste reconciliation failed"); }
                        }
                        drop(guard);
                    }
                }
                tokio::select! { _ = tokio::time::sleep(Duration::from_secs(15)) => {}, _ = stop.changed() => break }
            }
        });
    }

    let listener = tokio::net::TcpListener::bind(bind).await?;
    info!(%bind, "voxloom listening");
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            let _ = stop_tx.send(true);
        })
        .await?;
    let _ = worker.await;
    app.state.store.close().await;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { () = ctrl_c => {}, () = term => {} }
}

/// Load a config path from `--config`-style arguments or `VOXLOOM_CONFIG`.
pub fn config_path_from_env() -> Option<std::path::PathBuf> {
    std::env::var_os("VOXLOOM_CONFIG").map(Into::into)
}

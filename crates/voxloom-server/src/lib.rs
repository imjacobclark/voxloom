//! `voxloom-server`: HTTP API, background worker and composition root.

pub mod api;
pub mod composition;
pub mod config;
pub mod error;
pub mod metrics;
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
    let initial_library = app.state.notebook_library.clone();
    let mut worker_stop = stop_rx.clone();
    let worker = tokio::spawn(async move {
        if let Some(library) = initial_library {
            tokio::select! {
                result = library.sync_all() => {
                    if let Err(e) = result { error!(error = %e.message, "initial notebook library sync failed"); }
                }
                _ = worker_stop.changed() => return,
            }
        }
        app.worker.run(worker_stop).await;
    });

    let sync_every = app.config.worker.sync_interval_secs;
    if sync_every > 0 {
        let state = app.state.clone();
        let mut stop = stop_rx.clone();
        tokio::spawn(async move {
            loop {
                match state.sync_and_enqueue().await {
                    Ok((r, n)) if !r.new_books.is_empty() => info!(
                        new = r.new_books.len(),
                        jobs = n,
                        "library sync found new books"
                    ),
                    Ok(_) => {}
                    Err(e) => error!(error = %e, "library sync failed"),
                }
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(sync_every)) => {}
                    _ = stop.changed() => break,
                }
            }
        });
    }

    if let Some(library) = app.state.notebook_library.clone() {
        let mut stop = stop_rx.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(sync_every.max(300))) => {}
                    _ = stop.changed() => break,
                }
                tokio::select! {
                    result = library.sync_all() => {
                        if let Err(e) = result { error!(error = %e.message, "notebook library sync failed"); }
                    }
                    _ = stop.changed() => break,
                }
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

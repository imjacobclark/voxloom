//! Explicit, persistent library reset coordinated with the worker and synchronizers.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::sync::{watch, Mutex, RwLock};
use utoipa::ToSchema;

use crate::config::{Config, SourceConfig};
use crate::state::AppState;

#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct ResetStatus {
    pub enabled: bool,
    pub state: String,
    pub run_id: Option<String>,
    pub message: Option<String>,
}

pub struct ResetControl {
    pub gate: Arc<RwLock<()>>,
    pause: watch::Sender<bool>,
    status: Mutex<ResetStatus>,
    path: PathBuf,
    command: Option<PathBuf>,
    input: Option<Value>,
}

impl ResetControl {
    pub async fn new(config: &Config) -> Result<Arc<Self>, String> {
        let path = config.storage.data_dir.join("reset-status.json");
        let command = config.storage.reset_command.clone();
        let input = match (
            &command,
            &config.source,
            &config.audiobookshelf,
            &config.notebook_library,
        ) {
            (
                Some(_),
                SourceConfig::Bookorbit {
                    base_url, api_key, ..
                },
                Some(abs),
                Some(notebook),
            ) => {
                let provider = config
                    .providers
                    .get(&notebook.provider)
                    .ok_or("Reset requires the Notebook provider")?;
                let auth = config.storage.data_dir.join("reset-auth");
                tokio::fs::create_dir_all(&auth)
                    .await
                    .map_err(|e| e.to_string())?;
                let key = auth.join("key");
                if tokio::fs::read_to_string(&key)
                    .await
                    .map_or(true, |value| value.trim().len() < 64)
                {
                    let partial = auth.join("key.partial");
                    let mut options = tokio::fs::OpenOptions::new();
                    options.write(true).create(true).truncate(true);
                    #[cfg(unix)]
                    options.mode(0o600);
                    let mut file = options.open(&partial).await.map_err(|e| e.to_string())?;
                    file.write_all(
                        format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4()).as_bytes(),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    file.sync_all().await.map_err(|e| e.to_string())?;
                    tokio::fs::rename(partial, key)
                        .await
                        .map_err(|e| e.to_string())?;
                }
                Some(
                    json!({"state":config.storage.data_dir,"work":config.storage.work_dir(),"scratch":config.storage.reset_scratch_dir,"output_dirs":config.storage.reset_output_dirs,
                    "notebook_url":provider.base_url,"notebook_token":provider.api_key.as_ref().map(|k| k.resolve().map(|s| s.expose().to_owned())).transpose()?,
                    "bookorbit_url":base_url,"bookorbit_token":api_key.resolve()?.expose(),"abs_url":abs.base_url,"abs_token":abs.api_token.resolve()?.expose(),
                    "abs_libraries":[abs.audiobook_library_id,abs.podcast_library_id]}),
                )
            }
            _ => None,
        };
        let mut status = match tokio::fs::read(&path).await {
            Ok(raw) => serde_json::from_slice::<ResetStatus>(&raw).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ResetStatus {
                enabled: input.is_some(),
                state: "idle".into(),
                run_id: None,
                message: None,
            },
            Err(e) => return Err(e.to_string()),
        };
        status.enabled = input.is_some();
        let (pause, _) = watch::channel(matches!(status.state.as_str(), "running" | "failed"));
        Ok(Arc::new(Self {
            gate: Arc::new(RwLock::new(())),
            pause,
            status: Mutex::new(status),
            path,
            command,
            input,
        }))
    }

    pub fn paused(&self) -> bool {
        *self.pause.borrow()
    }
    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.pause.subscribe()
    }
    pub async fn status(&self) -> ResetStatus {
        let mut status = self.status.lock().await.clone();
        if status.state == "running" {
            if let (Some(run), Some(parent)) = (&status.run_id, self.path.parent()) {
                if let Ok(progress) =
                    tokio::fs::read_to_string(parent.join("resets").join(run).join("progress.txt"))
                        .await
                {
                    status.message = Some(progress);
                }
            }
        }
        status
    }

    async fn save(&self, status: &ResetStatus) -> Result<(), String> {
        let partial = self.path.with_extension("partial");
        tokio::fs::write(
            &partial,
            serde_json::to_vec(status).map_err(|e| e.to_string())?,
        )
        .await
        .map_err(|e| e.to_string())?;
        tokio::fs::rename(partial, &self.path)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn start(self: &Arc<Self>, app: AppState) -> Result<ResetStatus, String> {
        let mut status = self.status.lock().await;
        if !status.enabled {
            return Err("Library reset is not configured".into());
        }
        if status.state == "running" {
            return Err("A library reset is already running".into());
        }
        let run_id = if status.state == "failed" {
            status.run_id.clone().ok_or("Missing reset identifier")?
        } else {
            uuid::Uuid::new_v4().to_string()
        };
        let next = ResetStatus {
            enabled: true,
            state: "running".into(),
            run_id: Some(run_id),
            message: Some("Pausing generation and clearing generated content".into()),
        };
        self.save(&next).await?;
        *status = next.clone();
        self.pause.send_replace(true);
        drop(status);
        self.launch(app);
        Ok(next)
    }

    pub async fn resume(self: &Arc<Self>, app: AppState) {
        if self.status().await.state == "running" {
            self.launch(app);
        }
    }

    fn launch(self: &Arc<Self>, app: AppState) {
        let control = self.clone();
        tokio::spawn(async move {
            let _exclusive = control.gate.write().await;
            let mut status = control.status().await;
            let result = async {
                let mut input = control
                    .input
                    .clone()
                    .ok_or("Reset command is not configured")?;
                input["run_id"] = json!(status.run_id);
                let mut child = tokio::process::Command::new(
                    control.command.as_ref().ok_or("Reset command is missing")?,
                )
                .stdin(std::process::Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| e.to_string())?;
                let mut stdin = child.stdin.take().ok_or("Reset input unavailable")?;
                stdin
                    .write_all(&serde_json::to_vec(&input).map_err(|e| e.to_string())?)
                    .await
                    .map_err(|e| e.to_string())?;
                drop(stdin);
                if !child.wait().await.map_err(|e| e.to_string())?.success() {
                    let detail = control.path.parent().zip(status.run_id.as_ref()).map(|(parent, run)| parent.join("resets").join(run).join("progress.txt"));
                    let detail = match detail { Some(path) => tokio::fs::read_to_string(path).await.unwrap_or_default(), None => String::new() };
                    return Err(format!("Cleanup failed. {detail} Retry the reset to resume from its saved inventory."));
                }
                app.sync_and_enqueue().await.map_err(|e| e.to_string())?;
                Ok::<(), String>(())
            }
            .await;
            match result {
                Ok(()) => {
                    status.state = "completed".into();
                    status.message = Some("Generated content cleared; fresh jobs queued".into());
                }
                Err(error) => {
                    tracing::error!(%error,"library reset failed");
                    status.state = "failed".into();
                    status.message = Some(error);
                }
            }
            if let Err(error) = control.save(&status).await {
                tracing::error!(%error,"could not persist reset result");
                status.state = "failed".into();
                status.message = Some("Could not persist reset result; retry required".into());
            }
            *control.status.lock().await = status.clone();
            if status.state == "completed" {
                control.pause.send_replace(false);
                app.wake.notify_waiters();
            }
        });
    }
}

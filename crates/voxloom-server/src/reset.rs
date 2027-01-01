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

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ProductionPreferences {
    pub profile: Option<String>,
    pub length: Option<String>,
    pub audience: Option<String>,
    pub focus: Option<String>,
}

impl ProductionPreferences {
    pub fn validate(&self) -> Result<(), String> {
        if self.profile.as_deref().is_some_and(|p| !matches!(p, "auto" | "brief" | "deep_dive" | "technical" | "documentary" | "fiction" | "debate" | "critique" | "chapter_companion")) ||
            self.length.as_deref().is_some_and(|p| !matches!(p, "short" | "standard" | "long")) ||
            self.audience.as_ref().is_some_and(|p| p.chars().count() > 200) ||
            self.focus.as_ref().is_some_and(|p| p.chars().count() > 1000) {
            return Err("Invalid production profile, length, audience or focus".into());
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct ResetStatus {
    pub enabled: bool,
    pub state: String,
    pub run_id: Option<String>,
    pub message: Option<String>,
    #[serde(default)]
    pub turbo_enabled: bool,
    #[serde(default = "local_mode")]
    pub mode: String,
    #[serde(default)]
    pub turbo_model_id: Option<String>,
    #[serde(default = "default_turbo_model")]
    pub turbo_model_name: String,
    #[serde(default = "default_editorial_model")]
    pub editorial_model_name: String,
    #[serde(default)]
    pub editorial_model_id: Option<String>,
    #[serde(default)]
    pub production: ProductionPreferences,
    #[serde(default = "initial_turbo_epoch")]
    pub turbo_epoch: String,
}

fn local_mode() -> String {
    "local".into()
}
fn default_turbo_model() -> String { "minimax/minimax-m4".into() }
fn default_editorial_model() -> String { "qwen/qwen4-max".into() }
fn initial_turbo_epoch() -> String { "initial".into() }

pub fn validate_mode(mode: &str) -> Result<(), String> {
    match mode {
        "local" | "hybrid" | "turbo" => Ok(()),
        _ => Err("Choose local, hybrid or turbo generation".into()),
    }
}

pub struct ResetControl {
    pub gate: Arc<RwLock<()>>,
    pause: watch::Sender<bool>,
    maintenance: watch::Sender<bool>,
    status: Mutex<ResetStatus>,
    path: PathBuf,
    command: Option<PathBuf>,
    input: Option<Value>,
    turbo_key: Option<voxloom_adapters::secret::Secret>,
    estimate: Mutex<crate::turbo::Estimate>,
}

impl ResetControl {
    pub async fn new(config: &Config) -> Result<Arc<Self>, String> {
        let path = config.storage.data_dir.join("reset-status.json");
        let command = config.storage.reset_command.clone();
        let turbo_key = config
            .storage
            .turbo_api_key
            .as_ref()
            .map(|key| key.resolve())
            .transpose()?;
        let input = match (
            &command,
            &config.source,
            &config.audiobookshelf,
            &config.notebook_library,
        ) {
            (
                Some(_),
                SourceConfig::Bookorbit {
                    base_url,
                    api_key,
                    name,
                    ..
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
                    "bookorbit_url":base_url,"bookorbit_token":api_key.resolve()?.expose(),"source_name":name,"linkding_dir":config.linkding.as_ref().map(|linkding| &linkding.directory),"abs_url":abs.base_url,"abs_token":abs.api_token.resolve()?.expose(),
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
                turbo_enabled: false,
                mode: local_mode(),
                turbo_model_id: None,
                turbo_model_name: default_turbo_model(),
                editorial_model_name: default_editorial_model(),
                editorial_model_id: None,
                production: ProductionPreferences::default(),
                turbo_epoch: initial_turbo_epoch(),
            },
            Err(e) => return Err(e.to_string()),
        };
        status.enabled = input.is_some();
        status.turbo_enabled = status.enabled && turbo_key.is_some();
        let (pause, _) = watch::channel(matches!(status.state.as_str(), "running" | "failed"));
        let (maintenance, _) = watch::channel(false);
        let mut estimate: crate::turbo::Estimate = tokio::fs::read(path.with_file_name("turbo-estimate.json")).await.ok().and_then(|raw|serde_json::from_slice(&raw).ok()).unwrap_or_default();
        estimate.update_cost();
        Ok(Arc::new(Self {
            gate: Arc::new(RwLock::new(())),
            pause,
            maintenance,
            status: Mutex::new(status),
            path,
            command,
            input,
            turbo_key,
            estimate: Mutex::new(estimate),
        }))
    }

    pub fn paused(&self) -> bool {
        *self.pause.borrow()
    }
    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.pause.subscribe()
    }
    pub fn maintaining(&self) -> bool {
        *self.maintenance.borrow()
    }
    pub fn subscribe_maintenance(&self) -> watch::Receiver<bool> {
        self.maintenance.subscribe()
    }

    /// Reconcile a single staged import between generation jobs. The worker
    /// finishes unrelated active jobs before the exclusive maintenance gate.
    pub async fn reconcile_pending(&self, app: &AppState) -> Result<(), String> {
        if self.paused() || self.input.is_none() {
            return Ok(());
        }
        if app.linkding_public.is_none() {
            return Ok(());
        }
        let mut input = self.input.clone().ok_or("Reset command not configured")?;
        let Some(directory) = input
            .get("linkding_dir")
            .and_then(Value::as_str)
            .map(PathBuf::from)
        else {
            return Ok(());
        };
        let mut entries = match tokio::fs::read_dir(directory.join("replacements")).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        while let Some(entry) = entries.next_entry().await.map_err(|e| e.to_string())? {
            if entry.path().extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let request: Value = serde_json::from_slice(
                &tokio::fs::read(entry.path())
                    .await
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            if !matches!(
                request["state"].as_str(),
                Some("queued" | "running" | "published")
            ) {
                continue;
            }
            let id = request["id"]
                .as_u64()
                .ok_or("Invalid replacement bookmark ID")?;
            input["replacement_id"] = json!(id);
            self.maintenance.send_replace(true);
            let result = async {
                let _guard = self.gate.write().await;
                if self.paused() {
                    return Ok(());
                }
                let mut child = tokio::process::Command::new(
                    self.command.as_ref().ok_or("Reset command missing")?,
                )
                .stdin(std::process::Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| e.to_string())?;
                let mut stdin = child
                    .stdin
                    .take()
                    .ok_or("Reconciliation input unavailable")?;
                stdin
                    .write_all(&serde_json::to_vec(&input).map_err(|e| e.to_string())?)
                    .await
                    .map_err(|e| e.to_string())?;
                drop(stdin);
                if !child.wait().await.map_err(|e| e.to_string())?.success() {
                    return Err("Linkding replacement failed; see the import status".into());
                }
                app.sync_and_enqueue().await.map_err(|e| e.to_string())?;
                // A previous interrupted replacement may already have been
                // discovered, with its jobs held until ownership was verified.
                let mut result: Value = serde_json::from_slice(
                    &tokio::fs::read(entry.path())
                        .await
                        .map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
                if result["state"] == "published" {
                    if let (Some(library), Some(id)) = (
                        result["previous"]["library_id"].as_u64(),
                        result["new_book_id"].as_u64(),
                    ) {
                        let external = format!("{library}:{id}");
                        let mut found = false;
                        for offset in (0..).step_by(500) {
                            let page = app
                                .books
                                .list(500, offset)
                                .await
                                .map_err(|e| e.to_string())?;
                            if let Some(book) = page
                                .iter()
                                .find(|book| book.external_id.as_str() == external)
                            {
                                for kind in &app.auto_generate {
                                    app.submit(*kind, book.id, None, None)
                                        .await
                                        .map_err(|e| e.to_string())?;
                                }
                                found = true;
                                break;
                            }
                            if page.len() < 500 {
                                break;
                            }
                        }
                        if !found {
                            return Err(
                                "Replacement EPUB is not yet visible in the source catalogue"
                                    .into(),
                            );
                        }
                    }
                    result["state"] = json!("completed");
                    let partial = entry.path().with_extension("partial");
                    tokio::fs::write(
                        &partial,
                        serde_json::to_vec(&result).map_err(|e| e.to_string())?,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    tokio::fs::rename(partial, entry.path())
                        .await
                        .map_err(|e| e.to_string())?;
                }
                Ok::<(), String>(())
            }
            .await;
            self.maintenance.send_replace(false);
            app.wake.notify_waiters();
            return result;
        }
        Ok(())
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

    pub async fn configure_turbo(&self, app: &AppState, model: Option<String>, editorial: Option<String>, mode: Option<&str>, production: Option<ProductionPreferences>) -> Result<ResetStatus, String> {
        let mut status = self.status.lock().await;
        if (!status.turbo_enabled && (model.is_some() || editorial.is_some() || mode.is_some_and(|m| m != "local"))) || matches!(status.state.as_str(), "running" | "failed") { return Err("Turbo settings are unavailable during a reset".into()); }
        if let Some(mode) = mode { validate_mode(mode)?; }
        let mut next = status.clone();
        if let Some(production) = production { production.validate()?; next.production = production; }
        let model = model.or_else(|| (mode.is_some_and(|mode| mode != "local") && next.turbo_model_id.is_none()).then(|| next.turbo_model_name.clone()));
        if let Some(name) = model {
            let library = app.notebook_library.as_ref().ok_or("Notebook library is unavailable")?;
            let models = library.turbo_models().await.map_err(|e|e.message)?;
            if !models.iter().any(|candidate|candidate["id"]==name) { return Err("Select a text model from the OpenRouter catalogue".into()); }
            library.verify_turbo_key(self.turbo_key.as_ref().ok_or("Turbo key unavailable")?).await.map_err(|e|e.message)?;
            next.turbo_model_id = Some(library.ensure_turbo_model(&name).await.map_err(|e|e.message)?);
            next.turbo_model_name = name;
        }
        if editorial.is_some() || (mode.is_some_and(|mode| mode != "local") && next.editorial_model_id.is_none()) {
            let name = editorial.unwrap_or_else(|| next.editorial_model_name.clone());
            let library = app.notebook_library.as_ref().ok_or("Notebook library is unavailable")?;
            if !library.turbo_models().await.map_err(|e|e.message)?.iter().any(|candidate|candidate["id"]==name) { return Err("Select an editorial model from the OpenRouter catalogue".into()); }
            library.verify_turbo_key(self.turbo_key.as_ref().ok_or("Turbo key unavailable")?).await.map_err(|e|e.message)?;
            next.editorial_model_id = Some(library.ensure_turbo_model(&name).await.map_err(|e|e.message)?);
            next.editorial_model_name = name;
        }
        if let Some(mode) = mode {
            if next.mode != mode {
                next.mode = mode.into();
                next.turbo_epoch = uuid::Uuid::new_v4().to_string();
            }
        }
        self.save(&next).await?;
        *status = next.clone();
        Ok(next)
    }

    pub async fn ensure_intake_mode(&self, app: &AppState, mode: &str, model: Option<&str>, editorial: Option<&str>) -> Result<(String, Option<String>, Option<String>), String> {
        validate_mode(mode)?;
        let status = self.status().await;
        if mode == "local" { return Ok((status.turbo_epoch, None, None)); }
        if !status.turbo_enabled { return Err("Turbo Mode is unavailable".into()); }
        let library = app.notebook_library.as_ref().ok_or("Notebook library is unavailable")?;
        let models = library.turbo_models().await.map_err(|e| e.message)?;
        let research_name = model.unwrap_or(&status.turbo_model_name);
        let editorial_name = editorial.unwrap_or(&status.editorial_model_name);
        for name in [research_name, editorial_name] {
            if !models.iter().any(|candidate| candidate["id"] == name) {
                return Err("Select text models from the OpenRouter catalogue".into());
            }
        }
        library.verify_turbo_key(self.turbo_key.as_ref().ok_or("Turbo key unavailable")?).await.map_err(|e| e.message)?;
        let research_id = library.ensure_turbo_model(research_name).await.map_err(|e| e.message)?;
        let editorial_id = library.ensure_turbo_model(editorial_name).await.map_err(|e| e.message)?;
        Ok((status.turbo_epoch, Some(research_id), Some(editorial_id)))
    }

    pub async fn record_bookmark_mode(&self, bookmark: u64, epoch: &str, mode: &str, model_id: Option<String>, editorial_id: Option<String>, production: Option<ProductionPreferences>) -> Result<(), String> {
        let directory = self.path.with_file_name("turbo-intake");
        tokio::fs::create_dir_all(&directory).await.map_err(|e|e.to_string())?;
        let path = directory.join(format!("linkding-{bookmark}.json"));
        let partial = directory.join(format!("linkding-{bookmark}-{}.partial",uuid::Uuid::new_v4()));
        tokio::fs::write(&partial,serde_json::to_vec(&json!({"epoch":epoch,"mode":mode,"model_id":model_id,"editorial_model_id":editorial_id,"production":production})).map_err(|e|e.to_string())?).await.map_err(|e|e.to_string())?;
        tokio::fs::rename(partial,path).await.map_err(|e|e.to_string())
    }

    pub async fn estimate(
        self: &Arc<Self>,
        app: AppState,
        calculate: bool,
    ) -> crate::turbo::Estimate {
        let settings = self.status().await;
        let model = settings.turbo_model_name;
        let editorial = settings.editorial_model_name;
        let production = settings.production;
        let mut estimate = self.estimate.lock().await;
        if calculate && estimate.state != "running" && self.turbo_key.is_some() {
            *estimate = crate::turbo::Estimate {
                state: "running".into(),
                model: model.clone(),
                ..Default::default()
            };
            let control = self.clone();
            let scratch = self.path.with_file_name("turbo-estimate");
            tokio::spawn(async move {
                if let Err(error) = crate::turbo::calculate(&app, &scratch, &control.estimate, &model, &editorial, &production).await
                {
                    let mut estimate = control.estimate.lock().await;
                    estimate.state = "failed".into();
                    estimate.message = Some(error);
                } else {
                    let estimate = control.estimate.lock().await;
                    if let Ok(raw) = serde_json::to_vec(&*estimate) {
                        let path = control.path.with_file_name("turbo-estimate.json");
                        let partial = path.with_extension("partial");
                        if tokio::fs::write(&partial,raw).await.is_ok() { let _ = tokio::fs::rename(partial,path).await; }
                    }
                }
            });
        }
        estimate.clone()
    }

    pub async fn start(
        self: &Arc<Self>,
        app: AppState,
        mode: &str,
    ) -> Result<ResetStatus, String> {
        let mut status = self.status.lock().await;
        if !status.enabled {
            return Err("Library reset is not configured".into());
        }
        if status.state == "running" {
            return Err("A library reset is already running".into());
        }
        validate_mode(mode)?;
        if status.state == "failed" && status.mode != mode {
            return Err("Retry the interrupted reset in its original mode".into());
        }
        let turbo_model_id = if mode != "local" {
            let key = self
                .turbo_key
                .as_ref()
                .ok_or("Turbo Mode is not configured")?;
            let library = app
                .notebook_library
                .as_ref()
                .ok_or("Notebook library is unavailable")?;
            let estimate = self.estimate.lock().await;
            if status.state != "failed" && (estimate.state != "completed" || estimate.model != status.turbo_model_name || estimate.budget_version < 2 || estimate.editorial_model != status.editorial_model_name || estimate.profile != status.production.profile || estimate.length != status.production.length) {
                return Err("Calculate the library estimate before starting Turbo Mode".into());
            }
            drop(estimate);
            library.verify_turbo_key(key).await.map_err(|e| e.message)?;
            Some(library.ensure_turbo_model(&status.turbo_model_name).await.map_err(|e| e.message)?)
        } else {
            status.turbo_model_id.clone()
        };
        let editorial_model_id = if mode != "local" {
            Some(app.notebook_library.as_ref().ok_or("Notebook library is unavailable")?.ensure_turbo_model(&status.editorial_model_name).await.map_err(|e| e.message)?)
        } else { status.editorial_model_id.clone() };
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
            turbo_enabled: status.turbo_enabled,
            mode: mode.into(),
            turbo_model_id,
            turbo_model_name: status.turbo_model_name.clone(),
            editorial_model_id,
            editorial_model_name: status.editorial_model_name.clone(),
            production: status.production.clone(),
            turbo_epoch: uuid::Uuid::new_v4().to_string(),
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
                let progress = control.path.parent().zip(status.run_id.as_ref()).map(|(parent, run)| parent.join("resets").join(run).join("progress.txt"));
                crate::turbo::measure_queue(&app, progress.as_deref()).await?;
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

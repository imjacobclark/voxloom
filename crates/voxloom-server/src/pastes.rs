//! Durable, content-addressed text intake through BookOrbit.
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::{io::AsyncWriteExt, sync::Mutex};
use voxloom_adapters::bookorbit::BookOrbitSource;
use voxloom_core::domain::{
    catalogue::BookId,
    workflow::{JobKind, JobState},
};
use voxloom_core::ports::{JobFilter, JobRepository};
use voxloom_core::{CoreError, RepoError};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outputs {
    #[default]
    Both,
    Podcast,
    Audiobook,
    Research,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Paste {
    pub id: String,
    pub title: String,
    pub author: Option<String>,
    pub text: String,
    pub outputs: Outputs,
    #[serde(default)]
    pub turbo: bool,
    #[serde(default)]
    pub turbo_epoch: Option<String>,
    #[serde(default)]
    pub generation_mode: Option<String>,
    #[serde(default)]
    pub generation_model_id: Option<String>,
    #[serde(default)]
    pub editorial_model_id: Option<String>,
    #[serde(default)]
    pub production: Option<crate::reset::ProductionPreferences>,
    pub state: String,
    pub bookorbit_id: Option<u64>,
    pub book_id: Option<BookId>,
    pub error: Option<String>,
    #[serde(default)]
    pub upload_started_at: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

impl Paste {
    pub fn view(&self) -> serde_json::Value {
        serde_json::json!({"id":self.id,"title":self.title,"author":self.author,"outputs":self.outputs,"turbo":self.turbo,"generation_mode":self.generation_mode,"state":self.state,"bookorbit_id":self.bookorbit_id,"book_id":self.book_id,"error":self.error,"created_at":self.created_at})
    }
}

pub struct Pastes {
    pub gate: Mutex<()>,
    root: PathBuf,
    command: PathBuf,
    orbit: BookOrbitSource,
    work: PathBuf,
}

fn storage(e: impl std::fmt::Display) -> CoreError {
    RepoError::Backend(e.to_string()).into()
}

impl Pastes {
    pub fn new(root: PathBuf, command: PathBuf, orbit: BookOrbitSource, work: PathBuf) -> Self {
        Self {
            gate: Mutex::new(()),
            root,
            command,
            orbit,
            work,
        }
    }
    pub fn external_id(&self, p: &Paste) -> Option<String> {
        p.bookorbit_id
            .map(|id| format!("{}:{id}", self.orbit.paste_library()))
    }
    fn path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.json"))
    }
    async fn save(&self, p: &Paste) -> Result<(), CoreError> {
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(storage)?;
        let path = self.path(&p.id);
        let partial = path.with_extension("partial");
        tokio::fs::write(&partial, serde_json::to_vec(p).map_err(storage)?)
            .await
            .map_err(storage)?;
        tokio::fs::rename(partial, path).await.map_err(storage)
    }
    pub async fn list(&self) -> Result<Vec<Paste>, CoreError> {
        let mut entries = match tokio::fs::read_dir(&self.root).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(storage(e)),
        };
        let mut out = Vec::new();
        while let Some(entry) = entries.next_entry().await.map_err(storage)? {
            if entry.path().extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            out.push(
                serde_json::from_slice(&tokio::fs::read(entry.path()).await.map_err(storage)?)
                    .map_err(storage)?,
            );
        }
        Ok(out)
    }
    /// Hold newly discovered items until an uncertain upload has been recovered.
    /// An existing queue keeps processing while BookOrbit indexes the new EPUB.
    pub async fn deferred_jobs(&self) -> Result<Vec<(BookId, bool)>, CoreError> {
        match tokio::fs::read(self.root.join("deferred-jobs.state")).await {
            Ok(raw) => serde_json::from_slice(&raw).map_err(storage),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(e) => Err(storage(e)),
        }
    }
    pub async fn save_deferred_jobs(&self, jobs: &[(BookId, bool)]) -> Result<(), CoreError> {
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(storage)?;
        let partial = self.root.join("deferred-jobs.partial");
        tokio::fs::write(&partial, serde_json::to_vec(jobs).map_err(storage)?)
            .await
            .map_err(storage)?;
        tokio::fs::rename(partial, self.root.join("deferred-jobs.state"))
            .await
            .map_err(storage)
    }
    pub async fn submit(
        &self,
        text: String,
        title: String,
        author: Option<String>,
        outputs: Outputs,
        turbo_epoch: Option<String>,
        generation_mode: Option<String>,
        generation_model_id: Option<String>,
        editorial_model_id: Option<String>,
        production: Option<crate::reset::ProductionPreferences>,
    ) -> Result<Paste, CoreError> {
        let _guard = self.gate.lock().await;
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let id = format!("{:x}", Sha256::digest(text.as_bytes()));
        if let Some(existing) = self.list().await?.into_iter().find(|p| p.id == id) {
            return Ok(existing);
        }
        let p = Paste {
            id,
            text,
            title,
            author,
            outputs,
            turbo: generation_mode.as_deref() == Some("turbo"),
            turbo_epoch,
            generation_mode,
            generation_model_id,
            editorial_model_id,
            production,
            state: "queued".into(),
            bookorbit_id: None,
            book_id: None,
            error: None,
            upload_started_at: None,
            created_at: chrono::Utc::now(),
        };
        self.save(&p).await?;
        voxloom_adapters::pipeline::Step::start(&self.work, &p.id, "Text submitted", None, serde_json::json!({"title":p.title,"author":p.author,"outputs":p.outputs,"text":p.text})).finish(serde_json::json!({"content_hash":p.id}));
        Ok(p)
    }
    pub async fn retry(&self, id: &str) -> Result<Paste, CoreError> {
        let _guard = self.gate.lock().await;
        let mut p = self
            .list()
            .await?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| CoreError::NotFound("paste".into()))?;
        if p.state == "failed" || p.state == "verifying" || p.state == "uploading" {
            // Never start a second upload while the first one's outcome is uncertain.
            if p.state != "uploading" {
                p.state = if p.bookorbit_id.is_some() {
                    "verifying"
                } else {
                    "queued"
                }
                .into();
            }
            p.error = None;
            self.save(&p).await?;
        }
        Ok(p)
    }
    async fn package(&self, p: &Paste, path: &Path) -> Result<(), CoreError> {
        let mut child = tokio::process::Command::new(&self.command)
            .arg(path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(storage)?;
        child
            .stdin
            .take()
            .ok_or_else(|| storage("EPUB input unavailable"))?
            .write_all(&serde_json::to_vec(p).map_err(storage)?)
            .await
            .map_err(storage)?;
        if !child.wait().await.map_err(storage)?.success() {
            return Err(CoreError::Source(
                "Pasted text EPUB packaging failed".into(),
            ));
        }
        Ok(())
    }
    /// Called under the same gate as catalogue discovery, so a newly uploaded
    /// EPUB cannot be auto-queued with the global default output selection.
    pub async fn reconcile(&self) -> Result<Vec<Paste>, CoreError> {
        let mut records = self.list().await?;
        for p in &mut records {
            if p.state == "imported" || p.state == "failed" {
                continue;
            }
            let marker = format!("Voxloom pasted text {}.", p.id);
            let result: Result<(), CoreError> = async {
                if p.bookorbit_id.is_none() {
                    let filename = format!("Voxloom-paste-{}.epub", p.id);
                    let recovered = self.orbit.recover_paste(&marker, &filename).await.map_err(|e| CoreError::Source(e.message))?;
                    if recovered.is_some() { p.bookorbit_id = recovered; }
                    else if p.state == "uploading" {
                        if p.upload_started_at.is_some_and(|started| chrono::Utc::now()-started > chrono::Duration::minutes(15)) {
                            p.state = "failed".into();
                            return Err(CoreError::Source("BookOrbit has no matching upload after reconciliation; retry to submit again".into()));
                        }
                        return Err(CoreError::Source("Waiting to reconcile an interrupted BookOrbit upload".into()));
                    } else {
                        let path = self.root.join(filename);
                        let trace = voxloom_adapters::pipeline::Step::start(&self.work, &p.id, "Package EPUB", None, serde_json::json!({"title":p.title,"content_hash":p.id}));
                        if let Err(e) = self.package(p, &path).await { trace.fail(&e.to_string()); return Err(e); }
                        trace.finish(serde_json::json!({"filename":path.file_name()}));
                        p.state = "uploading".into();
                        p.upload_started_at = Some(chrono::Utc::now());
                        self.save(p).await?;
                        let trace = voxloom_adapters::pipeline::Step::start(&self.work, &p.id, "BookOrbit upload", Some("BookOrbit"), serde_json::json!({"library_id":self.orbit.paste_library()}));
                        match self.orbit.upload_paste(&path).await {
                            Ok(id) => { p.bookorbit_id=Some(id); trace.finish(serde_json::json!({"bookorbit_id":id})); }
                            Err(e) => { trace.fail(&e.message); if !e.retryable {p.state="failed".into();} return Err(CoreError::Source(e.message)); }
                        }
                    }
                    p.state = "verifying".into();
                    self.save(p).await?;
                }
                if let Some(id) = p.bookorbit_id {
                    if self.orbit.paste_verified(id, &marker).await.map_err(|e| CoreError::Source(e.message))? {
                        p.state = "imported".into(); p.error = None;
                        voxloom_adapters::pipeline::Step::start(&self.work, &p.id, "Verify BookOrbit provenance", Some("BookOrbit"), serde_json::json!({"bookorbit_id":id})).finish(serde_json::json!({"verified":true}));
                    }
                }
                Ok(())
            }.await;
            if let Err(e) = result {
                p.error = Some(e.to_string());
                if p.state == "queued" {
                    p.state = "failed".into();
                }
                self.save(p).await?;
            } else {
                self.save(p).await?;
            }
        }
        Ok(records)
    }
    pub async fn schedule(&self, state: &AppState, records: &[Paste]) -> Result<usize, CoreError> {
        let mut count = 0;
        for p in records.iter().filter(|p| p.state == "imported") {
            let Some(external) = self.external_id(p) else {
                continue;
            };
            let mut offset = 0;
            let book = loop {
                let books = state.books.list(500, offset).await?;
                if let Some(book) = books.iter().find(|b| {
                    b.external_id.as_str() == external
                        && b.source.as_str() == state.sync.source.name()
                }) {
                    break Some(book.clone());
                }
                if books.len() < 500 {
                    break None;
                }
                offset += 500;
            };
            let Some(book) = book else {
                continue;
            };
            if p.book_id != Some(book.id) {
                let mut updated = p.clone();
                updated.book_id = Some(book.id);
                self.save(&updated).await?;
            }
            let (research, created) = state.submit(JobKind::Research, book.id, None, None).await?;
            count += usize::from(created);
            if research.state == JobState::Completed {
                for kind in match p.outputs {
                    Outputs::Both => vec![JobKind::Podcast, JobKind::Audiobook],
                    Outputs::Podcast => vec![JobKind::Podcast],
                    Outputs::Audiobook => vec![JobKind::Audiobook],
                    Outputs::Research => vec![],
                } {
                    count += usize::from(state.submit(kind, book.id, None, None).await?.1);
                }
            }
        }
        Ok(count)
    }
    pub async fn needs_sync(&self, state: &AppState) -> Result<bool, CoreError> {
        for p in self.list().await? {
            if matches!(p.state.as_str(), "queued" | "uploading" | "verifying") {
                return Ok(true);
            }
            if p.state != "imported" {
                continue;
            }
            let Some(id) = p.book_id else {
                return Ok(true);
            };
            if state.books.get(&id).await?.is_none() {
                return Ok(true);
            }
            let jobs = JobRepository::list(
                &state.store,
                &JobFilter {
                    book_id: Some(id),
                    ..Default::default()
                },
            )
            .await?;
            if !jobs.iter().any(|j| j.kind == JobKind::Research) {
                return Ok(true);
            }
            if jobs
                .iter()
                .any(|j| j.kind == JobKind::Research && j.state == JobState::Completed)
            {
                if matches!(p.outputs, Outputs::Both | Outputs::Podcast)
                    && !jobs.iter().any(|j| j.kind == JobKind::Podcast)
                {
                    return Ok(true);
                }
                if matches!(p.outputs, Outputs::Both | Outputs::Audiobook)
                    && !jobs.iter().any(|j| j.kind == JobKind::Audiobook)
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

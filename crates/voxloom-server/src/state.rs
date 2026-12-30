use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tokio::sync::Notify;
use voxloom_adapters::persistence::SqliteStore;
use voxloom_adapters::secret::Secret;
use voxloom_core::application::{JobService, SyncService};
use voxloom_core::domain::catalogue::BookId;
use voxloom_core::domain::configuration::ProfileId;
use voxloom_core::domain::workflow::{IdempotencyKey, JobKind};
use voxloom_core::errors::CoreError;
use voxloom_core::ports::{BookRepository, MediaRepository, ProfileRepository, ProviderProbe};

use crate::metrics::Metrics;

pub const DEFAULT_AUDIOBOOK_PROFILE: &str = "default-audiobook";
pub const DEFAULT_PODCAST_PROFILE: &str = "default-podcast";
pub const DEFAULT_SERIES_PROFILE: &str = "default-podcast-series";
pub const DEFAULT_RESEARCH_PROFILE: &str = "default-research";

pub fn default_profile_for(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Audiobook => DEFAULT_AUDIOBOOK_PROFILE,
        JobKind::Podcast => DEFAULT_PODCAST_PROFILE,
        JobKind::PodcastSeries => DEFAULT_SERIES_PROFILE,
        JobKind::Research => DEFAULT_RESEARCH_PROFILE,
    }
}

/// Non-secret description of a configured integration.
#[derive(Debug, Clone, Serialize)]
pub struct ProviderInfo {
    pub name: String,
    pub kind: String,
    pub endpoint: String,
}

#[derive(Clone)]
pub struct AppState {
    pub reset: Arc<crate::reset::ResetControl>,
    pub linkding_bookmarks: Option<Arc<voxloom_adapters::linkding::BookmarkClient>>,
    pub linkding_public: Option<(PathBuf, url::Url)>,
    pub bookorbit_public: Option<(String, url::Url)>,
    pub notebook_library: Option<Arc<voxloom_adapters::open_notebook::NotebookLibrary>>,
    pub pastes: Option<Arc<crate::pastes::Pastes>>,
    pub jobs: JobService,
    pub sync: SyncService,
    pub books: Arc<dyn BookRepository>,
    pub profiles: Arc<dyn ProfileRepository>,
    pub media: Arc<dyn MediaRepository>,
    pub store: SqliteStore,
    pub metrics: Arc<Metrics>,
    pub probes: Arc<Vec<Box<dyn ProviderProbe>>>,
    pub provider_info: Arc<Vec<ProviderInfo>>,
    pub auth_token: Option<Secret>,
    pub wake: Arc<Notify>,
    pub work_dir: PathBuf,
    pub gpu_metrics: Option<PathBuf>,
    pub auto_generate: Vec<JobKind>,
}

impl AppState {
    pub fn provider_names(&self) -> Vec<&str> {
        self.provider_info.iter().map(|p| p.name.as_str()).collect()
    }

    /// Submit a job with the default profile for its kind unless one is given.
    pub async fn submit(
        &self,
        kind: JobKind,
        book: BookId,
        profile: Option<&str>,
        key: Option<IdempotencyKey>,
    ) -> Result<(voxloom_core::domain::workflow::Job, bool), CoreError> {
        let profile_id = ProfileId::new(profile.unwrap_or_else(|| default_profile_for(kind)))?;
        let out = self
            .jobs
            .submit(voxloom_core::application::SubmitRequest {
                kind,
                book_id: book,
                profile_id,
                idempotency_key: key,
            })
            .await?;
        self.wake.notify_one();
        Ok(out)
    }

    /// Poll the book source and enqueue configured automatic work for new books.
    pub async fn sync_and_enqueue(
        &self,
    ) -> Result<(voxloom_core::application::SyncReport, usize), CoreError> {
        let _paste_guard = match &self.pastes { Some(pastes) => Some(pastes.gate.lock().await), None => None };
        let pasted = match &self.pastes { Some(pastes) => pastes.reconcile().await?, None => Vec::new() };
        let report = if self.notebook_library.is_some() {
            self.sync.sync_with_notebook_sources().await?
        } else {
            self.sync.sync().await?
        };
        let mut staged = std::collections::HashSet::new();
        if let Some(pastes) = &self.pastes {
            staged.extend(pasted.iter().filter_map(|p| pastes.external_id(p)));
        }
        if let Some((mapping, _)) = &self.linkding_public {
            if let Some(directory) = mapping.parent() {
                if let Ok(mut entries) = tokio::fs::read_dir(directory.join("replacements")).await {
                    while let Ok(Some(entry)) = entries.next_entry().await {
                        if entry.path().extension().and_then(|s| s.to_str()) != Some("json") {
                            continue;
                        }
                        if let Ok(raw) = tokio::fs::read(entry.path()).await {
                            if let Ok(replacement) =
                                serde_json::from_slice::<serde_json::Value>(&raw)
                            {
                                if matches!(
                                    replacement["state"].as_str(),
                                    Some("queued" | "running" | "failed")
                                ) {
                                    if let (Some(library), Some(id)) = (
                                        replacement["previous"]["library_id"].as_u64(),
                                        replacement["new_book_id"].as_u64(),
                                    ) {
                                        staged.insert(format!("{library}:{id}"));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut submitted = 0;
        let mut eligible = report.new_books.iter().map(|book| (*book, report.new_audiobook_books.contains(book))).collect::<Vec<_>>();
        if let Some(pastes) = &self.pastes {
            eligible.extend(pastes.deferred_jobs().await?);
            if pasted.iter().any(|p| p.state=="uploading" && p.bookorbit_id.is_none()) {
                pastes.save_deferred_jobs(&eligible).await?;
                eligible.clear();
            }
        }
        for (book, audiobook_eligible) in &eligible {
            if self.books.get(book).await?.is_none() { continue; }
            if !staged.is_empty()
                && self
                    .books
                    .get(book)
                    .await?
                    .is_some_and(|book| staged.contains(book.external_id.as_str()))
            {
                continue;
            }
            for kind in &self.auto_generate {
                if *kind == JobKind::Audiobook && !audiobook_eligible {
                    continue;
                }
                if self.submit(*kind, *book, None, None).await?.1 {
                    submitted += 1;
                }
            }
        }
        if let Some(pastes) = &self.pastes {
            if !pasted.iter().any(|p| p.state=="uploading" && p.bookorbit_id.is_none()) && !pastes.deferred_jobs().await?.is_empty() { pastes.save_deferred_jobs(&[]).await?; }
            submitted += pastes.schedule(self, &pasted).await?;
        }
        Ok((report, submitted))
    }
}

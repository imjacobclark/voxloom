//! Ports: everything the core needs from the outside world.
//!
//! Adapters implement these traits. The core never names a concrete
//! integration (BookOrbit, ebook2audiobook, Audiobookshelf, SQLite, ...).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::domain::{
    catalogue::{Book, BookId, DiscoveredBook, SourceName},
    configuration::{Profile, ProfileId},
    media::{MediaItem, PublishedMedia},
    workflow::{Checkpoint, Job, JobId, JobKind, JobState},
};
use crate::errors::{RepoError, StageError};

/// Filter for listing jobs.
#[derive(Debug, Clone, Default)]
pub struct JobFilter {
    pub states: Vec<JobState>,
    pub book_id: Option<BookId>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

/// Durable workflow state.
#[async_trait]
pub trait JobRepository: Send + Sync {
    /// Insert unless a job with the same idempotency key exists. Returns the stored job and
    /// whether it was newly created.
    async fn insert_if_absent(&self, job: &Job) -> Result<(Job, bool), RepoError>;
    async fn get(&self, id: &JobId) -> Result<Option<Job>, RepoError>;
    async fn list(&self, filter: &JobFilter) -> Result<Vec<Job>, RepoError>;
    /// Compare-and-swap on `job.version`. Does **not** write `cancel_requested`.
    /// On success returns the job with its new version.
    async fn save(&self, job: &Job) -> Result<Job, RepoError>;
    /// Atomically claim the oldest due queued job, moving it to `Extracting`.
    async fn claim_next(&self, now: DateTime<Utc>) -> Result<Option<Job>, RepoError>;
    async fn set_cancel_requested(&self, id: &JobId) -> Result<(), RepoError>;
    async fn is_cancel_requested(&self, id: &JobId) -> Result<bool, RepoError>;
    async fn count_by_state(&self) -> Result<Vec<(JobState, u64)>, RepoError>;
}

#[async_trait]
pub trait BookRepository: Send + Sync {
    /// Insert or update by `(source, external_id)`. Returns the stored book and whether it is new.
    async fn upsert(&self, book: &Book) -> Result<(Book, bool), RepoError>;
    async fn get(&self, id: &BookId) -> Result<Option<Book>, RepoError>;
    async fn list(&self, limit: u32, offset: u32) -> Result<Vec<Book>, RepoError>;
}

#[async_trait]
pub trait ProfileRepository: Send + Sync {
    async fn put(&self, profile: &Profile) -> Result<(), RepoError>;
    async fn get(&self, id: &ProfileId) -> Result<Option<Profile>, RepoError>;
    async fn list(&self) -> Result<Vec<Profile>, RepoError>;
}

#[async_trait]
pub trait MediaRepository: Send + Sync {
    async fn record(&self, item: &MediaItem) -> Result<(), RepoError>;
    async fn list(&self, book: Option<&BookId>) -> Result<Vec<MediaItem>, RepoError>;
}

/// Where ebooks come from (a library application, a watched folder, ...).
#[async_trait]
pub trait BookSource: Send + Sync {
    /// Stable name used as `Book::source`.
    fn name(&self) -> &str;
    /// Books currently visible in the source. The core deduplicates.
    async fn discover(&self) -> Result<Vec<DiscoveredBook>, StageError>;
    /// Books available for research, including titles whose audio generation is skipped.
    async fn discover_for_notebooks(&self) -> Result<Vec<DiscoveredBook>, StageError> {
        self.discover().await
    }
    /// Discover content with its real source identity, including when several sources are configured.
    async fn discover_sources(
        &self,
        include_existing_audio: bool,
    ) -> Result<Vec<(SourceName, DiscoveredBook)>, StageError> {
        let name =
            SourceName::new(self.name()).map_err(|e| StageError::permanent(e.to_string()))?;
        let items = if include_existing_audio {
            self.discover_for_notebooks().await?
        } else {
            self.discover().await?
        };
        Ok(items.into_iter().map(|item| (name.clone(), item)).collect())
    }
    /// Copy the content into `dest_dir` and return the file name created inside it.
    async fn fetch(&self, book: &Book, dest_dir: &Path) -> Result<String, StageError>;
}

/// Mutable view handed to generators for one stage.
pub struct StageContext<'a> {
    pub job: &'a Job,
    pub book: &'a Book,
    pub profile: &'a Profile,
    pub checkpoint: &'a mut Checkpoint,
}

/// Produces media for one [`JobKind`]. Each method is one workflow stage and must be
/// safe to re-run after a crash: it may find partial output from a previous attempt.
#[async_trait]
pub trait MediaGenerator: Send + Sync {
    /// Obtain and sanity-check the source text/ebook.
    async fn extract(&self, ctx: StageContext<'_>) -> Result<(), StageError>;
    /// Run the (long) synthesis.
    async fn generate(&self, ctx: StageContext<'_>) -> Result<(), StageError>;
    /// Verify the output is complete and playable.
    async fn validate(&self, ctx: StageContext<'_>) -> Result<(), StageError>;
}

/// Publishes validated output to a media server.
#[async_trait]
pub trait MediaPublisher: Send + Sync {
    fn name(&self) -> &str;
    /// Must be idempotent: publishing twice must not create duplicates.
    async fn publish(&self, ctx: StageContext<'_>) -> Result<PublishedMedia, StageError>;
}

/// Result of probing an external dependency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthReport {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub latency_ms: u64,
}

/// Health probe for an external dependency.
#[async_trait]
pub trait ProviderProbe: Send + Sync {
    fn name(&self) -> &str;
    async fn check(&self) -> HealthReport;
}

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// Maps job kinds to generators.
#[derive(Clone, Default)]
pub struct GeneratorRegistry(HashMap<JobKind, Arc<dyn MediaGenerator>>);

impl GeneratorRegistry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with(mut self, kind: JobKind, generator: Arc<dyn MediaGenerator>) -> Self {
        self.0.insert(kind, generator);
        self
    }
    pub fn get(&self, kind: JobKind) -> Option<&Arc<dyn MediaGenerator>> {
        self.0.get(&kind)
    }
}

//! Media Publishing context.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    catalogue::BookId,
    workflow::{JobId, JobKind},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MediaId(pub Uuid);

impl MediaId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}
impl Default for MediaId {
    fn default() -> Self {
        Self::new()
    }
}
impl std::fmt::Display for MediaId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Result of publishing generated media to a library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishedMedia {
    /// Name of the publisher that produced this (for example `audiobookshelf`).
    pub target: String,
    /// Identifier of the item inside the target, when the target reports one.
    pub target_item_id: Option<String>,
    /// Human-facing URL of the item, when known.
    pub url: Option<String>,
}

/// Listening metadata retained from a generated podcast's outline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodcastEpisodeMetadata {
    pub filename: String,
    pub title: String,
    pub topics: Vec<String>,
}

/// Media item Voxloom has published, linked back to its book and job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: MediaId,
    pub job_id: JobId,
    pub book_id: BookId,
    pub kind: JobKind,
    pub published: PublishedMedia,
    pub duration_secs: Option<f64>,
    pub created_at: DateTime<Utc>,
}

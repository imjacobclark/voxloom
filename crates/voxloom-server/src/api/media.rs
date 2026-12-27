use axum::extract::{Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use voxloom_core::domain::media::MediaItem;

use crate::error::ApiError;
use crate::state::AppState;

#[derive(Serialize, ToSchema)]
pub struct MediaDto {
    pub id: String,
    pub job_id: String,
    pub book_id: String,
    pub kind: String,
    /// Publishing target, for example `audiobookshelf`.
    pub target: String,
    pub target_item_id: Option<String>,
    /// Link to the published item; use it to associate the media with the source book.
    pub url: Option<String>,
    pub duration_secs: Option<f64>,
    pub created_at: DateTime<Utc>,
}

impl From<MediaItem> for MediaDto {
    fn from(m: MediaItem) -> Self {
        Self {
            id: m.id.to_string(),
            job_id: m.job_id.to_string(),
            book_id: m.book_id.to_string(),
            kind: m.kind.as_str().into(),
            target: m.published.target,
            target_item_id: m.published.target_item_id,
            url: m.published.url,
            duration_secs: m.duration_secs,
            created_at: m.created_at,
        }
    }
}

#[derive(Deserialize, IntoParams)]
pub struct MediaQuery {
    pub book_id: Option<String>,
}

/// Published media, optionally for one book.
#[utoipa::path(get, path = "/api/v1/media", params(MediaQuery), security(("bearer" = [])), responses((status = 200, body = Vec<MediaDto>)))]
pub async fn list_media(
    State(s): State<AppState>,
    Query(q): Query<MediaQuery>,
) -> Result<Json<Vec<MediaDto>>, ApiError> {
    let book = q.book_id.as_deref().map(str::parse).transpose()?;
    Ok(Json(
        s.media
            .list(book.as_ref())
            .await?
            .into_iter()
            .map(Into::into)
            .collect(),
    ))
}

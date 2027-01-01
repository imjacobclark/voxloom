use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use voxloom_core::domain::workflow::{Job, JobId, JobState};
use voxloom_core::ports::JobFilter;

use crate::error::ApiError;
use crate::state::AppState;

#[derive(Serialize, ToSchema)]
pub struct FailureDto {
    pub stage: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct SpeechProgress {
    pub completed: u64,
    pub total: u64,
    pub percent: f64,
    pub phase: String,
    pub episode: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct JobDto {
    pub id: String,
    /// `audiobook`, `podcast` or `podcast_series`.
    pub kind: String,
    pub book_id: String,
    pub profile_id: String,
    /// `discovered`, `queued`, `extracting`, `generating`, `validating`, `publishing`, `completed`, `failed`, `cancelled`.
    pub state: String,
    pub attempt: u32,
    pub max_attempts: u32,
    pub not_before: Option<DateTime<Utc>>,
    pub completed_stages: Vec<String>,
    pub generation_progress: Option<String>,
    pub generation_device: Option<String>,
    pub generation_mode: Option<String>,
    pub speech_progress: Option<SpeechProgress>,
    pub notebook_url: Option<String>,
    pub notebook_podcast_urls: Vec<String>,
    pub failure: Option<FailureDto>,
    pub cancel_requested: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<Job> for JobDto {
    fn from(j: Job) -> Self {
        Self {
            id: j.id.to_string(),
            kind: j.kind.as_str().into(),
            book_id: j.book_id.to_string(),
            profile_id: j.profile_id.to_string(),
            state: j.state.to_string(),
            attempt: j.attempt,
            max_attempts: j.max_attempts,
            not_before: j.not_before,
            completed_stages: j
                .checkpoint
                .completed
                .iter()
                .map(ToString::to_string)
                .collect(),
            generation_progress: None,
            generation_device: None,
            generation_mode: j.checkpoint.get("generation_mode").map(str::to_owned),
            speech_progress: None,
            notebook_url: j.checkpoint.get("notebook_url").map(str::to_owned),
            notebook_podcast_urls: j
                .checkpoint
                .get("notebook_url")
                .and_then(|raw| url::Url::parse(raw).ok())
                .map(|base| {
                    j.checkpoint
                        .get("notebook_episode_ids")
                        .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|id| {
                            let mut link = base.clone();
                            link.path_segments_mut()
                                .ok()?
                                .clear()
                                .extend(["api", "podcasts", "episodes", &id, "audio"]);
                            Some(link.to_string())
                        })
                        .collect()
                })
                .unwrap_or_default(),
            failure: j.failure.map(|f| FailureDto {
                stage: f.stage.to_string(),
                message: f.message,
                retryable: f.retryable,
            }),
            cancel_requested: j.cancel_requested,
            created_at: j.created_at,
            updated_at: j.updated_at,
        }
    }
}

pub(crate) async fn with_generation_status(s: &AppState, job: Job) -> JobDto {
    let book_id = job.book_id;
    let mut dto: JobDto = job.into();
    if let Ok(raw) = tokio::fs::read(voxloom_adapters::pipeline::root(&s.work_dir).join(&dto.id).join("speech-progress")).await {
        dto.speech_progress = serde_json::from_slice::<SpeechProgress>(&raw).ok().filter(|progress| progress.total > 0 && progress.completed <= progress.total && progress.percent.is_finite() && (0.0..=100.0).contains(&progress.percent));
    }
    if dto.notebook_url.is_none() {
        if let Some(library) = &s.notebook_library {
            if let Ok(Some(book)) = s.books.get(&book_id).await {
                dto.notebook_url = library
                    .cached_link(&book)
                    .await
                    .map(|link| link.notebook_url);
            }
        }
    }
    if matches!(dto.state.as_str(), "extracting" | "generating") {
        let dir = s.work_dir.join(&dto.id);
        if dto.generation_mode.is_none() {
            if let Ok(raw) = tokio::fs::read(dir.join("generation-mode.json")).await {
                if let Ok(mode) = serde_json::from_slice::<serde_json::Value>(&raw) {
                    dto.generation_mode = mode["mode"].as_str().map(str::to_owned);
                }
            }
        }
        dto.generation_progress = tokio::fs::read_to_string(dir.join("generation-progress"))
            .await
            .ok()
            .map(|v| v.trim().to_owned());
        dto.generation_device = tokio::fs::read_to_string(dir.join("generation-device"))
            .await
            .ok()
            .map(|v| v.trim().to_owned());
    }
    dto
}

#[derive(Deserialize, IntoParams)]
pub struct JobQuery {
    /// Comma-separated states, for example `failed,queued`.
    pub state: Option<String>,
    pub book_id: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

/// List jobs, newest first.
#[utoipa::path(get, path = "/api/v1/jobs", params(JobQuery), security(("bearer" = [])), responses((status = 200, body = Vec<JobDto>)))]
pub async fn list_jobs(
    State(s): State<AppState>,
    Query(q): Query<JobQuery>,
) -> Result<Json<Vec<JobDto>>, ApiError> {
    let states = q
        .state
        .as_deref()
        .map(|v| {
            v.split(',')
                .map(|x| x.trim().parse::<JobState>())
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?
        .unwrap_or_default();
    let book_id = q.book_id.as_deref().map(str::parse).transpose()?;
    let jobs = s
        .jobs
        .list(JobFilter {
            states,
            book_id,
            limit: q.limit,
            offset: q.offset,
        })
        .await?;
    let mut result = Vec::with_capacity(jobs.len());
    for job in jobs {
        result.push(with_generation_status(&s, job).await);
    }
    Ok(Json(result))
}

fn id(raw: &str) -> Result<JobId, ApiError> {
    Ok(raw.parse()?)
}

/// Get job status.
#[utoipa::path(get, path = "/api/v1/jobs/{id}", params(("id" = String, Path)), security(("bearer" = [])),
    responses((status = 200, body = JobDto), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_job(
    State(s): State<AppState>,
    Path(raw): Path<String>,
) -> Result<Json<JobDto>, ApiError> {
    Ok(Json(
        with_generation_status(&s, s.jobs.get(&id(&raw)?).await?).await,
    ))
}

/// Cancel a job. Running jobs stop at the next stage boundary (`cancel_requested` is set meanwhile).
#[utoipa::path(post, path = "/api/v1/jobs/{id}/cancel", params(("id" = String, Path)), security(("bearer" = [])),
    responses((status = 200, body = JobDto), (status = 409, body = crate::error::ErrorBody)))]
pub async fn cancel_job(
    State(s): State<AppState>,
    Path(raw): Path<String>,
) -> Result<Json<JobDto>, ApiError> {
    Ok(Json(s.jobs.cancel(&id(&raw)?).await?.into()))
}

#[derive(Deserialize, IntoParams)]
pub struct RetryQuery {
    /// Retry even if the failure was permanent or the attempt budget is spent.
    #[serde(default)]
    pub force: bool,
}

/// Retry a failed job, resuming from its checkpoint.
#[utoipa::path(post, path = "/api/v1/jobs/{id}/retry", params(("id" = String, Path), RetryQuery), security(("bearer" = [])),
    responses((status = 200, body = JobDto), (status = 409, body = crate::error::ErrorBody)))]
pub async fn retry_job(
    State(s): State<AppState>,
    Path(raw): Path<String>,
    Query(q): Query<RetryQuery>,
) -> Result<Json<JobDto>, ApiError> {
    let job = s.jobs.retry(&id(&raw)?, q.force).await?;
    s.wake.notify_one();
    Ok(Json(job.into()))
}

/// Regenerate from scratch as a new job.
#[utoipa::path(post, path = "/api/v1/jobs/{id}/regenerate", params(("id" = String, Path)), security(("bearer" = [])),
    responses((status = 202, body = JobDto)))]
pub async fn regenerate_job(
    State(s): State<AppState>,
    Path(raw): Path<String>,
) -> Result<(axum::http::StatusCode, Json<JobDto>), ApiError> {
    let job = s.jobs.regenerate(&id(&raw)?).await?;
    s.wake.notify_one();
    Ok((axum::http::StatusCode::ACCEPTED, Json(job.into())))
}

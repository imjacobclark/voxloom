use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use voxloom_core::domain::catalogue::{Book, BookId};
use voxloom_core::domain::workflow::{IdempotencyKey, JobKind};

use super::jobs::JobDto;
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Serialize, ToSchema)]
pub struct BookDto {
    pub id: String,
    pub source: String,
    pub external_id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub discovered_at: DateTime<Utc>,
    pub content_url: Option<String>,
    pub linkding_url: Option<String>,
    pub bookorbit_url: Option<String>,
    pub notebook_url: Option<String>,
    pub notebook_source_url: Option<String>,
    pub research_source_count: usize,
}

impl From<Book> for BookDto {
    fn from(b: Book) -> Self {
        Self {
            id: b.id.to_string(),
            source: b.source.as_str().into(),
            external_id: b.external_id.as_str().into(),
            title: b.title.as_str().into(),
            authors: b.authors,
            language: b.language,
            discovered_at: b.discovered_at,
            content_url: None,
            linkding_url: None,
            bookorbit_url: None,
            notebook_url: None,
            notebook_source_url: None,
            research_source_count: 0,
        }
    }
}

#[derive(Deserialize)]
struct ImportedArticle {
    id: u64,
    book_id: u64,
    library_id: u64,
    url: String,
}

async fn imported_articles(s: &AppState) -> Vec<ImportedArticle> {
    if let Some((path, _)) = &s.linkding_public {
        if let Ok(raw) = tokio::fs::read(path).await {
            return serde_json::from_slice(&raw).unwrap_or_default();
        }
    }
    Vec::new()
}

async fn with_notebook(s: &AppState, book: Book, articles: &[ImportedArticle]) -> BookDto {
    let link = match &s.notebook_library {
        Some(library) => library.cached_link(&book).await,
        None => None,
    };
    let mut dto = BookDto::from(book);
    if let Some((name, base)) = &s.bookorbit_public {
        if dto.source == *name {
            if let Some((library, id)) = dto.external_id.split_once(':') {
                if id.parse::<u64>().is_ok() {
                    dto.bookorbit_url = Some(
                        voxloom_adapters::url_guard::join(base, &format!("/book/{id}")).to_string(),
                    );
                    if let Some((_, linkding_base)) = &s.linkding_public {
                        if let Some(article) = articles.iter().find(|article| {
                            Some(article.book_id) == id.parse().ok()
                                && Some(article.library_id) == library.parse().ok()
                        }) {
                            dto.content_url = Some(article.url.clone());
                            dto.linkding_url = Some(
                                voxloom_adapters::url_guard::join(
                                    linkding_base,
                                    &format!("/bookmarks/{}/edit", article.id),
                                )
                                .to_string(),
                            );
                        }
                    }
                }
            }
        }
    }
    if let Some(link) = link {
        dto.notebook_url = Some(link.notebook_url);
        dto.notebook_source_url = Some(link.source_url);
        dto.research_source_count = link.external_source_ids.len();
    }
    dto
}

#[derive(Deserialize, IntoParams)]
pub struct Page {
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

/// List catalogued books.
#[utoipa::path(get, path = "/api/v1/books", params(Page), security(("bearer" = [])), responses((status = 200, body = Vec<BookDto>)))]
pub async fn list_books(
    State(s): State<AppState>,
    Query(p): Query<Page>,
) -> Result<Json<Vec<BookDto>>, ApiError> {
    let books = s
        .books
        .list(p.limit.unwrap_or(50), p.offset.unwrap_or(0))
        .await?;
    let articles = imported_articles(&s).await;
    let mut result = Vec::with_capacity(books.len());
    for book in books {
        result.push(with_notebook(&s, book, &articles).await);
    }
    Ok(Json(result))
}

fn parse_book(id: &str) -> Result<BookId, ApiError> {
    Ok(id.parse::<BookId>()?)
}

/// Get one book.
#[utoipa::path(get, path = "/api/v1/books/{id}", params(("id" = String, Path, description = "Book id")), security(("bearer" = [])),
    responses((status = 200, body = BookDto), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_book(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<BookDto>, ApiError> {
    let id = parse_book(&id)?;
    let b = s
        .books
        .get(&id)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "not_found", "book not found"))?;
    Ok(Json(
        with_notebook(&s, b, &imported_articles(&s).await).await,
    ))
}

#[derive(Serialize, ToSchema)]
pub struct SyncResponse {
    pub seen: usize,
    pub new_books: Vec<String>,
    /// Jobs enqueued automatically because of `worker.auto_generate`.
    pub jobs_submitted: usize,
}

/// Poll the configured book source now, adding new books to the catalogue.
#[utoipa::path(post, path = "/api/v1/books/sync", security(("bearer" = [])), responses((status = 200, body = SyncResponse), (status = 502, body = crate::error::ErrorBody)))]
pub async fn sync_books(State(s): State<AppState>) -> Result<Json<SyncResponse>, ApiError> {
    let (report, submitted) = s.sync_and_enqueue().await?;
    Ok(Json(SyncResponse {
        seen: report.seen,
        new_books: report.new_books.iter().map(ToString::to_string).collect(),
        jobs_submitted: submitted,
    }))
}

#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct GenerateRequest {
    pub profile_id: Option<String>,
    /// Re-sending the same key returns the existing job. Defaults to one job per (kind, book, profile).
    pub idempotency_key: Option<String>,
}

#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct CombinedRequest {
    pub audiobook_profile_id: Option<String>,
    pub podcast_profile_id: Option<String>,
    pub idempotency_key: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct SubmittedJob {
    /// `false` when an identical submission already existed.
    pub created: bool,
    pub job: JobDto,
}

#[derive(Serialize, ToSchema)]
pub struct SubmissionResponse {
    pub jobs: Vec<SubmittedJob>,
}

fn key(raw: &Option<String>, suffix: Option<&str>) -> Result<Option<IdempotencyKey>, ApiError> {
    raw.as_deref()
        .map(|k| {
            IdempotencyKey::new(&suffix.map_or_else(|| k.to_owned(), |s| format!("{k}:{s}")))
                .map_err(ApiError::from)
        })
        .transpose()
}

async fn submit_many(
    s: &AppState,
    book: &str,
    items: Vec<(JobKind, Option<String>, Option<IdempotencyKey>)>,
) -> Result<Response, ApiError> {
    let book = parse_book(book)?;
    let mut jobs = Vec::new();
    for (kind, profile, k) in items {
        let (job, created) = s.submit(kind, book, profile.as_deref(), k).await?;
        jobs.push(SubmittedJob {
            created,
            job: job.into(),
        });
    }
    let status = if jobs.iter().any(|j| j.created) {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(SubmissionResponse { jobs })).into_response())
}

/// Queue complete, unabridged audiobook generation.
#[utoipa::path(post, path = "/api/v1/books/{id}/audiobook", params(("id" = String, Path)), request_body = GenerateRequest, security(("bearer" = [])),
    responses((status = 202, body = SubmissionResponse), (status = 200, description = "Already submitted", body = SubmissionResponse)))]
pub async fn generate_audiobook(
    State(s): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<GenerateRequest>>,
) -> Result<Response, ApiError> {
    let b = body.map(|j| j.0).unwrap_or_default();
    submit_many(
        &s,
        &id,
        vec![(
            JobKind::Audiobook,
            b.profile_id,
            key(&b.idempotency_key, None)?,
        )],
    )
    .await
}

/// Queue a multi-speaker, source-grounded podcast.
#[utoipa::path(post, path = "/api/v1/books/{id}/podcast", params(("id" = String, Path)), request_body = GenerateRequest, security(("bearer" = [])),
    responses((status = 202, body = SubmissionResponse), (status = 200, description = "Already submitted", body = SubmissionResponse)))]
pub async fn generate_podcast(
    State(s): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<GenerateRequest>>,
) -> Result<Response, ApiError> {
    let b = body.map(|j| j.0).unwrap_or_default();
    submit_many(
        &s,
        &id,
        vec![(
            JobKind::Podcast,
            b.profile_id,
            key(&b.idempotency_key, None)?,
        )],
    )
    .await
}

/// Queue a chapter-level podcast series.
#[utoipa::path(post, path = "/api/v1/books/{id}/podcast-series", params(("id" = String, Path)), request_body = GenerateRequest, security(("bearer" = [])),
    responses((status = 202, body = SubmissionResponse), (status = 200, description = "Already submitted", body = SubmissionResponse)))]
pub async fn generate_podcast_series(
    State(s): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<GenerateRequest>>,
) -> Result<Response, ApiError> {
    let b = body.map(|j| j.0).unwrap_or_default();
    submit_many(
        &s,
        &id,
        vec![(
            JobKind::PodcastSeries,
            b.profile_id,
            key(&b.idempotency_key, None)?,
        )],
    )
    .await
}

/// Queue the audiobook and the podcast together (two jobs).
#[utoipa::path(post, path = "/api/v1/books/{id}/generate", params(("id" = String, Path)), request_body = CombinedRequest, security(("bearer" = [])),
    responses((status = 202, body = SubmissionResponse), (status = 200, description = "Already submitted", body = SubmissionResponse)))]
pub async fn generate_combined(
    State(s): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CombinedRequest>>,
) -> Result<Response, ApiError> {
    let b = body.map(|j| j.0).unwrap_or_default();
    submit_many(
        &s,
        &id,
        vec![
            (
                JobKind::Audiobook,
                b.audiobook_profile_id,
                key(&b.idempotency_key, Some("audiobook"))?,
            ),
            (
                JobKind::Podcast,
                b.podcast_profile_id,
                key(&b.idempotency_key, Some("podcast"))?,
            ),
        ],
    )
    .await
}

//! Versioned REST API (`/api/v1`) with generated OpenAPI documentation.

use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderValue, Method};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use subtle::ConstantTimeEq;
use tower_http::cors::CorsLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;
use utoipa::OpenApi;

use crate::error::ApiError;
use crate::state::AppState;

pub mod books;
pub mod health;
pub mod imports;
pub mod jobs;
pub mod linkding;
pub mod media;
pub mod profiles;
pub mod pastes;
pub mod pipeline;
pub mod reset;

#[derive(OpenApi)]
#[openapi(
    info(title = "Voxloom API", version = "1.0.0", description = "Turn ebooks into audiobooks and podcasts. Long-running work returns job ids."),
    paths(
        health::live, health::ready, health::providers, health::metrics,
        books::list_books, books::get_book, books::sync_books, books::generate_audiobook, books::generate_podcast,
        books::generate_podcast_series, books::generate_combined,
        jobs::list_jobs, jobs::get_job, jobs::cancel_job, jobs::retry_job, jobs::regenerate_job,
        profiles::list_profiles, profiles::get_profile, profiles::put_profile,
        media::list_media, linkding::add_bookmark,
        reset::status, reset::start, reset::estimate,
        imports::list, imports::retry,
        pastes::list, pastes::submit, pastes::retry,
        pipeline::book, pipeline::step, pipeline::paste_step,
    ),
    components(schemas(
        crate::error::ErrorBody, crate::error::ErrorDetail,
        health::Liveness, health::Readiness, health::CheckResult, health::ProviderView,
        books::BookDto, books::SyncResponse, books::GenerateRequest, books::CombinedRequest,
        books::SubmissionResponse, books::SubmittedJob,
        jobs::JobDto, jobs::FailureDto,
        profiles::ProfileDto, profiles::SpeakerDto,
        media::MediaDto, linkding::BookmarkRequest, linkding::BookmarkResponse,
        crate::reset::ResetStatus, reset::ResetRequest, crate::turbo::Estimate,
        imports::ImportRow, imports::Imports, imports::ImportAction,
        pastes::PasteRequest, crate::pastes::Outputs,
    )),
    modifiers(&SecurityAddon),
)]
pub struct ApiDoc;

struct SecurityAddon;
impl utoipa::Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
        let c = openapi.components.get_or_insert_with(Default::default);
        c.add_security_scheme(
            "bearer",
            SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
        );
    }
}

async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

async fn require_auth(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if let Some(expected) = &state.auth_token {
        let presented = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        // Constant-time comparison; lengths are compared after hashing-free padding by `ct_eq` on equal-length check.
        let ok = presented.len() == expected.expose().len()
            && bool::from(presented.as_bytes().ct_eq(expected.expose().as_bytes()));
        if !ok {
            return Err(ApiError::unauthorized());
        }
    }
    if req.method() != Method::GET && !req.uri().path().ends_with("/library/reset") && !req.uri().path().ends_with("/library/turbo/settings") {
        let guard = state.reset.gate.try_read().map_err(|_| {
            ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "reset_in_progress",
                "Library reset is in progress",
            )
        })?;
        if state.reset.paused() {
            return Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "reset_in_progress",
                "Library reset is in progress",
            ));
        }
        let response = next.run(req).await;
        drop(guard);
        return Ok(response);
    }
    Ok(next.run(req).await)
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::CACHE_CONTROL,
        h.get(header::CACHE_CONTROL)
            .cloned()
            .unwrap_or(HeaderValue::from_static("no-store")),
    );
    resp
}

pub fn router(state: AppState, cfg: &crate::config::ServerConfig) -> Router {
    let protected = Router::new()
        .route("/books", get(books::list_books))
        .route("/books/sync", post(books::sync_books))
        .route("/books/{id}", get(books::get_book))
        .route("/books/{id}/audiobook", post(books::generate_audiobook))
        .route("/books/{id}/podcast", post(books::generate_podcast))
        .route(
            "/books/{id}/podcast-series",
            post(books::generate_podcast_series),
        )
        .route("/books/{id}/generate", post(books::generate_combined))
        .route("/jobs", get(jobs::list_jobs))
        .route("/jobs/{id}", get(jobs::get_job))
        .route("/jobs/{id}/cancel", post(jobs::cancel_job))
        .route("/jobs/{id}/retry", post(jobs::retry_job))
        .route("/jobs/{id}/regenerate", post(jobs::regenerate_job))
        .route("/profiles", get(profiles::list_profiles))
        .route(
            "/profiles/{id}",
            get(profiles::get_profile).put(profiles::put_profile),
        )
        .route("/providers", get(health::providers))
        .route("/linkding/bookmarks", post(linkding::add_bookmark))
        .route("/linkding/imports", get(imports::list))
        .route("/linkding/imports/{id}/retry", post(imports::retry))
        .route("/content/pastes", get(pastes::list).post(pastes::submit))
        .route("/content/pastes/{id}/retry", post(pastes::retry))
        .route("/content/pastes/{id}/pipeline/{step}", get(pipeline::paste_step))
        .route("/books/{id}/pipeline", get(pipeline::book))
        .route("/jobs/{id}/pipeline/{step}", get(pipeline::step))
        .route("/media", get(media::list_media))
        .route("/library/reset", get(reset::status).post(reset::start))
        .route("/library/turbo/estimate", get(reset::estimate))
        .route("/library/turbo/models", get(reset::models))
        .route("/library/turbo/settings", post(reset::settings))
        .route("/metrics", get(health::metrics))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth));

    let public = Router::new()
        .route("/health/live", get(health::live))
        .route("/health/ready", get(health::ready))
        .route("/openapi.json", get(openapi_json));

    let mut app = Router::new()
        .nest("/api/v1", protected.merge(public))
        .merge(crate::ui::router())
        .layer(DefaultBodyLimit::max(cfg.max_body_bytes))
        .layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(cfg.request_timeout_secs),
        ))
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn(security_headers))
        .with_state(state);

    let origins: Vec<HeaderValue> = cfg
        .allowed_origins
        .iter()
        .filter_map(|o| o.trim_end_matches('/').parse().ok())
        .collect();
    if !origins.is_empty() {
        app = app.layer(
            CorsLayer::new()
                .allow_origin(origins)
                .allow_methods([Method::GET, Method::POST, Method::PUT])
                .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
        );
    }
    app
}

impl ApiDoc {
    /// The OpenAPI document as pretty JSON.
    pub fn openapi_json() -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&<Self as OpenApi>::openapi())
    }
}

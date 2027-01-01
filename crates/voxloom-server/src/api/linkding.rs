use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{error::ApiError, state::AppState};

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BookmarkRequest {
    pub url: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub turbo: bool,
    pub mode: Option<String>,
    pub model: Option<String>,
    pub editorial_model: Option<String>,
    pub production: Option<crate::reset::ProductionPreferences>,
}

#[derive(Serialize, ToSchema)]
pub struct BookmarkResponse {
    pub id: u64,
    pub title: String,
    pub linkding_url: String,
}

#[utoipa::path(post, path = "/api/v1/linkding/bookmarks", request_body = BookmarkRequest, security(("bearer" = [])), responses((status = 200, body = BookmarkResponse)))]
pub async fn add_bookmark(
    State(s): State<AppState>,
    Json(request): Json<BookmarkRequest>,
) -> Result<Json<BookmarkResponse>, ApiError> {
    let client = s.linkding_bookmarks.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "linkding_unavailable",
            "Linkding bookmark creation is unavailable",
        )
    })?;
    let (_, public) = s.linkding_public.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "linkding_unavailable",
            "Linkding is unavailable",
        )
    })?;
    let raw = request.url.trim();
    let url = url::Url::parse(raw)
        .map_err(|_| ApiError::bad_request("Enter a valid HTTP or HTTPS URL"))?;
    if raw.len() > 2048
        || !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(ApiError::bad_request(
            "Enter a valid HTTP or HTTPS URL without embedded credentials",
        ));
    }
    let tags: Vec<String> = request
        .tags
        .into_iter()
        .map(|tag| tag.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .collect();
    if let Some(production) = &request.production { production.validate().map_err(ApiError::bad_request)?; }
    let default = s.reset.status().await.mode;
    let mode = request.mode.as_deref().or(request.turbo.then_some("turbo")).or_else(||request.production.as_ref().map(|_|default.as_str()));
    let selection = if let Some(mode) = mode { Some(s.reset.ensure_intake_mode(&s, mode, request.model.as_deref(), request.editorial_model.as_deref()).await.map_err(ApiError::bad_request)?) } else { None };
    if tags.len() > 32
        || tags
            .iter()
            .any(|tag| tag.len() > 128 || tag.chars().any(char::is_control))
    {
        return Err(ApiError::bad_request(
            "Use up to 32 tags, each at most 128 characters",
        ));
    }
    let saved = client
        .save(url.as_str(), tags)
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, "linkding_error", e.message))?;
    if let (Some((epoch, model_id, editorial_id)), Some(mode)) = (selection, mode) { s.reset.record_bookmark_mode(saved.id,&epoch,mode,model_id,editorial_id,request.production).await.map_err(|e|ApiError::new(StatusCode::INTERNAL_SERVER_ERROR,"turbo_intake",e))?; }
    Ok(Json(BookmarkResponse {
        id: saved.id,
        title: saved.title,
        linkding_url: voxloom_adapters::url_guard::join(
            public,
            &format!("/bookmarks/{}/edit", saved.id),
        )
        .to_string(),
    }))
}

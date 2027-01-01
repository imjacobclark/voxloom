use crate::{error::ApiError, pastes::Outputs, state::AppState};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PasteRequest {
    text: String,
    title: Option<String>,
    author: Option<String>,
    #[serde(default)]
    outputs: Outputs,
    #[serde(default)]
    turbo: bool,
    mode: Option<String>,
    model: Option<String>,
    editorial_model: Option<String>,
    production: Option<crate::reset::ProductionPreferences>,
}

fn unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "paste_unavailable",
        "Pasted text intake is unavailable",
    )
}

#[utoipa::path(get, path="/api/v1/content/pastes", security(("bearer"=[])), responses((status=200, description="Text intake catalogue and import status")))]
pub async fn list(State(s): State<AppState>) -> Result<Json<Value>, ApiError> {
    let Some(pastes) = &s.pastes else {
        return Ok(Json(json!({"enabled":false,"entries":[]})));
    };
    Ok(Json(
        json!({"enabled":true,"entries":pastes.list().await?.iter().map(|p| p.view()).collect::<Vec<_>>()}),
    ))
}

#[utoipa::path(post, path="/api/v1/content/pastes", request_body=PasteRequest, security(("bearer"=[])), responses((status=202, description="Accepted or previously submitted text")))]
pub async fn submit(
    State(s): State<AppState>,
    Json(req): Json<PasteRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let pastes = s.pastes.as_ref().ok_or_else(unavailable)?;
    if req.text.trim().is_empty()
        || req.text.len() > 512 * 1024
        || req.text.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                || matches!(c, '\u{fffe}' | '\u{ffff}')
        })
    {
        return Err(ApiError::bad_request(
            "Paste nonempty text up to 512 KiB without unsupported control characters",
        ));
    }
    let title = req
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            req.text
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("Pasted text")
                .chars()
                .take(160)
                .collect()
        });
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let author = req
        .author
        .map(|a| a.trim().to_owned())
        .filter(|a| !a.is_empty());
    if title.is_empty()
        || title.chars().count() > 240
        || title
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
        || author
            .as_ref()
            .is_some_and(|a| a.chars().count() > 160 || a.chars().any(char::is_control))
    {
        return Err(ApiError::bad_request(
            "Title or author is invalid or too long",
        ));
    }
    if let Some(production) = &req.production { production.validate().map_err(ApiError::bad_request)?; }
    let default = s.reset.status().await.mode;
    let mode = req.mode.or_else(|| req.turbo.then(|| "turbo".into())).or_else(||req.production.as_ref().map(|_|default));
    let (turbo_epoch, model_id, editorial_id) = if let Some(mode) = &mode {
        let (epoch, model_id, editorial_id) = s.reset.ensure_intake_mode(&s,mode,req.model.as_deref(), req.editorial_model.as_deref()).await.map_err(ApiError::bad_request)?;
        (Some(epoch), model_id, editorial_id)
    } else { (None, None, None) };
    let item = pastes.submit(req.text, title, author, req.outputs, turbo_epoch, mode, model_id, editorial_id, req.production).await?;
    Ok((StatusCode::ACCEPTED, Json(item.view())))
}

#[utoipa::path(post, path="/api/v1/content/pastes/{id}/retry", params(("id"=String,Path)),security(("bearer"=[])),responses((status=202,description="Intake reconciliation requested")))]
pub async fn retry(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let item = s
        .pastes
        .as_ref()
        .ok_or_else(unavailable)?
        .retry(&id)
        .await?;
    Ok((StatusCode::ACCEPTED, Json(item.view())))
}

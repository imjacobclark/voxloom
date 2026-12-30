use axum::{extract::State, http::StatusCode, Json};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::{error::ApiError, reset::ResetStatus, state::AppState};

#[derive(Deserialize, ToSchema)]
pub struct ResetRequest {
    pub confirmation: String,
}

#[utoipa::path(get, path = "/api/v1/library/reset", security(("bearer" = [])), responses((status = 200, body = ResetStatus)))]
pub async fn status(State(app): State<AppState>) -> Json<ResetStatus> {
    Json(app.reset.status().await)
}

#[utoipa::path(post, path = "/api/v1/library/reset", request_body = ResetRequest, security(("bearer" = [])), responses((status = 202, body = ResetStatus)))]
pub async fn start(
    State(app): State<AppState>,
    Json(request): Json<ResetRequest>,
) -> Result<(StatusCode, Json<ResetStatus>), ApiError> {
    if request.confirmation != "RESET" {
        return Err(ApiError::bad_request(
            "Type RESET to confirm library regeneration",
        ));
    }
    let status = app
        .reset
        .clone()
        .start(app)
        .await
        .map_err(|error| ApiError::new(StatusCode::CONFLICT, "reset_unavailable", error))?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}

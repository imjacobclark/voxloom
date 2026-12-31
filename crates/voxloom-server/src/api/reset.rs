use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::{error::ApiError, reset::ResetStatus, state::AppState};

#[derive(Deserialize, ToSchema)]
pub struct ResetRequest {
    pub confirmation: String,
    #[serde(default)]
    pub turbo: bool,
}

#[derive(Deserialize)]
pub struct EstimateQuery {
    #[serde(default)]
    calculate: bool,
}

#[utoipa::path(get, path = "/api/v1/library/turbo/estimate", params(("calculate"=Option<bool>, Query, description="Start measuring library content")), security(("bearer" = [])), responses((status = 200, body = crate::turbo::Estimate)))]
pub async fn estimate(
    State(app): State<AppState>,
    Query(query): Query<EstimateQuery>,
) -> Json<crate::turbo::Estimate> {
    Json(app.reset.clone().estimate(app, query.calculate).await)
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
    if request.confirmation
        != if request.turbo {
            "RESET TURBO"
        } else {
            "RESET"
        }
    {
        return Err(ApiError::bad_request(
            "Type the displayed confirmation to regenerate the library",
        ));
    }
    let status = app
        .reset
        .clone()
        .start(app, request.turbo)
        .await
        .map_err(|error| ApiError::new(StatusCode::CONFLICT, "reset_unavailable", error))?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}

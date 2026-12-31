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

#[derive(Deserialize)]
pub struct TurboSettings { model: Option<String>, #[serde(default)] local: bool }

pub async fn settings(State(app):State<AppState>, Json(request):Json<TurboSettings>) -> Result<Json<ResetStatus>,ApiError> {
    let status = app.reset.configure_turbo(&app,request.model,request.local).await.map_err(|error|ApiError::new(StatusCode::CONFLICT,"turbo_settings",error))?;
    Ok(Json(status))
}

pub async fn models(State(app):State<AppState>) -> Result<Json<serde_json::Value>,ApiError> {
    let library = app.notebook_library.as_ref().ok_or_else(||ApiError::bad_request("Notebook library is unavailable"))?;
    let mut models = library.turbo_models().await.map_err(|e|ApiError::new(StatusCode::BAD_GATEWAY,"model_catalogue",e.message))?;
    let estimate = app.reset.clone().estimate(app.clone(),false).await;
    if estimate.state == "completed" {
        for model in &mut models {
            if let (Some(input),Some(output)) = (model["input_per_million"].as_f64(),model["output_per_million"].as_f64()) {
                let (low,high) = estimate.comparison(input,output);
                model["low_usd"] = serde_json::json!(low);
                model["high_usd"] = serde_json::json!(high);
            }
        }
    }
    Ok(Json(serde_json::json!({"models":models,"estimate":estimate})))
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

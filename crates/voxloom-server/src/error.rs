use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use utoipa::ToSchema;
use voxloom_core::{CoreError, RepoError};

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorDetail {
    pub code: String,
    pub message: String,
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }
    pub fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid credentials",
        )
    }
}

impl From<CoreError> for ApiError {
    fn from(e: CoreError) -> Self {
        match e {
            CoreError::Validation(v) => Self::bad_request(v.to_string()),
            CoreError::NotFound(w) => {
                Self::new(StatusCode::NOT_FOUND, "not_found", format!("{w} not found"))
            }
            CoreError::Transition(t) => {
                Self::new(StatusCode::CONFLICT, "invalid_transition", t.to_string())
            }
            CoreError::Repository(RepoError::NotFound) => {
                Self::new(StatusCode::NOT_FOUND, "not_found", "not found")
            }
            CoreError::Repository(RepoError::Conflict) => Self::new(
                StatusCode::CONFLICT,
                "conflict",
                "the record was changed concurrently; retry",
            ),
            CoreError::Source(m) => Self::new(StatusCode::BAD_GATEWAY, "source_error", m),
            CoreError::Repository(RepoError::Backend(m)) => {
                // Details stay in the logs; callers get nothing about storage internals.
                tracing::error!(error = %m, "storage failure");
                Self::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "internal error",
                )
            }
        }
    }
}

impl From<voxloom_core::ValidationError> for ApiError {
    fn from(e: voxloom_core::ValidationError) -> Self {
        Self::bad_request(e.to_string())
    }
}

impl From<RepoError> for ApiError {
    fn from(e: RepoError) -> Self {
        CoreError::from(e).into()
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: ErrorDetail {
                code: self.code.into(),
                message: self.message,
            },
        };
        (self.status, Json(body)).into_response()
    }
}

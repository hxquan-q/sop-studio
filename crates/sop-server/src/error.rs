use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use sop_agent::AgentError;
use sop_store::StoreError;

use crate::api::ErrorBody;

/// 回给界面的错误：状态码加一句可直接显示的中文说明。
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        let status = match &e {
            StoreError::NotFound(_) => StatusCode::NOT_FOUND,
            StoreError::Conflict(_) | StoreError::PageConflict(_) => StatusCode::CONFLICT,
            StoreError::Invalid(_) | StoreError::Audit(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self::new(status, e.to_string())
    }
}

impl From<AgentError> for ApiError {
    fn from(e: AgentError) -> Self {
        let status = match e {
            AgentError::Store(e) => return Self::from(e),
            AgentError::Config(_) | AgentError::Unsafe(_) => StatusCode::SERVICE_UNAVAILABLE,
            AgentError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
            AgentError::Cancelled => StatusCode::CONFLICT,
            AgentError::Reply(_) => StatusCode::UNPROCESSABLE_ENTITY,
            AgentError::Protocol(_)
            | AgentError::Rejected(_)
            | AgentError::Io(_)
            | AgentError::Json(_) => StatusCode::BAD_GATEWAY,
        };
        Self::new(status, e.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorBody {
                error: self.message,
            }),
        )
            .into_response()
    }
}

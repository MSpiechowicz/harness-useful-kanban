//! The error body every failed API call returns: `{"error": "<code>", "message": "<human>"}`.

use axum::Json;
use axum::http::header::WWW_AUTHENTICATE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::store::StoreError;

#[derive(Debug)]
pub enum ApiError {
    /// 400: bad JSON, an unknown station, a value out of range.
    InvalidRequest(String),
    /// 401: no token, or a wrong one.
    Unauthorized,
    /// 403: cookie sign-in without the CSRF header, or a foreign `Host`.
    Forbidden(&'static str),
    /// 404.
    NotFound,
    /// 409: the board's state refuses the call, for example a second open job for a ticket.
    Conflict(String),
    /// 405: only `POST` speaks MCP on this route.
    MethodNotAllowed,
    /// 406: the `Accept` header does not allow the server's answer.
    NotAcceptable,
    /// 413.
    PayloadTooLarge,
    /// 415: a body that is not declared as `application/json`.
    UnsupportedMediaType,
    /// 415: an upload whose `Content-Type` is not one of the image types the board takes.
    UnsupportedImageType,
    /// 500. The cause is logged, never sent.
    Internal,
}

impl ApiError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidRequest(message.into())
    }

    fn parts(&self) -> (StatusCode, &'static str, String) {
        match self {
            Self::InvalidRequest(message) => (StatusCode::BAD_REQUEST, "invalid_request", message.clone()),
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "a valid token is required".to_owned(),
            ),
            Self::Forbidden(message) => (StatusCode::FORBIDDEN, "forbidden", (*message).to_owned()),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found", "not found".to_owned()),
            Self::Conflict(message) => (StatusCode::CONFLICT, "conflict", message.clone()),
            Self::MethodNotAllowed => (
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "only POST is served here".to_owned(),
            ),
            Self::NotAcceptable => (
                StatusCode::NOT_ACCEPTABLE,
                "not_acceptable",
                "the Accept header must allow application/json and text/event-stream".to_owned(),
            ),
            Self::PayloadTooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "the request body is too large".to_owned(),
            ),
            Self::UnsupportedMediaType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                "the request body must be sent as application/json".to_owned(),
            ),
            Self::UnsupportedImageType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                "the image must be sent as image/png, image/jpeg, image/gif or image/webp".to_owned(),
            ),
            Self::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "something went wrong in the daemon".to_owned(),
            ),
        }
    }
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => Self::NotFound,
            StoreError::Conflict(message) => Self::Conflict(message),
            other => {
                tracing::error!("store failure: {other}");

                Self::Internal
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = self.parts();
        let mut response = (status, Json(json!({ "error": code, "message": message }))).into_response();

        if matches!(self, Self::Unauthorized) {
            response
                .headers_mut()
                .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }

        response
    }
}

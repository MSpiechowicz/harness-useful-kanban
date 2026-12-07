//! Trading the token for a session cookie, and ending the session.

use axum::extract::State;
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::ApiError;
use super::extract::ApiJson;
use crate::auth::{SESSION_SECONDS, clearing_cookie, hash_session_id, new_session_id, session_cookie, session_ids};
use crate::model::now_millis;
use crate::state::AppState;

#[derive(Deserialize)]
pub struct SignIn {
    token: String,
}

/// `POST /api/session`: 204 with a new session's cookie for the right token, 401 otherwise.
pub async fn sign_in(State(state): State<AppState>, ApiJson(body): ApiJson<SignIn>) -> Result<Response, ApiError> {
    if !state.auth.accepts(&body.token) {
        return Err(ApiError::Unauthorized);
    }

    let id = new_session_id().map_err(|error| {
        tracing::error!("cannot make a session id: {error}");
        ApiError::Internal
    })?;

    let expires_at = now_millis() + SESSION_SECONDS * 1000;
    state.store.create_session(hash_session_id(&id), expires_at).await?;

    Ok(with_cookie(&session_cookie(&id)))
}

/// `DELETE /api/session`: 204, the session of the request's cookie revoked and the cookie cleared.
pub async fn sign_out(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    for id in session_ids(&headers) {
        state.store.delete_session(hash_session_id(id)).await?;
    }

    Ok(with_cookie(&clearing_cookie()))
}

fn with_cookie(cookie: &str) -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();

    // The cookie is made of hex and fixed text, so it is a valid header value.
    if let Ok(value) = HeaderValue::from_str(cookie) {
        response.headers_mut().insert(SET_COOKIE, value);
    }

    response
}

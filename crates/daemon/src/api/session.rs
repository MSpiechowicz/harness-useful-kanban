//! Signing in — trading the daemon token or a username and password for a session cookie —, ending the session,
//! and asking who the current session is.

use axum::Json;
use axum::extract::State;
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use super::ApiError;
use super::extract::ApiJson;
use crate::auth::{SESSION_SECONDS, clearing_cookie, hash_session_id, new_session_id, session_cookie, session_ids};
use crate::model::{User, now_millis};
use crate::state::AppState;

/// The body of `POST /api/session`: either the daemon token, or a board user's username and password.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum SignIn {
    Token { token: String },
    Password { username: String, password: String },
}

/// `POST /api/session`: 204 with a new session's cookie for the right token or the right password, 401 otherwise.
/// A token session belongs to no user; a password session to that user.
pub async fn sign_in(State(state): State<AppState>, ApiJson(body): ApiJson<SignIn>) -> Result<Response, ApiError> {
    let user_id = match &body {
        SignIn::Token { token } => {
            if !state.auth.accepts(token) {
                return Err(ApiError::Unauthorized);
            }

            None
        }
        SignIn::Password { username, password } => match state.store.verify_user(username, password).await? {
            Some(user) => Some(user.id),
            None => return Err(ApiError::Unauthorized),
        },
    };

    let id = new_session_id().map_err(|error| {
        tracing::error!("cannot make a session id: {error}");
        ApiError::Internal
    })?;

    let expires_at = now_millis() + SESSION_SECONDS * 1000;
    let id_hash = hash_session_id(&id);

    match user_id {
        Some(user_id) => state.store.create_user_session(user_id, id_hash, expires_at).await?,
        None => state.store.create_session(id_hash, expires_at).await?,
    }

    Ok(with_cookie(&session_cookie(&id)))
}

/// Who the request's session belongs to.
#[derive(Debug, Serialize)]
pub struct SessionInfo {
    /// The signed-in board user, when the session was made with a password; none for a token session.
    pub user: Option<User>,
}

/// `GET /api/session`: who the current session is. A bearer-token call (no cookie) gets `user: null`.
pub async fn whoami(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<SessionInfo>, ApiError> {
    let mut user = None;

    for id in session_ids(&headers) {
        if let Some(found) = state.store.session_user(hash_session_id(id)).await? {
            user = Some(found);
            break;
        }
    }

    Ok(Json(SessionInfo { user }))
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

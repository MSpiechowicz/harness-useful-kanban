//! `GET` and `POST /api/users`: the board's users (multi-user sign-in, design 12). Listing needs any sign-in;
//! creating one needs the daemon token as a bearer header — a password-signed-in team member cannot add users.

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};

use super::ApiError;
use super::extract::ApiJson;
use crate::model::User;
use crate::state::AppState;

/// The body of `POST /api/users`.
#[derive(Debug, Deserialize)]
pub struct NewUser {
    pub username: String,
    pub password: String,
}

/// The answer of `POST /api/users`: the created user, never the password hash.
#[derive(Debug, Serialize)]
pub struct CreatedUser {
    pub user: User,
}

/// `GET /api/users`: every user, oldest first; names only.
pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<User>>, ApiError> {
    Ok(Json(state.store.users().await?))
}

/// `POST /api/users`: creates a user, bearer-token only. An invalid or taken username is a 409, a malformed body
/// a 400.
pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<NewUser>,
) -> Result<(axum::http::StatusCode, Json<CreatedUser>), ApiError> {
    if !state.auth.has_bearer(&headers) {
        return Err(ApiError::Forbidden(
            "creating a user needs the daemon token as a bearer header, not a session cookie",
        ));
    }

    if body.password.is_empty() {
        return Err(ApiError::invalid("password must not be empty"));
    }

    if !crate::store::is_valid_username(&body.username) {
        return Err(ApiError::invalid(format!(
            "username must be 1 to {} characters of letters, digits and `- _ .`, not starting with `-`, not `{}`",
            crate::store::MAX_USERNAME_CHARS,
            body.username
        )));
    }

    let user = state
        .store
        .create_user(&body.username, &body.password)
        .await
        .map_err(|error| match error {
            crate::store::StoreError::Conflict(message) => ApiError::Conflict(message),
            other => ApiError::from(other),
        })?;

    Ok((axum::http::StatusCode::CREATED, Json(CreatedUser { user })))
}

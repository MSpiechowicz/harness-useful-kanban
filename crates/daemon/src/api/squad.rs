//! `GET` and `PUT /api/squad`, and `POST /api/squad/import`: the roles, their seats and queues.
//!
//! The squad lives in the database (migration 010); the config file's `[squad]` tables were imported when the
//! database was fresh, and `POST /api/squad/import` re-imports them. `PUT` replaces the squad and applies to jobs
//! queued from then on — no restart.

use axum::Json;
use axum::extract::State;

use super::ApiError;
use super::extract::ApiJson;
use crate::config;
use crate::model::SquadStatus;
use crate::squad::Squad;
use crate::state::AppState;
use crate::store::Actor;

pub async fn show(State(state): State<AppState>) -> Result<Json<SquadStatus>, ApiError> {
    Ok(Json(state.store.squad().await?))
}

/// `PUT /api/squad`: replaces the whole squad. An invalid role (seats out of range, a bad model name, an unsafe
/// agent config) is a 400 and changes nothing.
pub async fn update(
    State(state): State<AppState>,
    ApiJson(squad): ApiJson<Squad>,
) -> Result<Json<SquadStatus>, ApiError> {
    let status = state
        .store
        .replace_squad(Actor::User, squad)
        .await
        .map_err(|error| match error {
            crate::store::StoreError::Conflict(message) => ApiError::invalid(message),
            other => ApiError::from(other),
        })?;

    Ok(Json(status))
}

/// `POST /api/squad/import`: re-reads the config file's `[squad]` tables into the database. No config file is a 404.
pub async fn import(State(state): State<AppState>) -> Result<Json<SquadStatus>, ApiError> {
    let Some(path) = &state.config_file else {
        return Err(ApiError::NotFound);
    };

    let text = std::fs::read_to_string(path).map_err(|_| ApiError::NotFound)?;
    let squad = config::squad_from_toml(&text).map_err(|error| ApiError::invalid(error.to_string()))?;

    let status = state
        .store
        .replace_squad(Actor::User, squad)
        .await
        .map_err(|error| match error {
            crate::store::StoreError::Conflict(message) => ApiError::invalid(message),
            other => ApiError::from(other),
        })?;

    Ok(Json(status))
}

//! `GET /api/squad`: the roles, their seats and queues.

use axum::Json;
use axum::extract::State;

use super::ApiError;
use crate::model::SquadStatus;
use crate::state::AppState;

pub async fn show(State(state): State<AppState>) -> Result<Json<SquadStatus>, ApiError> {
    Ok(Json(state.store.squad().await?))
}

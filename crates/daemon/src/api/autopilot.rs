//! The board-wide switch for automatic dispatch and moves.

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};

use super::{ApiError, extract::ApiJson};
use crate::state::AppState;

#[derive(Deserialize, Serialize)]
pub struct Autopilot {
    enabled: bool,
}

pub async fn show(State(state): State<AppState>) -> Result<Json<Autopilot>, ApiError> {
    Ok(Json(Autopilot {
        enabled: state.store.autopilot().await?,
    }))
}

pub async fn update(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Autopilot>,
) -> Result<Json<Autopilot>, ApiError> {
    state.store.set_autopilot(body.enabled).await?;

    Ok(Json(body))
}

//! `GET` and `PUT /api/preferences`.

use axum::Json;
use axum::extract::State;

use super::ApiError;
use super::extract::ApiJson;
use crate::model::Preferences;
use crate::state::AppState;

pub async fn show(State(state): State<AppState>) -> Result<Json<Preferences>, ApiError> {
    Ok(Json(state.store.preferences().await?))
}

/// An unknown theme fails to parse, which is a 400.
pub async fn update(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Preferences>,
) -> Result<Json<Preferences>, ApiError> {
    Ok(Json(state.store.set_theme(body.theme).await?))
}

//! `GET` and `PUT /api/preferences`.

use axum::Json;
use axum::extract::State;

use super::ApiError;
use super::extract::ApiJson;
use crate::model::{Preferences, PreferencesUpdate};
use crate::state::AppState;
use crate::validate;

pub async fn show(State(state): State<AppState>) -> Result<Json<Preferences>, ApiError> {
    Ok(Json(state.store.preferences().await?))
}

/// Unknown themes and board views fail JSON decoding with a 400. Validate column styles before writing.
pub async fn update(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<PreferencesUpdate>,
) -> Result<Json<Preferences>, ApiError> {
    if let Some(columns) = &body.columns {
        validate::column_styles(columns).map_err(ApiError::invalid)?;
    }

    Ok(Json(state.store.set_preferences(body).await?))
}

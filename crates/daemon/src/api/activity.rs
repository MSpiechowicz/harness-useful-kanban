//! The activity log, newest first, paged by `before`.

use axum::Json;
use axum::extract::{Path, State};
use serde::Deserialize;

use super::extract::ApiQuery;
use super::{ApiError, parse_id};
use crate::model::ActivityPage;
use crate::state::AppState;
use crate::store::ActivityQuery;
use crate::validate;

#[derive(Deserialize)]
pub struct Params {
    before: Option<i64>,
    limit: Option<i64>,
    ticket: Option<i64>,
}

/// `GET /api/activity?before=&limit=&ticket=`
pub async fn list(
    State(state): State<AppState>,
    ApiQuery(params): ApiQuery<Params>,
) -> Result<Json<ActivityPage>, ApiError> {
    let query = ActivityQuery {
        before: params.before,
        limit: page_size(params.limit)?,
        ticket: params.ticket,
    };

    Ok(Json(state.store.activity(query).await?))
}

/// `GET /api/tickets/{id}/activity?before=&limit=`
pub async fn for_ticket(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiQuery(params): ApiQuery<Params>,
) -> Result<Json<ActivityPage>, ApiError> {
    let limit = page_size(params.limit)?;

    Ok(Json(
        state
            .store
            .ticket_activity(parse_id(&id)?, params.before, limit)
            .await?,
    ))
}

fn page_size(limit: Option<i64>) -> Result<usize, ApiError> {
    validate::page_size(limit).map_err(ApiError::invalid)
}

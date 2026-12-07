//! The activity log, newest first, paged by `before`.

use axum::Json;
use axum::extract::{Path, State};
use serde::Deserialize;

use super::extract::ApiQuery;
use super::{ApiError, DEFAULT_PAGE, MAX_PAGE, parse_id};
use crate::model::ActivityPage;
use crate::state::AppState;
use crate::store::ActivityQuery;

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

/// The page size asked for: 50 by default, at most 200, at least 1.
fn page_size(limit: Option<i64>) -> Result<usize, ApiError> {
    match limit {
        None => Ok(DEFAULT_PAGE),
        Some(limit) if limit < 1 => Err(ApiError::invalid("the limit must be at least 1")),
        Some(limit) => Ok((limit as usize).min(MAX_PAGE)),
    }
}

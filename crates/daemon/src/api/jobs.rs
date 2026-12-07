//! The job routes: dispatch, read, list and cancel.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::LOCATION;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::extract::{ApiJson, ApiQuery};
use super::{ApiError, parse_id};
use crate::model::{Job, JobPage, JobState};
use crate::state::AppState;
use crate::store::{Actor, JobQuery};
use crate::validate;

#[derive(Deserialize)]
pub struct Dispatch {
    ticket: i64,
}

#[derive(Deserialize)]
pub struct ListParams {
    ticket: Option<i64>,
    state: Option<String>,
    before: Option<i64>,
    limit: Option<i64>,
}

/// `POST /api/jobs {"ticket": n}`: 201 with the queued job. 404 for a missing ticket, 409 for a station without a role
/// or a ticket that has an open job.
pub async fn dispatch(State(state): State<AppState>, ApiJson(body): ApiJson<Dispatch>) -> Result<Response, ApiError> {
    let job = state.store.dispatch_job(Actor::User, body.ticket).await?;
    let location = format!("/api/jobs/{}", job.id);

    Ok((StatusCode::CREATED, [(LOCATION, location)], Json(job)).into_response())
}

pub async fn show(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Job>, ApiError> {
    Ok(Json(state.store.job(parse_id(&id)?).await?))
}

/// `GET /api/jobs?ticket=&state=&before=&limit=`: newest first.
pub async fn list(
    State(state): State<AppState>,
    ApiQuery(params): ApiQuery<ListParams>,
) -> Result<Json<JobPage>, ApiError> {
    let state_filter = params
        .state
        .map(|name| {
            name.parse::<JobState>()
                .map_err(|error| ApiError::invalid(error.to_string()))
        })
        .transpose()?;

    let query = JobQuery {
        before: params.before,
        limit: validate::page_size(params.limit).map_err(ApiError::invalid)?,
        ticket: params.ticket,
        state: state_filter,
    };

    Ok(Json(state.store.jobs(query).await?))
}

/// `POST /api/jobs/{id}/cancel`: 200 with the cancelled job; a job cancelled already answers 200 too. 409 for one
/// that is done or failed.
pub async fn cancel(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Job>, ApiError> {
    Ok(Json(state.store.cancel_job(Actor::User, parse_id(&id)?).await?))
}

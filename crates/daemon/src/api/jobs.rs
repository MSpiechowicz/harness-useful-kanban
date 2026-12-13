//! The job routes: dispatch, read, list, cancel and a job's events.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::LOCATION;
use axum::response::{IntoResponse, Response};
use harness_useful_kanban_protocol::Role;
use serde::Deserialize;

use super::extract::{ApiJson, ApiQuery};
use super::{ApiError, parse_id};
use crate::model::{Job, JobEventPage, JobPage, JobState, Queue};
use crate::state::AppState;
use crate::store::{Actor, JobQuery};
use crate::validate;

#[derive(Deserialize)]
pub struct Dispatch {
    ticket: i64,
    /// The role to run the job as; the station's default when left out (backend for dev, planner for spec).
    role: Option<String>,
}

#[derive(Deserialize)]
pub struct ListParams {
    ticket: Option<i64>,
    state: Option<String>,
    before: Option<i64>,
    limit: Option<i64>,
}

/// `POST /api/jobs {"ticket": n, "role"?: "frontend"}`: 201 with the queued job. 404 for a missing ticket, 409 for a
/// station without a role, a role that does not serve it, or a ticket that has an open job.
pub async fn dispatch(State(state): State<AppState>, ApiJson(body): ApiJson<Dispatch>) -> Result<Response, ApiError> {
    let role = body
        .role
        .map(|name| {
            name.parse::<Role>()
                .map_err(|error| ApiError::invalid(error.to_string()))
        })
        .transpose()?;

    let job = state.store.dispatch_job(Actor::User, body.ticket, role).await?;
    let location = format!("/api/jobs/{}", job.id);

    Ok((StatusCode::CREATED, [(LOCATION, location)], Json(job)).into_response())
}

/// `GET /api/jobs/{id}`: a queued job carries `waiting`, why it has not started.
pub async fn show(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Job>, ApiError> {
    let mut job = state.store.job(parse_id(&id)?).await?;

    add_waiting(&state, std::slice::from_mut(&mut job)).await?;

    Ok(Json(job))
}

/// `GET /api/queue`: every queued job with why it has not started, in the order the queue hands them out.
pub async fn queue(State(state): State<AppState>) -> Result<Json<Queue>, ApiError> {
    let waiting = state.store.waiting(state.runners_stale_before()).await?;

    Ok(Json(Queue { waiting }))
}

/// Sets `waiting` on the queued jobs among `jobs`; the others have none.
async fn add_waiting(state: &AppState, jobs: &mut [Job]) -> Result<(), ApiError> {
    if jobs.iter().all(|job| job.state != JobState::Queued) {
        return Ok(());
    }

    let waiting = state.store.waiting(state.runners_stale_before()).await?;

    for job in jobs.iter_mut().filter(|job| job.state == JobState::Queued) {
        job.waiting = waiting
            .iter()
            .find(|waiting| waiting.job_id == job.id)
            .map(|waiting| waiting.reason.clone());
    }

    Ok(())
}

/// `GET /api/jobs?ticket=&state=&before=&limit=`: newest first; the queued jobs carry `waiting`.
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

    let mut page = state.store.jobs(query).await?;

    add_waiting(&state, &mut page.items).await?;

    Ok(Json(page))
}

/// `POST /api/jobs/{id}/cancel`: 200 with the cancelled job; a job cancelled already answers 200 too. 409 for one
/// that is done or failed.
pub async fn cancel(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Job>, ApiError> {
    Ok(Json(state.store.cancel_job(Actor::User, parse_id(&id)?).await?))
}

#[derive(Deserialize)]
pub struct EventParams {
    after: Option<i64>,
    limit: Option<i64>,
}

/// `GET /api/jobs/{id}/events?after=&limit=`: what the job's agent did, oldest first; 404 for a missing job.
pub async fn events(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiQuery(params): ApiQuery<EventParams>,
) -> Result<Json<JobEventPage>, ApiError> {
    let limit = validate::event_page_size(params.limit).map_err(ApiError::invalid)?;

    Ok(Json(state.store.job_events(parse_id(&id)?, params.after, limit).await?))
}

#[derive(Deserialize)]
pub struct Answer {
    answer: String,
}

/// Answer the PM first when both tracks are parked so the PM can relay the decision.
pub async fn answer(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<Answer>,
) -> Result<Json<crate::model::Ticket>, ApiError> {
    validate::ticket_text("answer", &body.answer).map_err(ApiError::invalid)?;
    Ok(Json(
        state
            .store
            .answer_question(Actor::User, parse_id(&id)?, body.answer, None)
            .await?,
    ))
}

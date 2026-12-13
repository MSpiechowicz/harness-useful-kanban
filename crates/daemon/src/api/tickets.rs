//! The ticket routes: create, read, list, the board and moves.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::LOCATION;
use axum::response::{IntoResponse, Response};
use harness_useful_kanban_protocol::Station;
use serde::Deserialize;

use super::extract::{ApiJson, ApiQuery};
use super::{ApiError, parse_id};
use crate::model::{Board, Ticket, TicketSummary};
use crate::state::AppState;
use crate::store::{Actor, StoreError};
use crate::validate;

#[derive(Deserialize)]
pub struct NewTicket {
    title: String,
    description: Option<String>,
    /// The id of the project the ticket belongs to; the default project when left out.
    project: Option<i64>,
}

#[derive(Deserialize)]
pub struct Move {
    station: Station,
}

#[derive(Deserialize)]
pub struct ListParams {
    station: Option<String>,
}

pub async fn board(State(state): State<AppState>) -> Result<Json<Board>, ApiError> {
    Ok(Json(state.store.board().await?))
}

pub async fn list(
    State(state): State<AppState>,
    ApiQuery(params): ApiQuery<ListParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let station = params
        .station
        .map(|name| {
            name.parse::<Station>()
                .map_err(|error| ApiError::invalid(error.to_string()))
        })
        .transpose()?;

    let items: Vec<TicketSummary> = state.store.tickets(station).await?;

    Ok(Json(serde_json::json!({ "items": items })))
}

/// `POST /api/tickets`: 201 with the ticket in the backlog at round 0.
pub async fn create(State(state): State<AppState>, ApiJson(body): ApiJson<NewTicket>) -> Result<Response, ApiError> {
    let title = validate::ticket_title(&body.title).map_err(ApiError::invalid)?;
    let description = body.description.unwrap_or_default();

    validate::ticket_description(&description).map_err(ApiError::invalid)?;

    if let Some(id) = body.project {
        state.store.project_by_id(id).await.map_err(|error| match error {
            StoreError::NotFound => ApiError::invalid(format!("project {id} does not exist")),
            other => ApiError::from(other),
        })?;
    }

    let ticket = state
        .store
        .create_ticket_in(Actor::User, title.to_owned(), description, body.project)
        .await?;
    let location = format!("/api/tickets/{}", ticket.summary.id);

    Ok((StatusCode::CREATED, [(LOCATION, location)], Json(ticket)).into_response())
}

pub async fn show(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Ticket>, ApiError> {
    Ok(Json(state.store.ticket(parse_id(&id)?).await?))
}

/// `POST /api/tickets/{id}/move`: to any station. The station the ticket is in already is a no-op that still answers 200.
///
/// A move back to `dev` (from test, review, security_review, awaiting_approval or merge) is the rework bounce of
/// design 5: it starts a new round (`round + 1`, `r<round + 1>` in job keys). A ticket runs at most
/// [`harness_useful_kanban_protocol::MAX_ROUNDS`] rounds; past the cap the move is a 409 and the PM re-plans or
/// escalates.
///
/// Moving to `merge` or `awaiting_approval` runs the forge (design 10, see [`crate::forge::flow`]), the forge of the ticket's project: the plain forge
/// merges the ticket's newest finished branch into the remote's base branch and pushes, then the ticket lands in
/// `done` — or back in `dev` when the merge conflicts; an API forge (github) opens a PR at `awaiting_approval` and
/// merges it through the API once a reviewer approves. 409 before the ticket moves when the forge's pre-checks fail.
pub async fn move_to(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<Move>,
) -> Result<Json<Ticket>, ApiError> {
    let id = parse_id(&id)?;

    // The ticket's own project decides the forge: the plain forge refuses before the ticket moves, so a failed
    // approval does not leave it stranded in `merge`.
    let (project, _) = state.project_of_ticket(id).await?;

    if body.station == Station::Merge && !project.forge.is_api() {
        if project.repo.is_none() {
            return Err(ApiError::Conflict(
                "set [project] repo in the config to merge a ticket on approval".to_owned(),
            ));
        }

        if state.store.mergeable_branch(id).await?.is_none() {
            return Err(ApiError::Conflict(format!(
                "#{id} has no finished job with a branch to merge"
            )));
        }
    }

    let ticket = crate::forge::flow::move_with_forge(&state, Actor::User, id, body.station)
        .await
        .map_err(|error| match error {
            crate::forge::flow::FlowError::Conflict(message) => ApiError::Conflict(message),
            crate::forge::flow::FlowError::Store(store) => ApiError::from(store),
        })?;

    Ok(Json(ticket))
}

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
use crate::store::Actor;
use crate::validate;

#[derive(Deserialize)]
pub struct NewTicket {
    title: String,
    description: Option<String>,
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

    let ticket = state
        .store
        .create_ticket(Actor::User, title.to_owned(), description)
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
/// Moving to `merge` is the plain-git forge's approval (design 10): the daemon merges the ticket's newest finished
/// branch into the remote's base branch and pushes, then the ticket lands in `done` — or back in `dev` when the
/// merge conflicts. 409 before the ticket moves when there is no `[project] repo` or no finished branch to merge.
pub async fn move_to(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<Move>,
) -> Result<Json<Ticket>, ApiError> {
    let id = parse_id(&id)?;

    if body.station == Station::Merge {
        // Refuse before the ticket moves, so a failed approval does not leave it stranded in `merge`.
        state.store.ticket(id).await?;

        if state.project.repo.is_none() {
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

    let ticket = state.store.move_ticket(Actor::User, id, body.station).await?;

    if body.station == Station::Merge {
        return Ok(Json(approve_merge(state, id).await?));
    }

    Ok(Json(ticket))
}

/// Merges the ticket's branch and pushes it (one merge at a time), then moves the ticket to `done`, or back to
/// `dev` with a `forge.merge_failed` row when git refused. Either way a `forge.*` row tells the story.
async fn approve_merge(state: AppState, id: i64) -> Result<Ticket, ApiError> {
    let Some((branch, head)) = state.store.mergeable_branch(id).await? else {
        return Err(ApiError::Conflict(format!(
            "#{id} has no finished job with a branch to merge"
        )));
    };

    let _guard = state.forge_lock.lock().await;
    let project = (*state.project).clone();

    match crate::forge::merge_and_push(&project, &branch).await {
        Ok(merged) => {
            state
                .store
                .log_forge(
                    id,
                    "forge.merged",
                    format!(
                        "Merged {} ({}) into {} on {} as {}",
                        merged.branch, merged.head, project.base_branch, project.remote, merged.commit
                    ),
                    serde_json::json!({
                        "branch": merged.branch,
                        "head": merged.head,
                        "commit": merged.commit,
                        "remote": project.remote,
                        "base_branch": project.base_branch,
                    }),
                )
                .await?;

            Ok(state.store.move_ticket(Actor::User, id, Station::Done).await?)
        }
        Err(reason) => {
            state
                .store
                .log_forge(
                    id,
                    "forge.merge_failed",
                    format!("Merging {branch} into {} failed: {reason}", project.base_branch),
                    serde_json::json!({ "branch": branch, "head": head, "error": reason }),
                )
                .await?;

            Ok(state.store.move_ticket(Actor::User, id, Station::Dev).await?)
        }
    }
}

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
pub async fn move_to(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<Move>,
) -> Result<Json<Ticket>, ApiError> {
    Ok(Json(
        state
            .store
            .move_ticket(Actor::User, parse_id(&id)?, body.station)
            .await?,
    ))
}

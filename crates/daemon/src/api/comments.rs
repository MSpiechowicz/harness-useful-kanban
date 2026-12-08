//! A ticket's comments, oldest first, paged by `after`; and writing one.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::extract::{ApiJson, ApiQuery};
use super::{ApiError, parse_id};
use crate::model::CommentPage;
use crate::state::AppState;
use crate::store::Actor;
use crate::validate;

#[derive(Deserialize)]
pub struct Params {
    after: Option<i64>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct NewComment {
    body: String,
}

/// `GET /api/tickets/{id}/comments?after=&limit=`
pub async fn list(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiQuery(params): ApiQuery<Params>,
) -> Result<Json<CommentPage>, ApiError> {
    let limit = validate::page_size(params.limit).map_err(ApiError::invalid)?;

    Ok(Json(state.store.comments(parse_id(&id)?, params.after, limit).await?))
}

/// `POST /api/tickets/{id}/comments`: 201 with the comment, as the user's. The ticket's `updated_at` stays.
pub async fn create(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<NewComment>,
) -> Result<Response, ApiError> {
    let id = parse_id(&id)?;
    let text = validate::comment_body(&body.body).map_err(ApiError::invalid)?;

    let comment = state.store.add_comment(Actor::User, id, None, text.to_owned()).await?;

    Ok((StatusCode::CREATED, Json(comment)).into_response())
}

//! The JSON API under `/api`. Every route needs the token (see [`crate::auth`]) except `POST /api/session`.

mod activity;
mod attachments;
mod autopilot;
mod comments;
mod data;
mod error;
mod extract;
mod jobs;
mod pr;
mod preferences;
mod project;
mod session;
mod squad;
mod sse;
mod tickets;
mod users;
mod version;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};

use crate::state::AppState;

pub use error::ApiError;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/session",
            post(session::sign_in).delete(session::sign_out).get(session::whoami),
        )
        .route("/users", get(users::list).post(users::create))
        .route("/version", get(version::show))
        .route("/board", get(tickets::board))
        .route("/tickets", get(tickets::list).post(tickets::create))
        .route("/tickets/{id}", get(tickets::show))
        .route("/tickets/{id}/pr", get(pr::status).post(pr::act))
        .route("/tickets/{id}/move", post(tickets::move_to))
        .route("/tickets/{id}/activity", get(activity::for_ticket))
        .route("/tickets/{id}/comments", get(comments::list).post(comments::create))
        // An image is far bigger than the JSON the global body limit is sized for: this route has its own.
        .route(
            "/attachments",
            post(attachments::upload).layer(DefaultBodyLimit::max(attachments::MAX_BYTES)),
        )
        .route("/attachments/{id}", get(attachments::show))
        .route("/activity", get(activity::list))
        .route("/activity/export", get(activity::export))
        .route("/jobs", get(jobs::list).post(jobs::dispatch))
        .route("/jobs/{id}", get(jobs::show))
        .route("/jobs/{id}/events", get(jobs::events))
        .route("/tickets/{id}/answer", post(jobs::answer))
        .route("/jobs/{id}/cancel", post(jobs::cancel))
        .route("/autopilot", get(autopilot::show).put(autopilot::update))
        .route("/queue", get(jobs::queue))
        .route("/squad", get(squad::show).put(squad::update))
        .route("/squad/import", post(squad::import))
        .route("/projects", get(project::list).post(project::create))
        .route("/projects/detect", post(project::detect))
        .route("/projects/folders", post(project::folders))
        .route(
            "/projects/{id}",
            get(project::show_one).put(project::update_one).delete(project::remove),
        )
        .route("/project", get(project::show).put(project::update))
        .route("/project/import", post(project::import))
        .route("/data", get(data::show).put(data::update))
        .route("/preferences", get(preferences::show).put(preferences::update))
        .route("/events", get(sse::stream))
}

/// A ticket or job id from the path; text that is no id names nothing.
fn parse_id(text: &str) -> Result<i64, ApiError> {
    text.parse().map_err(|_| ApiError::NotFound)
}

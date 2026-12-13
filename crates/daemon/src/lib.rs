//! The harness-useful-kanban daemon: the board's server.
//!
//! [`app`] builds the router (the JSON API under `/api`, the MCP server at `/mcp`, the runner socket at `/runner` and the
//! embedded board) so tests can drive it in process;
//! [`server::serve`] binds it to a socket.

pub mod api;
pub mod auth;
pub mod autopilot;
pub mod cli;
pub mod config;
pub mod db;
pub mod detect;
pub mod events;
pub mod forge;
mod headers;
pub mod mcp;
pub mod model;
pub mod password;
pub mod presence;
pub mod project;
pub mod retention;
pub mod runner;
pub mod secrets;
pub mod server;
pub mod squad;
pub mod state;
pub mod store;
pub mod token;
mod validate;
mod web;
pub mod webhooks;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Extension, Request, State};
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::Response;
use axum::routing::{any, get, post};

pub use state::AppState;

/// The version the binary reports (`<version>-dev` outside a release build).
pub const VERSION: &str = env!("HARNESS_KANBAN_VERSION");

/// The built board, embedded at compile time.
pub static WEB: include_dir::Dir<'static> = include_dir::include_dir!("$HARNESS_KANBAN_WEB_DIR");

/// The largest request body, in bytes.
const MAX_BODY: usize = 64 * 1024;

/// The whole daemon as one router. The layers run outermost first: the security headers (also on refusals), then the
/// `Host`, `Origin` and token checks, then the body limit. `DefaultBodyLimit` only reaches extractors, so the MCP
/// service, which reads its own body, gets the same limit in its configuration.
pub fn app(state: AppState) -> Router {
    Router::new()
        .nest("/api", api::routes())
        // The MCP service is built per request: the scope the guard found (board token or one job's scoped
        // token, design 6) decides which tools it offers.
        .route(mcp::PATH, any(mcp_entry))
        .route(runner::PATH, get(runner::upgrade))
        .route("/webhooks/{forge}", post(webhooks::receive))
        .fallback(web::serve)
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(from_fn_with_state(state.clone(), auth::guard))
        .layer(from_fn(headers::security_headers))
        .with_state(state)
}

/// Answers one `/mcp` request with the service for the scope the auth guard put in the request extensions.
async fn mcp_entry(
    State(state): State<AppState>,
    Extension(scope): Extension<auth::McpScope>,
    request: Request,
) -> Response {
    mcp::entry(state, scope, MAX_BODY, request).await
}

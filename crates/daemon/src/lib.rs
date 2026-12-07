//! The harness-useful-kanban daemon: the board's server.
//!
//! [`app`] builds the router (the JSON API under `/api`, the MCP server at `/mcp`, the runner socket at `/runner` and the
//! embedded board) so tests can drive it in process;
//! [`server::serve`] binds it to a socket.

pub mod api;
pub mod auth;
pub mod cli;
pub mod config;
pub mod db;
pub mod events;
pub mod forge;
mod headers;
pub mod mcp;
pub mod model;
pub mod project;
pub mod runner;
pub mod server;
pub mod squad;
pub mod state;
pub mod store;
pub mod token;
mod validate;
mod web;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::{from_fn, from_fn_with_state};
use axum::routing::get;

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
        .route_service(
            mcp::PATH,
            mcp::service(state.store.clone(), state.project.clone(), MAX_BODY),
        )
        .route(runner::PATH, get(runner::upgrade))
        .fallback(web::serve)
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(from_fn_with_state(state.clone(), auth::guard))
        .layer(from_fn(headers::security_headers))
        .with_state(state)
}

//! The harness-useful-kanban daemon: the board's server.
//!
//! [`app`] builds the router (the JSON API under `/api` and the embedded board) so tests can drive it in process;
//! [`server::serve`] binds it to a socket.

pub mod api;
pub mod auth;
pub mod cli;
pub mod config;
pub mod db;
pub mod events;
mod headers;
pub mod model;
pub mod server;
pub mod state;
pub mod store;
pub mod token;
mod web;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::{from_fn, from_fn_with_state};

pub use state::AppState;

/// The version the binary reports (`<version>-dev` outside a release build).
pub const VERSION: &str = env!("HARNESS_KANBAN_VERSION");

/// The built board, embedded at compile time.
pub static WEB: include_dir::Dir<'static> = include_dir::include_dir!("$HARNESS_KANBAN_WEB_DIR");

/// The largest request body, in bytes.
const MAX_BODY: usize = 64 * 1024;

/// The whole daemon as one router. The layers run outermost first: the security headers (also on refusals), then the
/// `Host` and token checks, then the body limit.
pub fn app(state: AppState) -> Router {
    Router::new()
        .nest("/api", api::routes())
        .fallback(web::serve)
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(from_fn_with_state(state.clone(), auth::guard))
        .layer(from_fn(headers::security_headers))
        .with_state(state)
}

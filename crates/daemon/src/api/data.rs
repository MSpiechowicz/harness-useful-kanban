//! `GET` and `PUT /api/data`: the Settings → Data page — where the daemon keeps its files, and the activity
//! retention. Export (JSON, CSV) is not part of v0 (see docs/backlog.md, "Data").

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};

use super::ApiError;
use super::extract::ApiJson;
use crate::state::AppState;
use crate::store::{Actor, MAX_RETENTION_DAYS};
use crate::token;

/// The daemon's files as absolute paths, and the activity retention.
#[derive(Debug, Serialize)]
pub struct DataInfo {
    pub data_dir: String,
    /// The database: its file path when local, the redacted URL when a libSQL team database.
    pub database: String,
    /// The kind of database: `local` (the SQLite file) or `libsql` (a remote team database).
    pub database_kind: String,
    /// Whether the database answered a `SELECT 1` when this was built.
    pub database_reachable: bool,
    /// The daemon token, 0600 on Unix; `harness-useful-kanban token` prints it.
    pub token_file: String,
    /// The config file the daemon was started with, when there is one.
    pub config_file: Option<String>,
    /// How many days of activity are kept; null keeps the log forever.
    pub retention_days: Option<u32>,
}

impl DataInfo {
    async fn of(state: &AppState) -> Result<Self, ApiError> {
        Ok(Self {
            data_dir: state.data_dir.display().to_string(),
            database: state.database.describe(),
            database_kind: state.database.kind().to_owned(),
            database_reachable: state.store.ping().await,
            token_file: state.data_dir.join(token::FILE_NAME).display().to_string(),
            config_file: state.config_file.as_ref().map(|path| path.display().to_string()),
            retention_days: state.store.retention_days().await?,
        })
    }
}

/// The body of `PUT /api/data`: the activity retention in days; null (or left out) keeps the log forever.
#[derive(Debug, Deserialize)]
pub struct DataUpdate {
    #[serde(default)]
    pub retention_days: Option<u32>,
}

pub async fn show(State(state): State<AppState>) -> Result<Json<DataInfo>, ApiError> {
    Ok(Json(DataInfo::of(&state).await?))
}

/// `PUT /api/data`: sets the activity retention and prunes the rows past it at once. A retention of 0 or more than
/// [`MAX_RETENTION_DAYS`] days is a 400 and changes nothing.
pub async fn update(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<DataUpdate>,
) -> Result<Json<DataInfo>, ApiError> {
    if let Some(days) = body.retention_days
        && (days == 0 || days > MAX_RETENTION_DAYS)
    {
        return Err(ApiError::invalid(format!(
            "retention_days must be null or 1 to {MAX_RETENTION_DAYS} days, not {days}"
        )));
    }

    state.store.set_retention(Actor::User, body.retention_days).await?;

    Ok(Json(DataInfo::of(&state).await?))
}

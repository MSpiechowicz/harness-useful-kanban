//! `GET /api/data`: where the daemon keeps its files — the Settings → Data page. Retention and export are not
//! part of v0 (see docs/backlog.md, "Data").

use axum::Json;
use axum::extract::State;
use serde::Serialize;

use crate::server::DATABASE_FILE;
use crate::state::AppState;
use crate::token;

/// The daemon's files as absolute paths.
#[derive(Debug, Serialize)]
pub struct DataInfo {
    pub data_dir: String,
    /// The SQLite database: tickets, jobs, the squad, the append-only activity log.
    pub database: String,
    /// The daemon token, 0600 on Unix; `harness-useful-kanban token` prints it.
    pub token_file: String,
    /// The config file the daemon was started with, when there is one.
    pub config_file: Option<String>,
}

pub async fn show(State(state): State<AppState>) -> Json<DataInfo> {
    Json(DataInfo {
        data_dir: state.data_dir.display().to_string(),
        database: state.data_dir.join(DATABASE_FILE).display().to_string(),
        token_file: state.data_dir.join(token::FILE_NAME).display().to_string(),
        config_file: state.config_file.as_ref().map(|path| path.display().to_string()),
    })
}

//! `GET` and `PUT /api/project`, and `POST /api/project/import`: the repository jobs work in, where an approved
//! ticket is pushed, the declared secret references and the forge.
//!
//! The project lives in the database (migration 017); the config file's `[project]` table was imported when the
//! database was fresh, and `POST /api/project/import` re-imports it. `PUT` replaces the project and applies without
//! a restart — the daemon swaps its running copy and rebuilds the forge from it.

use axum::Json;
use axum::extract::State;
use serde::Serialize;

use super::ApiError;
use super::extract::ApiJson;
use crate::config;
use crate::project::{ForgeKind, Project, ProjectPayload};
use crate::state::AppState;
use crate::store::Actor;

/// The project as the board shows it: paths and secret references (names only, never values, design 9).
#[derive(Debug, Serialize)]
pub struct ProjectInfo {
    /// The repository jobs work in, as an absolute path; none when no `repo` is set.
    pub repo: Option<String>,
    pub base_ref: String,
    pub remote: String,
    pub base_branch: String,
    /// The secret references the project declares, names only.
    pub secrets: Vec<String>,
    /// The forge approval goes through: `plain`, `github`, `gitea` or `gitlab`.
    pub forge: String,
    /// The API forge's `owner/repo`, when the forge is not `plain`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// The forge token's secret reference, `env://NAME`; the value never leaves the daemon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// The forge API base (GitHub Enterprise, a self-hosted Gitea, a self-hosted GitLab).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    /// The logins whose PR review approves a ticket; empty means any reviewer but the bot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewers: Option<Vec<String>>,
    /// The webhook secret's reference, when the `/webhooks/<forge>` endpoint is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook_secret: Option<String>,
    /// The config file the daemon was started with, when there is one.
    pub config_file: Option<String>,
}

impl ProjectInfo {
    fn of(project: &Project, config_file: Option<&std::path::Path>) -> Self {
        let (name, config) = match &project.forge {
            ForgeKind::Plain => ("plain", None),
            ForgeKind::GitHub(config) => ("github", Some(config)),
            ForgeKind::Gitea(config) => ("gitea", Some(config)),
            ForgeKind::GitLab(config) => ("gitlab", Some(config)),
        };

        let (slug, token, api, reviewers, webhook_secret) = match config {
            None => (None, None, None, None, None),
            Some(config) => (
                Some(config.slug.clone()),
                Some(config.token.clone()),
                Some(config.api.clone()),
                Some(config.reviewers.clone()),
                config.webhook_secret.clone(),
            ),
        };

        Self {
            repo: project.repo.as_ref().map(|path| path.display().to_string()),
            base_ref: project.base_ref.clone(),
            remote: project.remote.clone(),
            base_branch: project.base_branch.clone(),
            secrets: project.secrets.clone(),
            forge: name.to_owned(),
            slug,
            token,
            api,
            reviewers,
            webhook_secret,
            config_file: config_file.map(|path| path.display().to_string()),
        }
    }
}

/// `GET /api/project`: the project as the daemon runs with it.
pub async fn show(State(state): State<AppState>) -> Result<Json<ProjectInfo>, ApiError> {
    Ok(Json(ProjectInfo::of(&state.project(), state.config_file.as_deref())))
}

/// `PUT /api/project`: replaces the whole project — every key of the body left out gets its default. An invalid
/// value (a relative `repo`, a bad `slug`, forge keys on the plain forge, …) is a 400 and changes nothing. Applies
/// without a restart: the forge is rebuilt and new jobs and merges use the new project.
pub async fn update(
    State(state): State<AppState>,
    ApiJson(payload): ApiJson<ProjectPayload>,
) -> Result<Json<ProjectInfo>, ApiError> {
    let project = state
        .replace_project(Actor::User, payload)
        .await
        .map_err(|error| match error {
            crate::store::StoreError::Conflict(message) => ApiError::invalid(message),
            other => ApiError::from(other),
        })?;

    Ok(Json(ProjectInfo::of(&project, state.config_file.as_deref())))
}

/// `POST /api/project/import`: re-reads the config file's `[project]` table into the database. No config file is a 404.
pub async fn import(State(state): State<AppState>) -> Result<Json<ProjectInfo>, ApiError> {
    let Some(path) = &state.config_file else {
        return Err(ApiError::NotFound);
    };

    let text = std::fs::read_to_string(path).map_err(|_| ApiError::NotFound)?;
    let payload = config::project_payload_from_toml(&text).map_err(|error| ApiError::invalid(error.to_string()))?;

    let project = state
        .replace_project(Actor::User, payload)
        .await
        .map_err(|error| match error {
            crate::store::StoreError::Conflict(message) => ApiError::invalid(message),
            other => ApiError::from(other),
        })?;

    Ok(Json(ProjectInfo::of(&project, state.config_file.as_deref())))
}

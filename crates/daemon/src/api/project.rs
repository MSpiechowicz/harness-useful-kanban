//! `/api/projects`: the projects of the board — the repository jobs work in (or the forge repository a runner
//! clones), where an approved ticket is pushed, the declared secret references and the forge. `GET` and `PUT
//! /api/project` and `POST /api/project/import` work on the default project (the lowest id).
//!
//! Projects live in the database (migration 022); the config file's `[project]` table was imported as the first one
//! when the database was fresh, and `POST /api/project/import` re-imports it. `PUT` replaces a project and applies
//! without a restart — the daemon swaps its running copy and rebuilds the forge from it.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::LOCATION;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use super::extract::ApiJson;
use super::{ApiError, parse_id};
use crate::config;
use crate::project::{ForgeKind, Project, ProjectPayload};
use crate::state::AppState;
use crate::store::Actor;

/// The project as the board shows it: paths and secret references (names only, never values, design 9).
#[derive(Debug, Serialize)]
pub struct ProjectInfo {
    pub id: i64,
    /// How the board shows the project; unique.
    pub name: String,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solo_approval: Option<bool>,
    /// The webhook secret's reference, when the `/webhooks/<forge>` endpoint is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook_secret: Option<String>,
    /// True for a clone project: an API forge with no `repo`, whose repository the runner clones itself.
    pub clone: bool,
    /// The config file the daemon was started with, when there is one.
    pub config_file: Option<String>,
}

impl ProjectInfo {
    pub fn of(project: &Project, config_file: Option<&std::path::Path>) -> Self {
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
            id: project.id,
            name: project.name.clone(),
            repo: project.repo.as_ref().map(|path| path.display().to_string()),
            base_ref: project.base_ref.clone(),
            remote: project.remote.clone(),
            base_branch: project.base_branch.clone(),
            secrets: project.secrets.clone(),
            forge: name.to_owned(),
            slug,
            token,
            api,
            solo_approval: (name == "github").then(|| project.forge.solo_approval()),
            reviewers,
            webhook_secret,
            clone: project.clone_spec().is_some(),
            config_file: config_file.map(|path| path.display().to_string()),
        }
    }
}

/// A refused payload is a 400 (the store reports it as a conflict); anything else is as the store says.
fn payload_error(error: crate::store::StoreError) -> ApiError {
    match error {
        crate::store::StoreError::Conflict(message) => ApiError::invalid(message),
        other => ApiError::from(other),
    }
}

/// `GET /api/projects`: every project, oldest first, as the daemon runs with them.
pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<ProjectInfo>>, ApiError> {
    let projects = state
        .projects()
        .iter()
        .map(|project| ProjectInfo::of(project, state.config_file.as_deref()))
        .collect();

    Ok(Json(projects))
}

/// `POST /api/projects`: adds a project, 201 with it. The body is the project: `name` (the folder or forge slug
/// when left out), `repo`, the forge keys. A project on the plain forge needs a `repo`; an API forge may have none —
/// the runner clones it. An invalid body, or a name another project has, is a 400 and changes nothing.
pub async fn create(
    State(state): State<AppState>,
    ApiJson(payload): ApiJson<ProjectPayload>,
) -> Result<Response, ApiError> {
    let project = state
        .create_project(Actor::User, payload)
        .await
        .map_err(payload_error)?;
    let location = format!("/api/projects/{}", project.id);
    let info = ProjectInfo::of(&project, state.config_file.as_deref());

    Ok((StatusCode::CREATED, [(LOCATION, location)], Json(info)).into_response())
}

/// The body of `POST /api/projects/detect`.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetectBody {
    pub repo: String,
}

/// `POST /api/projects/detect`: reads the local checkout at `repo` (a folder on the daemon's machine) and answers
/// what a project for it would hold — name, repo, remote, base branch and ref, forge, slug, API and token reference —
/// without storing anything. A path that is no checkout is a 400 saying why.
pub async fn detect(ApiJson(body): ApiJson<DetectBody>) -> Result<Json<crate::detect::Detected>, ApiError> {
    crate::detect::detect(&body.repo)
        .await
        .map(Json)
        .map_err(ApiError::InvalidRequest)
}

/// The body of `POST /api/projects/folders`.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoldersBody {
    #[serde(default)]
    pub path: Option<String>,
}

/// `POST /api/projects/folders`: one level of folders on the daemon's machine for the folder picker — the home
/// folder when `path` is left out. Sub-folder names only (hidden ones left out), checkouts marked; never files.
pub async fn folders(ApiJson(body): ApiJson<FoldersBody>) -> Result<Json<crate::detect::Folders>, ApiError> {
    crate::detect::folders(body.path.as_deref())
        .await
        .map(Json)
        .map_err(ApiError::InvalidRequest)
}

/// `GET /api/projects/{id}`.
pub async fn show_one(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<ProjectInfo>, ApiError> {
    let project = state.project_by_id(parse_id(&id)?).ok_or(ApiError::NotFound)?;

    Ok(Json(ProjectInfo::of(&project, state.config_file.as_deref())))
}

/// `PUT /api/projects/{id}`: replaces the whole project — every key left out gets its default, except `name`, which
/// stays. The same rules as `POST`.
pub async fn update_one(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(payload): ApiJson<ProjectPayload>,
) -> Result<Json<ProjectInfo>, ApiError> {
    let project = state
        .replace_project_by_id(Actor::User, parse_id(&id)?, payload)
        .await
        .map_err(payload_error)?;

    Ok(Json(ProjectInfo::of(&project, state.config_file.as_deref())))
}

/// `DELETE /api/projects/{id}`: 204. A project tickets belong to is a 409; an unknown id a 404.
pub async fn remove(State(state): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    state.delete_project(Actor::User, parse_id(&id)?).await?;

    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/project`: the default project as the daemon runs with it.
pub async fn show(State(state): State<AppState>) -> Result<Json<ProjectInfo>, ApiError> {
    Ok(Json(ProjectInfo::of(&state.project(), state.config_file.as_deref())))
}

/// `PUT /api/project`: replaces the whole default project — every key of the body left out gets its default. An invalid
/// value (a relative `repo`, a bad `slug`, forge keys on the plain forge, …) is a 400 and changes nothing. Applies
/// without a restart: the forge is rebuilt and new jobs and merges use the new project.
pub async fn update(
    State(state): State<AppState>,
    ApiJson(payload): ApiJson<ProjectPayload>,
) -> Result<Json<ProjectInfo>, ApiError> {
    let project = state
        .replace_project(Actor::User, payload)
        .await
        .map_err(payload_error)?;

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
        .map_err(payload_error)?;

    Ok(Json(ProjectInfo::of(&project, state.config_file.as_deref())))
}

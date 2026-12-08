//! `GET /api/project`: the `[project]` table as the daemon runs with it, read-only. The config file is the
//! source of truth for the project in v0 — it is read when the daemon starts, so the Settings → Projects page
//! shows the values and names the file to edit.

use axum::Json;
use axum::extract::State;
use serde::Serialize;

use crate::project::ForgeKind;
use crate::state::AppState;

/// The project as the board shows it: paths and secret references (names only, never values, design 9).
#[derive(Debug, Serialize)]
pub struct ProjectInfo {
    /// The repository jobs work in, as an absolute path; none when `[project] repo` is unset.
    pub repo: Option<String>,
    pub base_ref: String,
    pub remote: String,
    pub base_branch: String,
    /// The secret references the project declares, names only.
    pub secrets: Vec<String>,
    /// The forge approval goes through: `plain` or `github`.
    pub forge: String,
    /// The github forge's `owner/repo`, when `forge` is `github`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// The forge token's secret reference, `env://NAME`; the value never leaves the daemon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// The github API base (GitHub Enterprise), when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    /// The logins whose PR review approves a ticket; empty means any reviewer but the bot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewers: Option<Vec<String>>,
    /// The config file the project was read from, when there is one.
    pub config_file: Option<String>,
}

pub async fn show(State(state): State<AppState>) -> Json<ProjectInfo> {
    let project = &*state.project;

    let (name, config) = match &project.forge {
        ForgeKind::Plain => ("plain", None),
        ForgeKind::GitHub(config) => ("github", Some(config)),
        ForgeKind::Gitea(config) => ("gitea", Some(config)),
        ForgeKind::GitLab(config) => ("gitlab", Some(config)),
    };

    let (slug, token, api, reviewers) = match config {
        None => (None, None, None, None),
        Some(config) => (
            Some(config.slug.clone()),
            Some(config.token.clone()),
            Some(config.api.clone()),
            Some(config.reviewers.clone()),
        ),
    };
    let forge = name.to_owned();

    Json(ProjectInfo {
        repo: project.repo.as_ref().map(|path| path.display().to_string()),
        base_ref: project.base_ref.clone(),
        remote: project.remote.clone(),
        base_branch: project.base_branch.clone(),
        secrets: project.secrets.clone(),
        forge,
        slug,
        token,
        api,
        reviewers,
        config_file: state.config_file.as_ref().map(|path| path.display().to_string()),
    })
}

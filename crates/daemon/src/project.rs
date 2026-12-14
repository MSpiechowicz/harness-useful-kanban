//! The project: the git repository a runner makes each job's worktree in, and where the daemon pushes an approved
//! ticket's branch (the plain-git forge: no forge API, the daemon merges and pushes itself).
//!
//! The `[project]` table of the config file names the repository (an absolute path that exists on the machine the
//! runner runs on, which in v0 is this one) and the ref a job's branch starts from. Without a repository a job
//! fails when a runner takes it, with a message that says what to set. The `remote` and `base_branch` name where an
//! approved ticket is merged and pushed.
//!
//! Like the squad (migration 010), projects live in the database (migration 022 made them many): the config file's
//! `[project]` table is imported as the first project when the database is fresh, and afterwards `/api/projects`
//! (and `PUT /api/project` and `POST /api/project/import` for the default one) change them without a restart. The
//! daemon keeps the running copies in [`crate::state::AppState`] and rebuilds a forge from a project when it changes.
//!
//! Every ticket belongs to one project. A project with a local `repo` works in that checkout. An API-forge project
//! with no `repo` is a clone project: the runner clones the forge repository itself ([`Project::clone_spec`]).

use std::path::{Path, PathBuf};

use crate::db::{Connection, OptionalExtension, Row, Transaction};
use crate::model::now_millis;
use crate::params;
use harness_useful_kanban_protocol::RepoClone;
use serde::{Deserialize, Serialize};

/// The longest `base_ref`, in characters.
pub const MAX_REF_CHARS: usize = 200;

/// The ref a job's branch starts from when the config names none.
pub const DEFAULT_BASE_REF: &str = "HEAD";

/// The remote an approved ticket is pushed to when the config names none.
pub const DEFAULT_REMOTE: &str = "origin";

/// The branch on the remote an approved ticket is merged into when the config names none.
pub const DEFAULT_BASE_BRANCH: &str = "main";

/// The most secret references a project declares.
pub const MAX_SECRETS: usize = 50;

/// The longest project name, in characters.
pub const MAX_NAME_CHARS: usize = 64;

/// The name of the project a fresh database starts with when the config names no other.
pub const DEFAULT_NAME: &str = "default";

/// Why a `[project]` table is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectError {
    #[error("`project.name` must be 1 to {MAX_NAME_CHARS} characters without control characters")]
    Name,

    #[error("a project on the plain forge needs `project.repo`, the repository on this machine")]
    PlainNeedsRepo,

    #[error("`project.repo` must be an absolute path, not `{}`", path.display())]
    RepoNotAbsolute { path: PathBuf },

    #[error("`project.repo` is {}, which is not an existing folder", path.display())]
    RepoMissing { path: PathBuf },

    #[error("`project.base_ref` must be 1 to {MAX_REF_CHARS} characters without whitespace, not starting with `-`")]
    BaseRef,

    #[error("`project.remote` must be 1 to {MAX_REF_CHARS} characters without whitespace, not starting with `-`")]
    Remote,

    #[error("`project.base_branch` must be 1 to {MAX_REF_CHARS} characters without whitespace, not starting with `-`")]
    BaseBranch,

    #[error(
        "`project.secrets` must be at most {MAX_SECRETS} references, each 1 to {MAX_REF_CHARS} characters without whitespace, not starting with `-`"
    )]
    Secrets,

    #[error("`project.forge` must be `plain`, `github`, `gitea` or `gitlab`, not `{0}`")]
    Forge(String),

    #[error("`project.forge` is an API forge, so it needs `project.slug` as `owner/repo`")]
    SlugMissing,

    #[error(
        "`project.slug` must be a repository path like `owner/repo` (gitlab may nest deeper): parts of 1 to 100 characters of letters, digits and `. _ -`, not starting with `-`"
    )]
    Slug,

    #[error("an API forge needs `project.token`, a secret reference like `env://GITHUB_TOKEN`")]
    TokenMissing,

    #[error(
        "`project.token` must be a reference the daemon can take as one argument, 1 to {MAX_REF_CHARS} characters without whitespace, not starting with `-`"
    )]
    Token,

    #[error(
        "`project.webhook_secret` must be a reference the daemon can take as one argument, 1 to {MAX_REF_CHARS} characters without whitespace, not starting with `-`"
    )]
    WebhookSecret,

    #[error(
        "`project.api` must start with `http://` or `https://`, be at most {MAX_API_CHARS} characters and hold no whitespace"
    )]
    Api,

    #[error(
        "`project.forge = \"gitea\"` needs `project.api`, the API base like `https://codeberg.org/api/v1` (gitlab defaults to gitlab.com)"
    )]
    ApiMissing,

    #[error(
        "`project.reviewers` must be at most {MAX_REVIEWERS} logins of 1 to {MAX_REVIEWER_CHARS} characters without whitespace, not starting with `-`"
    )]
    Reviewers,
    #[error("Solo approval requires GitHub and an empty approvers list")]
    SoloApproval,

    #[error(
        "`project.slug`, `project.token`, `project.api`, `project.reviewers` and `project.webhook_secret` need an API `project.forge` (`github`, `gitea` or `gitlab`)"
    )]
    ForgeKeysOnPlain,
}

/// The repository jobs work in, and where approved tickets are merged and pushed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// The database id; 0 for a project that is not stored (the placeholder a bare daemon runs with, a seed).
    pub id: i64,
    /// How the board shows the project: 1 to 64 characters, unique.
    pub name: String,
    /// The repository on this machine jobs work in. None on an API-forge project: the runner clones it.
    pub repo: Option<PathBuf>,
    pub base_ref: String,
    /// The remote an approved ticket's branch is pushed to.
    pub remote: String,
    /// The branch on `remote` an approved ticket is merged into.
    pub base_branch: String,
    /// The secret references the project declares, names only (`op://…`, `vault://…#…`); values never live here.
    pub secrets: Vec<String>,
    /// The forge an approved ticket goes through: plain git (the board merge) or an API adapter.
    pub forge: ForgeKind,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            id: 0,
            name: DEFAULT_NAME.to_owned(),
            repo: None,
            base_ref: DEFAULT_BASE_REF.to_owned(),
            remote: DEFAULT_REMOTE.to_owned(),
            base_branch: DEFAULT_BASE_BRANCH.to_owned(),
            secrets: Vec::new(),
            forge: ForgeKind::Plain,
        }
    }
}

/// The columns [`Project::from_row`] reads.
const COLUMNS: &str = "id, name, repo, base_ref, remote, base_branch, secrets, forge";

impl Project {
    /// The default project: the one with the lowest id. A database without any (not seeded yet) gets the defaults.
    pub fn load(conn: &Connection) -> Result<Self, crate::db::Error> {
        Ok(Self::load_all(conn)?.into_iter().next().unwrap_or_default())
    }

    /// Every project, oldest first.
    pub fn load_all(conn: &Connection) -> Result<Vec<Self>, crate::db::Error> {
        let mut statement = conn.prepare(&format!("SELECT {COLUMNS} FROM projects ORDER BY id"))?;

        statement.query_map((), Self::from_row)?.collect::<Result<_, _>>()
    }

    /// The project with this id, when there is one.
    pub fn load_by_id(conn: &Connection, id: i64) -> Result<Option<Self>, crate::db::Error> {
        conn.query_row(&format!("SELECT {COLUMNS} FROM projects WHERE id = ?1"), [id], |row| {
            Self::from_row(row)
        })
        .optional()
    }

    fn from_row(row: &Row<'_>) -> Result<Self, crate::db::Error> {
        let json_error = |index, error: serde_json::Error| {
            crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                Box::new(error),
            ))
        };

        Ok(Project {
            id: row.get(0)?,
            name: row.get(1)?,
            repo: row.get::<Option<String>>(2)?.map(PathBuf::from),
            base_ref: row.get(3)?,
            remote: row.get(4)?,
            base_branch: row.get(5)?,
            secrets: serde_json::from_str(&row.get::<String>(6)?).map_err(|error| json_error(6, error))?,
            forge: serde_json::from_str(&row.get::<String>(7)?).map_err(|error| json_error(7, error))?,
        })
    }

    /// Adds the project as a new row (its `id` is ignored: the database picks one) and returns the id, inside the
    /// caller's transaction.
    pub(crate) fn insert(tx: &Transaction, project: &Project) -> Result<i64, crate::db::Error> {
        tx.execute(
            "INSERT INTO projects (name, repo, base_ref, remote, base_branch, secrets, forge, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                project.name,
                project.repo.as_ref().map(|path| path.display().to_string()),
                project.base_ref,
                project.remote,
                project.base_branch,
                serde_json::to_string(&project.secrets).expect("a reference list serializes"),
                serde_json::to_string(&project.forge).expect("a forge config serializes"),
                now_millis(),
            ],
        )?;

        Ok(tx.last_insert_rowid())
    }

    /// Replaces the row of `id` with the project, inside the caller's transaction.
    pub(crate) fn update(tx: &Transaction, id: i64, project: &Project) -> Result<(), crate::db::Error> {
        tx.execute(
            "UPDATE projects SET name = ?2, repo = ?3, base_ref = ?4, remote = ?5, base_branch = ?6,
               secrets = ?7, forge = ?8
             WHERE id = ?1",
            params![
                id,
                project.name,
                project.repo.as_ref().map(|path| path.display().to_string()),
                project.base_ref,
                project.remote,
                project.base_branch,
                serde_json::to_string(&project.secrets).expect("a reference list serializes"),
                serde_json::to_string(&project.forge).expect("a forge config serializes"),
            ],
        )?;

        Ok(())
    }

    /// What the runner needs to clone this project's forge repository, for a project with no local `repo`: the
    /// `https://` URL (no credentials in it), a cache key like `github.com/owner/repo`, the base branch, and the
    /// forge token's reference with the user name it goes with. None for a project with a `repo`, on the plain
    /// forge, or whose API URL has no clone URL we can derive (not `https`, or no `/api/` path).
    ///
    /// GitHub's `https://api.github.com` clones from `https://github.com/{slug}.git`; any other API URL whose path
    /// starts with `/api/` (GitHub Enterprise `/api/v3`, Gitea `/api/v1`, GitLab `/api/v4`) clones from the same
    /// host: `{scheme}://{host[:port]}/{slug}.git`. A port is written `_port` in the key, which has no `:`.
    pub fn clone_spec(&self) -> Option<RepoClone> {
        if self.repo.is_some() {
            return None;
        }

        let (config, token_user) = match &self.forge {
            ForgeKind::Plain => return None,
            ForgeKind::GitHub(config) => (config, "x-access-token"),
            ForgeKind::GitLab(config) => (config, "oauth2"),
            ForgeKind::Gitea(config) => (config, "kanban"),
        };

        let rest = config.api.strip_prefix("https://")?;
        let (authority, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, ""),
        };

        // Credentials in the URL, an IPv6 literal or an empty host cannot be cloned or cached under a plain key.
        if authority.is_empty() || authority.contains(['@', '[', ']']) {
            return None;
        }

        let authority = authority.to_ascii_lowercase();
        let github = authority == "api.github.com" && matches!(path, "" | "/");

        if !github && !path.starts_with("/api/") {
            return None;
        }

        let clone_authority = if github { "github.com" } else { authority.as_str() };
        let url = format!("https://{clone_authority}/{}.git", config.slug);
        let key = format!("{}/{}", clone_authority.replace(':', "_"), config.slug).to_ascii_lowercase();

        Some(RepoClone {
            url,
            key,
            base_branch: self.base_branch.clone(),
            token: config.token.clone(),
            token_user: token_user.to_owned(),
            push: true,
        })
    }
}

/// The forge approval goes through (design 10).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ForgeKind {
    /// No forge API: approving on the board makes the daemon merge and push itself.
    #[default]
    Plain,
    /// The GitHub API (github.com or GitHub Enterprise through `api`).
    GitHub(ApiForgeProject),
    /// The Gitea API — Forgejo and Codeberg included (through `api`, for example `https://codeberg.org/api/v1`).
    Gitea(ApiForgeProject),
    /// The GitLab API (gitlab.com or self-hosted through `api`).
    GitLab(ApiForgeProject),
}

impl ForgeKind {
    /// Existing GitHub projects without a saved choice inherit the same default as new ones.
    pub fn solo_approval(&self) -> bool {
        matches!(self, Self::GitHub(c) if c.reviewers.is_empty() && c.solo_approval.unwrap_or(true))
    }

    /// True for an API forge (github, gitea, gitlab): pull requests, a poller and webhooks.
    pub fn is_api(&self) -> bool {
        !matches!(self, ForgeKind::Plain)
    }

    /// The forge name as the API and the webhook path spell it: `plain`, `github`, `gitea` or `gitlab`.
    pub fn name(&self) -> &'static str {
        match self {
            ForgeKind::Plain => "plain",
            ForgeKind::GitHub(_) => "github",
            ForgeKind::Gitea(_) => "gitea",
            ForgeKind::GitLab(_) => "gitlab",
        }
    }

    /// The API forge's settings; none on the plain forge.
    pub fn api(&self) -> Option<&ApiForgeProject> {
        match self {
            ForgeKind::Plain => None,
            ForgeKind::GitHub(config) | ForgeKind::Gitea(config) | ForgeKind::GitLab(config) => Some(config),
        }
    }
}

/// The `[project]` settings of an API forge (GitHub, Gitea).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiForgeProject {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solo_approval: Option<bool>,
    /// The forge repository as `owner/repo`.
    pub slug: String,
    /// The secret reference the forge token is resolved from, `env://NAME`; a reference, never a value (design 9).
    pub token: String,
    /// The API base: `https://api.github.com` for GitHub unless Enterprise, the `/api/v1` URL for Gitea.
    pub api: String,
    /// The logins whose PR review approves a ticket; empty means any reviewer but the bot itself.
    pub reviewers: Vec<String>,
    /// The secret reference the webhook signature is verified against, `env://NAME`; a reference, never a value.
    /// `None` disables the `/webhooks/<forge>` endpoint and polling stays the only way to see approvals.
    pub webhook_secret: Option<String>,
}

/// The default GitHub API base.
pub const DEFAULT_GITHUB_API: &str = "https://api.github.com";

/// The default GitLab API base.
pub const DEFAULT_GITLAB_API: &str = "https://gitlab.com/api/v4";

/// The most reviewer logins in `reviewers`.
pub const MAX_REVIEWERS: usize = 32;

/// The longest reviewer login, in characters.
pub const MAX_REVIEWER_CHARS: usize = 64;

/// The longest forge API URL, in characters.
pub const MAX_API_CHARS: usize = 2_000;

/// The `[project]` table as the file writes it, and the body of `PUT /api/project`: every key optional, a key left
/// out gets its default, so the PUT replaces the whole project. [`ProjectPayload::resolve`] is the validation both
/// the file and the API get.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectPayload {
    #[serde(default)]
    solo_approval: Option<bool>,
    name: Option<String>,
    repo: Option<PathBuf>,
    base_ref: Option<String>,
    remote: Option<String>,
    base_branch: Option<String>,
    secrets: Option<Vec<String>>,
    forge: Option<String>,
    slug: Option<String>,
    token: Option<String>,
    api: Option<String>,
    reviewers: Option<Vec<String>>,
    webhook_secret: Option<String>,
}

impl ProjectPayload {
    /// True when the payload names the project; without a name an update keeps the current one.
    pub(crate) fn has_name(&self) -> bool {
        self.name.is_some()
    }

    /// Validates the payload. A project on the plain forge may have no `repo` here: that is the bare default
    /// project, which fails a job with a message that says what to set. [`ProjectPayload::resolve_listed`] is the
    /// strict form for the projects of `/api/projects`.
    pub fn resolve(self) -> Result<Project, ProjectError> {
        self.resolve_with(false)
    }

    /// As [`ProjectPayload::resolve`], and a project on the plain forge must have a `repo`: only an API forge can
    /// do without one (the runner clones it).
    pub fn resolve_listed(self) -> Result<Project, ProjectError> {
        self.resolve_with(true)
    }

    fn resolve_with(self, plain_needs_repo: bool) -> Result<Project, ProjectError> {
        if let Some(path) = &self.repo {
            if !path.is_absolute() {
                return Err(ProjectError::RepoNotAbsolute { path: path.clone() });
            }

            if !path.is_dir() {
                return Err(ProjectError::RepoMissing { path: path.clone() });
            }
        }

        let base_ref = match self.base_ref {
            None => DEFAULT_BASE_REF.to_owned(),
            Some(base_ref) if is_ref_name(&base_ref) => base_ref,
            Some(_) => return Err(ProjectError::BaseRef),
        };

        let remote = match self.remote {
            None => DEFAULT_REMOTE.to_owned(),
            Some(remote) if is_ref_name(&remote) => remote,
            Some(_) => return Err(ProjectError::Remote),
        };

        let base_branch = match self.base_branch {
            None => DEFAULT_BASE_BRANCH.to_owned(),
            Some(base_branch) if is_ref_name(&base_branch) => base_branch,
            Some(_) => return Err(ProjectError::BaseBranch),
        };

        let secrets = self.secrets.unwrap_or_default();

        if secrets.len() > MAX_SECRETS || secrets.iter().any(|name| !is_ref_name(name)) {
            return Err(ProjectError::Secrets);
        }

        let mut forge = resolve_forge(
            self.forge,
            self.slug,
            self.token,
            self.api,
            self.reviewers,
            self.webhook_secret,
        )?;

        if let Some(enabled) = self.solo_approval {
            match &mut forge {
                ForgeKind::GitHub(config) if !enabled || config.reviewers.is_empty() => {
                    config.solo_approval = Some(enabled)
                }
                _ if !enabled => {}
                _ => return Err(ProjectError::SoloApproval),
            }
        }

        if plain_needs_repo && self.repo.is_none() && forge == ForgeKind::Plain {
            return Err(ProjectError::PlainNeedsRepo);
        }

        let name = match self.name {
            None => derived_name(self.repo.as_deref(), &forge),
            Some(name) if is_project_name(name.trim()) => name.trim().to_owned(),
            Some(_) => return Err(ProjectError::Name),
        };

        Ok(Project {
            id: 0,
            name,
            repo: self.repo,
            base_ref,
            remote,
            base_branch,
            secrets,
            forge,
        })
    }
}

/// The name a project gets when none is given (the same rule migration 022 names the old project by): the forge
/// slug, else the repository's folder name, else `default`.
fn derived_name(repo: Option<&Path>, forge: &ForgeKind) -> String {
    let slug = match forge {
        ForgeKind::Plain => None,
        ForgeKind::GitHub(config) | ForgeKind::Gitea(config) | ForgeKind::GitLab(config) => Some(config.slug.as_str()),
    };
    let folder = repo.and_then(|path| path.file_name()).and_then(|name| name.to_str());
    let name = slug.or(folder).unwrap_or(DEFAULT_NAME);

    name.chars().take(MAX_NAME_CHARS).collect()
}

/// True for a project name: 1 to [`MAX_NAME_CHARS`] characters, no control characters. The caller trims.
fn is_project_name(name: &str) -> bool {
    (1..=MAX_NAME_CHARS).contains(&name.chars().count()) && !name.chars().any(char::is_control)
}

/// Resolves the forge settings: `plain` takes none of the github keys, `github` needs `slug` and `token`.
fn resolve_forge(
    forge: Option<String>,
    slug: Option<String>,
    token: Option<String>,
    api: Option<String>,
    reviewers: Option<Vec<String>>,
    webhook_secret: Option<String>,
) -> Result<ForgeKind, ProjectError> {
    let github_keys =
        slug.is_some() || token.is_some() || api.is_some() || reviewers.is_some() || webhook_secret.is_some();

    match forge.as_deref() {
        None | Some("plain") => {
            if github_keys {
                return Err(ProjectError::ForgeKeysOnPlain);
            }

            Ok(ForgeKind::Plain)
        }
        Some("github") | Some("gitea") | Some("gitlab") => {
            let slug = slug.ok_or(ProjectError::SlugMissing)?;
            // GitHub and Gitea repositories are `owner/repo`; a GitLab project path may nest deeper.
            let max_parts = if forge.as_deref() == Some("gitlab") { 5 } else { 2 };

            if !is_slug(&slug, max_parts) {
                return Err(ProjectError::Slug);
            }

            let token = token.ok_or(ProjectError::TokenMissing)?;

            if !is_ref_name(&token) {
                return Err(ProjectError::Token);
            }

            let default_api = match forge.as_deref() {
                Some("github") => Some(DEFAULT_GITHUB_API.to_owned()),
                Some("gitlab") => Some(DEFAULT_GITLAB_API.to_owned()),
                _ => None,
            };
            let api = match (api, default_api) {
                (Some(api), _) => api,
                (None, Some(default)) => default,
                (None, None) => return Err(ProjectError::ApiMissing),
            };

            if !(api.starts_with("http://") || api.starts_with("https://"))
                || api.chars().count() > MAX_API_CHARS
                || api.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(ProjectError::Api);
            }

            let reviewers = reviewers.unwrap_or_default();

            if reviewers.len() > MAX_REVIEWERS
                || reviewers
                    .iter()
                    .any(|name| !is_ref_name(name) || name.chars().count() > MAX_REVIEWER_CHARS)
            {
                return Err(ProjectError::Reviewers);
            }

            let webhook_secret = match webhook_secret {
                None => None,
                Some(reference) if is_ref_name(&reference) => Some(reference),
                Some(_) => return Err(ProjectError::WebhookSecret),
            };

            let project = ApiForgeProject {
                solo_approval: None,
                slug,
                token,
                api,
                reviewers,
                webhook_secret,
            };

            Ok(match forge.as_deref() {
                Some("gitea") => ForgeKind::Gitea(project),
                Some("gitlab") => ForgeKind::GitLab(project),
                _ => ForgeKind::GitHub(project),
            })
        }
        Some(other) => Err(ProjectError::Forge(other.to_owned())),
    }
}

/// True for a forge repository slug: 2 to `max_parts` `/`-separated parts of 1 to 100 characters of letters,
/// digits and `. _ -`, none starting with `-`, equal to `.` or holding `..` (the runner's clone key has no `..`).
fn is_slug(slug: &str, max_parts: usize) -> bool {
    let parts: Vec<&str> = slug.split('/').collect();

    (2..=max_parts).contains(&parts.len())
        && parts.iter().all(|part| {
            (1..=100).contains(&part.chars().count())
                && !part.starts_with('-')
                && *part != "."
                && !part.contains("..")
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
}

/// True for a ref a runner can pass to git as one argument: no blanks or control characters, not an option.
pub(crate) fn is_ref_name(text: &str) -> bool {
    (1..=MAX_REF_CHARS).contains(&text.chars().count())
        && !text.starts_with('-')
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api_project(kind: fn(ApiForgeProject) -> ForgeKind, slug: &str, api: &str) -> Project {
        Project {
            base_branch: "trunk".to_owned(),
            forge: kind(ApiForgeProject {
                solo_approval: None,
                slug: slug.to_owned(),
                token: "env://FORGE_TOKEN".to_owned(),
                api: api.to_owned(),
                reviewers: Vec::new(),
                webhook_secret: None,
            }),
            ..Project::default()
        }
    }

    #[test]
    fn github_dot_com_clones_from_github_dot_com_with_the_token_reference_and_user() {
        let spec = api_project(ForgeKind::GitHub, "Me/App", DEFAULT_GITHUB_API)
            .clone_spec()
            .unwrap();

        assert_eq!(spec.url, "https://github.com/Me/App.git");
        assert_eq!(spec.key, "github.com/me/app");
        assert_eq!(spec.base_branch, "trunk");
        assert_eq!(spec.token, "env://FORGE_TOKEN");
        assert_eq!(spec.token_user, "x-access-token");
        assert!(spec.push);
    }

    #[test]
    fn an_api_url_with_an_api_path_clones_from_the_same_host() {
        let ghe = api_project(ForgeKind::GitHub, "o/r", "https://ghe.example.com/api/v3")
            .clone_spec()
            .unwrap();
        assert_eq!(ghe.url, "https://ghe.example.com/o/r.git");
        assert_eq!(ghe.key, "ghe.example.com/o/r");
        assert_eq!(ghe.token_user, "x-access-token");

        let gitea = api_project(ForgeKind::Gitea, "o/r", "https://codeberg.org/api/v1")
            .clone_spec()
            .unwrap();
        assert_eq!(gitea.url, "https://codeberg.org/o/r.git");
        assert_eq!(gitea.token_user, "kanban");

        let gitlab = api_project(ForgeKind::GitLab, "group/sub/app", DEFAULT_GITLAB_API)
            .clone_spec()
            .unwrap();
        assert_eq!(gitlab.url, "https://gitlab.com/group/sub/app.git");
        assert_eq!(gitlab.key, "gitlab.com/group/sub/app");
        assert_eq!(gitlab.token_user, "oauth2");
    }

    #[test]
    fn a_port_stays_in_the_url_and_is_written_with_an_underscore_in_the_key() {
        let spec = api_project(ForgeKind::Gitea, "o/r", "https://Git.Example.com:8443/api/v1")
            .clone_spec()
            .unwrap();

        assert_eq!(spec.url, "https://git.example.com:8443/o/r.git");
        assert_eq!(spec.key, "git.example.com_8443/o/r");
    }

    #[test]
    fn no_clone_url_follows_from_http_credentials_or_an_api_url_without_an_api_path() {
        for api in [
            "http://gitea.example.com/api/v1",
            "https://user:secret@gitea.example.com/api/v1",
            "https://gitea.example.com/gitea/api/v1",
            "https://gitea.example.com",
            "https://[::1]/api/v1",
        ] {
            assert_eq!(api_project(ForgeKind::Gitea, "o/r", api).clone_spec(), None, "{api}");
        }
    }

    #[test]
    fn a_project_with_a_local_repo_or_on_the_plain_forge_is_not_a_clone_project() {
        let with_repo = Project {
            repo: Some(PathBuf::from("/work/app")),
            ..api_project(ForgeKind::GitHub, "o/r", DEFAULT_GITHUB_API)
        };

        assert_eq!(with_repo.clone_spec(), None);
        assert_eq!(Project::default().clone_spec(), None);
    }

    #[test]
    fn a_name_is_trimmed_and_defaults_to_the_slug_then_the_folder_then_default() {
        let named = ProjectPayload {
            name: Some("  Shop  ".to_owned()),
            ..ProjectPayload::default()
        };
        assert_eq!(named.resolve().unwrap().name, "Shop");

        let slugged: ProjectPayload = serde_json::from_value(serde_json::json!({
            "forge": "github", "slug": "me/app", "token": "env://T"
        }))
        .unwrap();
        assert_eq!(slugged.resolve().unwrap().name, "me/app");

        assert_eq!(ProjectPayload::default().resolve().unwrap().name, "default");

        for bad in ["", "   ", &"x".repeat(MAX_NAME_CHARS + 1), "tab\there"] {
            let payload = ProjectPayload {
                name: Some(bad.to_owned()),
                ..ProjectPayload::default()
            };

            assert_eq!(payload.resolve(), Err(ProjectError::Name), "{bad:?}");
        }
    }

    #[test]
    fn a_listed_project_on_the_plain_forge_needs_a_repo_and_an_api_forge_does_not() {
        assert_eq!(
            ProjectPayload::default().resolve_listed(),
            Err(ProjectError::PlainNeedsRepo)
        );

        let clone: ProjectPayload = serde_json::from_value(serde_json::json!({
            "forge": "github", "slug": "me/app", "token": "env://T"
        }))
        .unwrap();

        assert!(clone.resolve_listed().unwrap().clone_spec().is_some());
    }
}

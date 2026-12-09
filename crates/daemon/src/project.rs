//! The project: the git repository a runner makes each job's worktree in, and where the daemon pushes an approved
//! ticket's branch (the plain-git forge: no forge API, the daemon merges and pushes itself).
//!
//! The `[project]` table of the config file names the repository (an absolute path that exists on the machine the
//! runner runs on, which in v0 is this one) and the ref a job's branch starts from. Without a repository a job
//! fails when a runner takes it, with a message that says what to set. The `remote` and `base_branch` name where an
//! approved ticket is merged and pushed.
//!
//! Like the squad (migration 010), the project lives in the database (migration 017): the config file's `[project]`
//! table is imported when the database is fresh, and afterwards `PUT /api/project` (and `POST /api/project/import`)
//! change it without a restart. The daemon keeps the running copy in [`crate::state::AppState`] and rebuilds the
//! forge from it when it changes.

use std::path::PathBuf;

use crate::db::{Connection, OptionalExtension, Transaction};
use crate::params;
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

/// Why a `[project]` table is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectError {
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

    #[error(
        "`project.slug`, `project.token`, `project.api`, `project.reviewers` and `project.webhook_secret` need an API `project.forge` (`github`, `gitea` or `gitlab`)"
    )]
    ForgeKeysOnPlain,
}

/// The repository jobs work in, and where approved tickets are merged and pushed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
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
            repo: None,
            base_ref: DEFAULT_BASE_REF.to_owned(),
            remote: DEFAULT_REMOTE.to_owned(),
            base_branch: DEFAULT_BASE_BRANCH.to_owned(),
            secrets: Vec::new(),
            forge: ForgeKind::Plain,
        }
    }
}

impl Project {
    /// Reads the project from the database's single row; a database without one (not seeded yet) gets the defaults.
    pub fn load(conn: &Connection) -> Result<Self, crate::db::Error> {
        conn.query_row(
            "SELECT repo, base_ref, remote, base_branch, secrets, forge FROM project WHERE id = 1",
            (),
            |row| {
                Ok(Project {
                    repo: row.get::<Option<String>>(0)?.map(PathBuf::from),
                    base_ref: row.get(1)?,
                    remote: row.get(2)?,
                    base_branch: row.get(3)?,
                    secrets: serde_json::from_str(&row.get::<String>(4)?).map_err(|error| {
                        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                            4,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        ))
                    })?,
                    forge: serde_json::from_str(&row.get::<String>(5)?).map_err(|error| {
                        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                            5,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        ))
                    })?,
                })
            },
        )
        .optional()
        .map(Option::unwrap_or_default)
    }

    /// Replaces the single row, inside the caller's transaction.
    pub(crate) fn replace(tx: &Transaction, project: &Project) -> Result<(), crate::db::Error> {
        tx.execute(
            "INSERT INTO project (id, repo, base_ref, remote, base_branch, secrets, forge)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
               repo = excluded.repo, base_ref = excluded.base_ref, remote = excluded.remote,
               base_branch = excluded.base_branch, secrets = excluded.secrets, forge = excluded.forge",
            params![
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

/// The `[project]` settings of an API forge (GitHub, Gitea).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiForgeProject {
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
    pub fn resolve(self) -> Result<Project, ProjectError> {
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

        let forge = resolve_forge(
            self.forge,
            self.slug,
            self.token,
            self.api,
            self.reviewers,
            self.webhook_secret,
        )?;

        Ok(Project {
            repo: self.repo,
            base_ref,
            remote,
            base_branch,
            secrets,
            forge,
        })
    }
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
/// digits and `. _ -`, none starting with `-`.
fn is_slug(slug: &str, max_parts: usize) -> bool {
    let parts: Vec<&str> = slug.split('/').collect();

    (2..=max_parts).contains(&parts.len())
        && parts.iter().all(|part| {
            (1..=100).contains(&part.chars().count())
                && !part.starts_with('-')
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

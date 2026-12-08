//! The project: the git repository a runner makes each job's worktree in, and where the daemon pushes an approved
//! ticket's branch (the plain-git forge: no forge API, the daemon merges and pushes itself).
//!
//! The `[project]` table of the config file names the repository (an absolute path that exists on the machine the
//! runner runs on, which in v0 is this one) and the ref a job's branch starts from. Without a repository a job
//! fails when a runner takes it, with a message that says what to set. The `remote` and `base_branch` name where an
//! approved ticket is merged and pushed.

use std::path::PathBuf;

use serde::Deserialize;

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
}

/// The repository jobs work in, and where approved tickets are merged and pushed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub repo: Option<PathBuf>,
    pub base_ref: String,
    /// The remote an approved ticket's branch is pushed to.
    pub remote: String,
    /// The branch on `remote` an approved ticket is merged into.
    pub base_branch: String,
    /// The secret references the project declares, names only (`op://…`, `vault://…#…`); values never live here.
    pub secrets: Vec<String>,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            repo: None,
            base_ref: DEFAULT_BASE_REF.to_owned(),
            remote: DEFAULT_REMOTE.to_owned(),
            base_branch: DEFAULT_BASE_BRANCH.to_owned(),
            secrets: Vec::new(),
        }
    }
}

/// The `[project]` table as the file writes it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectFile {
    repo: Option<PathBuf>,
    base_ref: Option<String>,
    remote: Option<String>,
    base_branch: Option<String>,
    secrets: Option<Vec<String>>,
}

impl ProjectFile {
    pub(crate) fn resolve(self) -> Result<Project, ProjectError> {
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

        Ok(Project {
            repo: self.repo,
            base_ref,
            remote,
            base_branch,
            secrets,
        })
    }
}

/// True for a ref a runner can pass to git as one argument: no blanks or control characters, not an option.
pub(crate) fn is_ref_name(text: &str) -> bool {
    (1..=MAX_REF_CHARS).contains(&text.chars().count())
        && !text.starts_with('-')
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
}

//! The project: the git repository a runner makes each job's worktree in.
//!
//! The `[project]` table of the config file names the repository (an absolute path that exists on the machine the
//! runner runs on, which in v0 is this one) and the ref a job's branch starts from. Without a repository a job
//! fails when a runner takes it, with a message that says what to set.

use std::path::PathBuf;

use serde::Deserialize;

/// The longest `base_ref`, in characters.
pub const MAX_REF_CHARS: usize = 200;

/// The ref a job's branch starts from when the config names none.
pub const DEFAULT_BASE_REF: &str = "HEAD";

/// Why a `[project]` table is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectError {
    #[error("`project.repo` must be an absolute path, not `{}`", path.display())]
    RepoNotAbsolute { path: PathBuf },

    #[error("`project.repo` is {}, which is not an existing folder", path.display())]
    RepoMissing { path: PathBuf },

    #[error("`project.base_ref` must be 1 to {MAX_REF_CHARS} characters without whitespace, not starting with `-`")]
    BaseRef,
}

/// The repository jobs work in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub repo: Option<PathBuf>,
    pub base_ref: String,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            repo: None,
            base_ref: DEFAULT_BASE_REF.to_owned(),
        }
    }
}

/// The `[project]` table as the file writes it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectFile {
    repo: Option<PathBuf>,
    base_ref: Option<String>,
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

        Ok(Project {
            repo: self.repo,
            base_ref,
        })
    }
}

/// True for a ref a runner can pass to git as one argument: no blanks or control characters, not an option.
fn is_ref_name(text: &str) -> bool {
    (1..=MAX_REF_CHARS).contains(&text.chars().count())
        && !text.starts_with('-')
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
}

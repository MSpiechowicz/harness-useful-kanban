//! The plain-git forge (design 10): there is no forge API, so approving a ticket on the board makes the daemon merge
//! the ticket's branch into the remote's base branch and push it itself.
//!
//! The merge runs in a temporary worktree of the project repository, detached at what the remote's base branch is
//! after a fetch, so the user's own checkout is never checked out, dirtied or committed in. The branch is merged with
//! `--no-ff` and the result is pushed as `HEAD:refs/heads/<base_branch>`. Every git is killed when it takes too long,
//! and hooks and fsmonitor are switched off: this is the user's own repository, but a merge must not run anything the
//! repository asks for.
//!
//! This module also pushes a job's branch to the remote before a forge adapter opens a PR for it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::Duration;

use tokio::process::Command;
use tokio::time::timeout;

use crate::project::Project;

/// How long a git of the forge may run before it is killed.
const GIT_TIMEOUT: Duration = Duration::from_secs(30);

/// Fetching from and pushing to the remote can take a while.
const REMOTE_TIMEOUT: Duration = Duration::from_secs(120);

/// A merge on a big repository takes a while.
const MERGE_TIMEOUT: Duration = Duration::from_secs(300);

/// The identity the merge commit gets when the repository configures none.
const FALLBACK_NAME: &str = "harness-useful-kanban";
const FALLBACK_EMAIL: &str = "kanban@localhost";

/// The commit `branch` points at in `project`'s repository: the head a `task_done` without an explicit `head`
/// records. An error when there is no repository or no such branch.
pub async fn branch_head(project: &Project, branch: &str) -> Result<String, String> {
    check_name("branch", branch)?;

    let Some(repo) = project.repo.as_deref() else {
        return Err("no [project] repo is configured".to_owned());
    };

    if !repo.is_absolute() || !repo.is_dir() {
        return Err(format!(
            "the repository {} is not a folder on this machine",
            repo.display()
        ));
    }

    let work = tempfile::tempdir().map_err(|error| format!("cannot make a temporary folder: {error}"))?;
    let hooks_dir = work.path().join(".no-hooks");
    tokio::fs::create_dir(&hooks_dir)
        .await
        .map_err(|error| format!("cannot make {}: {error}", hooks_dir.display()))?;

    let git = Git {
        repo: repo.to_owned(),
        hooks_dir,
    };

    git.run(
        None,
        GIT_TIMEOUT,
        &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")],
    )
    .await?
    .ok_or_else(|| format!("branch {branch} does not exist in {}", repo.display()))
}

/// The result of a merge that was pushed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    /// The branch that was merged, like `kanban/12`.
    pub branch: String,
    /// The commit the branch pointed at before the merge.
    pub head: String,
    /// The merge commit that now heads the remote's base branch.
    pub commit: String,
}

/// Merges `branch` into the remote's `base_branch` of `project` and pushes the result, in a temporary worktree of
/// `project.repo`. Callers serialize this (the daemon holds a lock): one merge at a time. A conflict or a rejected
/// push is an `Err` that says what happened.
pub async fn merge_and_push(project: &Project, branch: &str) -> Result<Merged, String> {
    check_name("branch", branch)?;

    let Some(repo) = project.repo.as_deref() else {
        return Err("no [project] repo is configured".to_owned());
    };

    if !repo.is_absolute() || !repo.is_dir() {
        return Err(format!(
            "the repository {} is not a folder on this machine",
            repo.display()
        ));
    }

    let work = tempfile::tempdir().map_err(|error| format!("cannot make a temporary folder: {error}"))?;
    let hooks_dir = work.path().join(".no-hooks");
    tokio::fs::create_dir(&hooks_dir)
        .await
        .map_err(|error| format!("cannot make {}: {error}", hooks_dir.display()))?;

    let git = Git {
        repo: repo.to_owned(),
        hooks_dir,
    };

    // The branch must exist; its tip is what the ticket's job left.
    let head = git
        .run(
            None,
            GIT_TIMEOUT,
            &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")],
        )
        .await?
        .ok_or_else(|| format!("branch {branch} does not exist in {}", repo.display()))?;

    // Fetch the base branch from the remote, so the merge is on the latest base.
    let fetched = git
        .run(None, REMOTE_TIMEOUT, &["fetch", &project.remote, &project.base_branch])
        .await?;

    if fetched.is_none() {
        return Err(format!(
            "cannot fetch {} from the remote {}",
            project.base_branch, project.remote
        ));
    }

    // A worktree detached at FETCH_HEAD: the merge happens there, never in the user's checkout.
    let worktree = work.path().join("wt");
    let worktree_text = worktree.to_string_lossy().into_owned();

    let made = git
        .run(
            None,
            MERGE_TIMEOUT,
            &["worktree", "add", "--detach", &worktree_text, "FETCH_HEAD"],
        )
        .await?;

    if made.is_none() {
        return Err(format!(
            "cannot make a worktree at {} in {}",
            project.base_branch,
            repo.display()
        ));
    }

    // The merge commit needs an identity; use the repository's when it has one.
    let mut merge_args: Vec<String> = Vec::new();

    if git.identity().await?.is_none() {
        merge_args.push("-c".to_owned());
        merge_args.push(format!("user.name={FALLBACK_NAME}"));
        merge_args.push("-c".to_owned());
        merge_args.push(format!("user.email={FALLBACK_EMAIL}"));
    }

    merge_args.push("merge".to_owned());
    merge_args.push("--no-ff".to_owned());
    merge_args.push("--no-edit".to_owned());
    merge_args.push(branch.to_owned());

    let merge_refs: Vec<&str> = merge_args.iter().map(String::as_str).collect();

    let merged = git.run(Some(&worktree), MERGE_TIMEOUT, &merge_refs).await?;

    if merged.is_none() {
        git.remove_worktree(&worktree_text).await;

        return Err(format!(
            "merging {branch} into {} conflicted or failed; the ticket goes back to dev",
            project.base_branch
        ));
    }

    let commit = git
        .run(Some(&worktree), GIT_TIMEOUT, &["rev-parse", "HEAD"])
        .await?
        .unwrap_or_default();

    // Push the merge as the remote's base branch.
    let pushed = git
        .run(
            Some(&worktree),
            REMOTE_TIMEOUT,
            &[
                "push",
                &project.remote,
                &format!("HEAD:refs/heads/{}", project.base_branch),
            ],
        )
        .await?;

    git.remove_worktree(&worktree_text).await;

    if pushed.is_none() {
        return Err(format!(
            "the remote {} refused the push of the merge of {branch} to {} (someone may have pushed meanwhile)",
            project.remote, project.base_branch
        ));
    }

    Ok(Merged {
        branch: branch.to_owned(),
        head,
        commit,
    })
}

/// Pushes `branch` to the remote, so a forge adapter can open a PR for it. The branch is what the ticket's job
/// committed in its worktree (the worktree is gone by then, but the branch stayed in the repository).
pub async fn push_branch(project: &Project, branch: &str) -> Result<(), String> {
    check_name("branch", branch)?;

    let Some(repo) = project.repo.as_deref() else {
        return Err("no [project] repo is configured".to_owned());
    };

    if !repo.is_absolute() || !repo.is_dir() {
        return Err(format!(
            "the repository {} is not a folder on this machine",
            repo.display()
        ));
    }

    let work = tempfile::tempdir().map_err(|error| format!("cannot make a temporary folder: {error}"))?;
    let hooks_dir = work.path().join(".no-hooks");
    tokio::fs::create_dir(&hooks_dir)
        .await
        .map_err(|error| format!("cannot make {}: {error}", hooks_dir.display()))?;

    let git = Git {
        repo: repo.to_owned(),
        hooks_dir,
    };

    let pushed = git
        .run(
            None,
            REMOTE_TIMEOUT,
            &[
                "push",
                &project.remote,
                &format!("refs/heads/{branch}:refs/heads/{branch}"),
            ],
        )
        .await?;

    match pushed {
        Some(_) => Ok(()),
        None => Err(format!("the remote {} refused the push of {branch}", project.remote)),
    }
}

/// How the forge runs git: a minimal environment, no prompts, hooks and fsmonitor off, in the project repository
/// unless a directory says otherwise.
struct Git {
    repo: PathBuf,
    /// An empty folder, where git looks for hooks.
    hooks_dir: PathBuf,
}

impl Git {
    fn command(&self, dir: Option<&Path>, args: &[&str]) -> std::process::Command {
        let mut command = std::process::Command::new("git");

        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", std::env::var_os("HOME").unwrap_or_default())
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .current_dir(dir.unwrap_or(&self.repo));

        // `-c` beats every config file, and reaches the git that git itself starts.
        command
            .args(["-c", "core.fsmonitor=false", "-c"])
            .arg(with_value("core.hooksPath=", &self.hooks_dir))
            .args(args);

        command
    }

    /// Runs git, killed after `limit`. `Ok(Some(stdout))` when git succeeded, `Ok(None)` when it failed, `Err` when
    /// git could not run or was killed.
    async fn run(&self, dir: Option<&Path>, limit: Duration, args: &[&str]) -> Result<Option<String>, String> {
        let child = Command::from(self.command(dir, args)).kill_on_drop(true).output();

        let output = timeout(limit, child)
            .await
            .map_err(|_| format!("git {} took longer than {} s", args.join(" "), limit.as_secs()))?;

        let output = output.map_err(|error| format!("cannot run git: {error}"))?;

        Ok(success(&output))
    }

    /// The identity git would use in the repository, when it has one.
    async fn identity(&self) -> Result<Option<()>, String> {
        let email = self.run(None, GIT_TIMEOUT, &["config", "--get", "user.email"]).await?;
        let name = self.run(None, GIT_TIMEOUT, &["config", "--get", "user.name"]).await?;

        Ok(match (email, name) {
            (Some(email), Some(name)) if !email.is_empty() && !name.is_empty() => Some(()),
            _ => None,
        })
    }

    /// Removes the temporary worktree, best effort: a failure here must not hide the merge's result.
    async fn remove_worktree(&self, worktree: &str) {
        let _ = self
            .run(None, GIT_TIMEOUT, &["worktree", "remove", "--force", worktree])
            .await;
        let _ = self.run(None, GIT_TIMEOUT, &["worktree", "prune"]).await;
    }
}

/// `Some(stdout)` when git exited successfully, else `None`.
fn success(output: &Output) -> Option<String> {
    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        None
    }
}

fn with_value(prefix: &str, value: &Path) -> OsString {
    let mut text = OsString::from(prefix);
    text.push(value);

    text
}

/// A branch or ref the forge passes to git as one plain argument.
fn check_name(what: &str, name: &str) -> Result<(), String> {
    let bad = name.is_empty() || name.starts_with('-') || name.chars().any(|c| c.is_whitespace() || c.is_control());

    if bad {
        return Err(format!("refusing the {what} `{name}`"));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::process::Command as StdCommand;

    use tempfile::TempDir;

    use super::*;

    fn run(dir: &Path, args: &[&str]) -> String {
        let output = StdCommand::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    /// A bare remote and a repository with one commit on `main` pushed to it.
    fn repo_with_remote() -> (TempDir, TempDir) {
        let bare = TempDir::new().unwrap();
        run(bare.path(), &["init", "--quiet", "--bare", "--initial-branch=main"]);

        let repo = TempDir::new().unwrap();
        run(repo.path(), &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(repo.path().join("a.txt"), "a\n").unwrap();
        run(repo.path(), &["add", "."]);
        run(repo.path(), &["commit", "--quiet", "-m", "first"]);
        run(repo.path(), &["remote", "add", "origin", bare.path().to_str().unwrap()]);
        run(repo.path(), &["push", "--quiet", "-u", "origin", "main"]);

        (bare, repo)
    }

    fn project(repo: &Path) -> Project {
        Project {
            repo: Some(repo.to_owned()),
            base_ref: "main".to_owned(),
            remote: "origin".to_owned(),
            base_branch: "main".to_owned(),
            ..Project::default()
        }
    }

    /// A branch `kanban/1` with one commit on top of `main`, leaving the repository on `main`.
    fn branch_with_commit(repo: &Path, file: &str, content: &str, message: &str) -> String {
        run(repo, &["checkout", "--quiet", "-b", "kanban/1"]);
        std::fs::write(repo.join(file), content).unwrap();
        run(repo, &["add", "."]);
        run(repo, &["commit", "--quiet", "-m", message]);
        let head = run(repo, &["rev-parse", "HEAD"]);
        run(repo, &["checkout", "--quiet", "main"]);

        head
    }

    #[tokio::test]
    async fn a_branch_is_merged_into_the_remotes_base_branch_and_pushed_without_touching_the_local_checkout() {
        let (bare, repo) = repo_with_remote();
        let local_main = run(repo.path(), &["rev-parse", "main"]);
        let head = branch_with_commit(repo.path(), "b.txt", "b\n", "second");

        let merged = merge_and_push(&project(repo.path()), "kanban/1").await.unwrap();

        assert_eq!(merged.branch, "kanban/1");
        assert_eq!(merged.head, head);
        assert_ne!(merged.commit, head, "--no-ff makes a merge commit");

        // The remote's main has the merge and the branch's commit; the local main is untouched.
        let remote_log = run(bare.path(), &["log", "--format=%s", "main"]);
        assert!(remote_log.contains("second"), "{remote_log}");
        assert!(remote_log.contains("kanban/1"), "{remote_log}");
        assert_eq!(run(repo.path(), &["rev-parse", "main"]), local_main);
        assert!(!repo.path().join("b.txt").exists());

        // The temporary worktree is gone.
        let worktrees = run(repo.path(), &["worktree", "list", "--porcelain"]);
        assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
    }

    #[tokio::test]
    async fn the_merge_commit_uses_the_repositorys_identity_when_it_has_one() {
        let (bare, repo) = repo_with_remote();
        run(repo.path(), &["config", "user.name", "Me"]);
        run(repo.path(), &["config", "user.email", "me@example.com"]);
        branch_with_commit(repo.path(), "b.txt", "b\n", "second");

        merge_and_push(&project(repo.path()), "kanban/1").await.unwrap();

        let author = run(bare.path(), &["log", "-1", "--format=%an <%ae>", "main"]);
        assert_eq!(author, "Me <me@example.com>");
    }

    #[tokio::test]
    async fn a_conflicting_branch_is_an_error_and_the_remote_is_unchanged() {
        let (bare, repo) = repo_with_remote();

        // The remote's main moves on with a change to a.txt …
        std::fs::write(repo.path().join("a.txt"), "main changed\n").unwrap();
        run(repo.path(), &["add", "."]);
        run(repo.path(), &["commit", "--quiet", "-m", "main moves"]);
        run(repo.path(), &["push", "--quiet", "origin", "main"]);

        // … and the branch changes the same line differently.
        run(repo.path(), &["checkout", "--quiet", "-b", "kanban/1", "HEAD~1"]);
        std::fs::write(repo.path().join("a.txt"), "branch changed\n").unwrap();
        run(repo.path(), &["add", "."]);
        run(repo.path(), &["commit", "--quiet", "-m", "branch moves"]);
        run(repo.path(), &["checkout", "--quiet", "main"]);

        let remote_main = run(bare.path(), &["rev-parse", "main"]);

        let error = merge_and_push(&project(repo.path()), "kanban/1").await.unwrap_err();

        assert!(error.contains("kanban/1"), "{error}");
        assert_eq!(run(bare.path(), &["rev-parse", "main"]), remote_main);

        // The temporary worktree is gone even after a conflict.
        let worktrees = run(repo.path(), &["worktree", "list", "--porcelain"]);
        assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
    }

    #[tokio::test]
    async fn a_missing_branch_is_an_error_that_names_it() {
        let (_bare, repo) = repo_with_remote();

        let error = merge_and_push(&project(repo.path()), "kanban/9").await.unwrap_err();

        assert!(error.contains("kanban/9"), "{error}");
    }

    #[tokio::test]
    async fn a_branch_that_looks_like_an_option_is_refused() {
        let (_bare, repo) = repo_with_remote();

        let error = merge_and_push(&project(repo.path()), "--detach").await.unwrap_err();

        assert!(error.contains("refusing the branch"), "{error}");
    }

    #[tokio::test]
    async fn a_repository_without_the_remote_is_an_error() {
        let repo = TempDir::new().unwrap();
        run(repo.path(), &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(repo.path().join("a.txt"), "a\n").unwrap();
        run(repo.path(), &["add", "."]);
        run(repo.path(), &["commit", "--quiet", "-m", "first"]);
        branch_with_commit(repo.path(), "b.txt", "b\n", "second");

        let error = merge_and_push(&project(repo.path()), "kanban/1").await.unwrap_err();

        assert!(error.contains("origin"), "{error}");
    }

    #[tokio::test]
    async fn no_configured_repository_is_an_error() {
        let error = merge_and_push(&Project::default(), "kanban/1").await.unwrap_err();

        assert!(error.contains("[project] repo"), "{error}");
    }
}

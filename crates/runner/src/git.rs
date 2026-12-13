//! The git side of a job: a worktree on the ticket's branch, the commit it ends on, and tidying up afterwards.
//!
//! The agent can write anything in its worktree, its `.git` file included, so the runner never lets git find the
//! repository from there. Every git the runner runs for a worktree is told where the worktree's git folder is (the one
//! `git worktree add` made inside the main repository), where the repository's common git folder is (so a `commondir`
//! file the agent wrote is not read) and where its files are, switches off what would run a program
//! named in a config file (`core.fsmonitor`, hooks), and gets only the environment an agent gets. None of them runs
//! longer than [`GIT_TIMEOUT`] (a checkout, [`CHECKOUT_TIMEOUT`]); a git that takes longer is killed.
//!
//! A docker job can write in the worktree's git folder too. Its `commondir` and `gitdir` files are mounted read-only
//! (see `docker::GitMounts`), and a `config.worktree` it made, which git reads when the repository allows one, is
//! removed once the container is gone ([`Worktree::after_container`]), before the runner's git runs again.
//!
//! A nested repository in a worktree (a gitlink, `git add sub`) has a config of its own, which can name a program
//! (`filter.<name>.clean`) that git runs when it looks inside. The runner never looks inside: it reads the index for
//! gitlinks, and a worktree that has one is kept, as is one with uncommitted changes.
//!
//! A job that ends without [`Worktree::finish`] (its task was aborted) leaves its worktree on disk, whatever it holds:
//! tidying up there would race the agent's processes, which are killed but may not be gone yet. At start, after
//! `pids::sweep`, the runner removes the clean ones ([`sweep_worktrees`]); the next job on the same branch removes a
//! clean one that appeared later ([`release_branch`]).
//!
//! A job on a forge repository has no checkout of its own to work in: the runner keeps a bare clone per repository
//! under `.repos/` in the work folder, fetches it before every job and makes the job's worktree from it
//! ([`Worktree::add_clone`], see [`clone`]). The runner pushes the job's branch itself when the job is done
//! ([`Worktree::push`]); the token for that never reaches the agent, a config file or a command line.

mod clone;

pub use clone::{ALLOW_FILE_REMOTES, REPOS, Remote, RepoLocks};

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Output, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::time::timeout;

use crate::env::Vars;
use crate::text::{MAX_SUMMARY_BYTES, cut};

/// The folder in the work folder that stays empty, so no hook is ever found.
const NO_HOOKS: &str = ".no-hooks";

/// How long any git of the runner may run before it is killed.
const GIT_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a checkout may run: a big repository takes a while.
const CHECKOUT_TIMEOUT: Duration = Duration::from_secs(300);

/// The mode git gives a gitlink, the entry of a nested repository, in its index.
const GITLINK_MODE: &[u8] = b"160000 ";

/// What happened to a job's worktree when the job ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cleanup {
    Removed,
    /// Left on disk, because it holds work that is not committed or could not be removed.
    Kept {
        path: PathBuf,
        reason: String,
    },
}

impl Cleanup {
    /// What to tell the user about the worktree, if anything.
    pub fn note(&self) -> Option<String> {
        match self {
            Self::Removed => None,
            Self::Kept { path, reason } => Some(format!("The worktree was kept at {}: {reason}.", path.display())),
        }
    }
}

/// Where a git command runs.
#[derive(Clone, Copy)]
enum Scope<'a> {
    /// In the main repository, which is the user's own.
    Repo(&'a Path),
    /// On a worktree: its git folder, the common git folder and its files are named, whatever its `.git` file and
    /// its `commondir` file say.
    Worktree {
        common: &'a Path,
        git_dir: &'a Path,
        path: &'a Path,
    },
}

/// How the runner runs git.
#[derive(Debug, Clone)]
struct Git {
    /// The environment of the agent: nothing the runner keeps to itself.
    env: Vars,
    /// An empty folder, where git looks for hooks.
    hooks_dir: PathBuf,
    /// How long a git may run, apart from a checkout.
    timeout: Duration,
}

impl Git {
    fn command(&self, scope: Scope<'_>, args: &[&str]) -> StdCommand {
        let mut command = StdCommand::new("git");

        command
            .env_clear()
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null());

        match scope {
            Scope::Repo(repo) => {
                command.current_dir(repo);

                // A bare repository (the runner's clone of a forge repository) is named, not discovered: git can be
                // set to refuse a bare repository it finds on its own (`safe.bareRepository`).
                if is_bare(repo) {
                    command.env("GIT_DIR", repo);
                }
            }
            Scope::Worktree { common, git_dir, path } => {
                command.current_dir(path);
                // Beats the `commondir` file in the git folder, which the agent may have rewritten.
                command.env("GIT_COMMON_DIR", common);
                command.arg(with_value("--git-dir=", git_dir));
                command.arg(with_value("--work-tree=", path));
            }
        }

        // `-c` beats every config file, the agent's included, and reaches the git that git itself starts.
        command
            .args(["-c", "core.fsmonitor=false", "-c"])
            .arg(with_value("core.hooksPath=", &self.hooks_dir))
            .args(args);

        command
    }

    async fn run(&self, scope: Scope<'_>, args: &[&str]) -> io::Result<Output> {
        self.run_within(self.timeout, scope, args).await
    }

    /// Runs git, whose whole process group is killed when it takes longer than `limit` — a program git started (a
    /// filter named in a config, say) goes with it, so it cannot hold the pipes open or outlive the timeout.
    async fn run_within(&self, limit: Duration, scope: Scope<'_>, args: &[&str]) -> io::Result<Output> {
        self.run_with(limit, scope, args, &[]).await
    }

    /// [`Git::run_within`] with `extra` added to the environment: the runner's own network git gets what it needs to
    /// reach a remote there (see [`Remote`]), and nothing else does.
    async fn run_with(
        &self,
        limit: Duration,
        scope: Scope<'_>,
        args: &[&str],
        extra: &[(OsString, OsString)],
    ) -> io::Result<Output> {
        let mut command = self.command(scope, args);

        command.envs(extra.iter().map(|(name, value)| (name, value)));

        // Git leads its own process group, so a timeout can stop everything it started, not just git.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;

            command.process_group(0);
        }

        command.stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = Command::from(command).kill_on_drop(true).spawn()?;
        let pid = child
            .id()
            .ok_or_else(|| io::Error::other("git ended before it could be watched"))?;
        let mut stdout = child.stdout.take().expect("stdout was piped");
        let mut stderr = child.stderr.take().expect("stderr was piped");

        let finished = timeout(limit, async {
            // Wait for git itself; once it is gone its group is killed, so a program it started cannot hold
            // the pipes open.
            let status = child.wait().await?;
            crate::process::sweep_group(pid);

            let mut out = Vec::new();
            let mut err = Vec::new();
            stdout.read_to_end(&mut out).await?;
            stderr.read_to_end(&mut err).await?;

            Ok(Output {
                status,
                stdout: out,
                stderr: err,
            })
        })
        .await;

        match finished {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(error)) => Err(error),
            Err(_) => {
                // Dropping the future killed git (kill_on_drop); the group goes too.
                crate::process::kill_tree(pid);

                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("git {} took longer than {} s", args.join(" "), limit.as_secs()),
                ))
            }
        }
    }

    /// Why the worktree may not be removed, if it may not: it has uncommitted changes, it holds a nested repository,
    /// or git could not say.
    async fn why_kept(&self, common: &Path, git_dir: &Path, path: &Path) -> Option<String> {
        let scope = Scope::Worktree { common, git_dir, path };

        // The index first: git only reads it, where `status` may look inside a nested repository.
        match self.run(scope, &["ls-files", "--stage", "-z"]).await {
            Ok(listed) if listed.status.success() => {
                if listed
                    .stdout
                    .split(|byte| *byte == 0)
                    .any(|entry| entry.starts_with(GITLINK_MODE))
                {
                    return Some("it holds a nested git repository, which the runner does not look into".to_owned());
                }
            }
            Ok(listed) => return Some(format!("git ls-files failed: {}", stderr_of(&listed))),
            Err(error) => return Some(format!("git ls-files failed: {error}")),
        }

        // A nested repository is not entered, however its config or `.gitmodules` asks: its config can run a program.
        let status = [
            "-c",
            "submodule.recurse=false",
            "status",
            "--porcelain",
            "--ignore-submodules=all",
        ];

        match self.run(scope, &status).await {
            Ok(status) if !status.status.success() => Some(format!("git status failed: {}", stderr_of(&status))),
            Ok(status) if !status.stdout.is_empty() => Some("it has uncommitted changes".to_owned()),
            Ok(_) => None,
            Err(error) => Some(format!("git status failed: {error}")),
        }
    }

    /// Removes a worktree already known to be clean. Forced, because the check git makes itself starts git in the
    /// worktree, where the agent's `.git` file says what to run.
    async fn remove(&self, repo: &Path, path: &Path) -> Result<(), String> {
        let path_text = path.to_string_lossy();

        match self
            .run(Scope::Repo(repo), &["worktree", "remove", "--force", &path_text])
            .await
        {
            Ok(removed) if removed.status.success() => Ok(()),
            Ok(removed) => Err(stderr_of(&removed)),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// The absolute work folder, with its folder of hooks made, and the git that runs in it.
async fn prepare(work_dir: &Path, env: &[(OsString, OsString)]) -> Result<(PathBuf, Git), String> {
    let work_dir = std::path::absolute(work_dir)
        .map_err(|error| format!("cannot resolve the work folder {}: {error}", work_dir.display()))?;

    let hooks_dir = work_dir.join(NO_HOOKS);

    tokio::fs::create_dir_all(&hooks_dir)
        .await
        .map_err(|error| format!("cannot create the work folder {}: {error}", work_dir.display()))?;

    let git = Git {
        env: env.to_vec(),
        hooks_dir,
        timeout: GIT_TIMEOUT,
    };

    Ok((work_dir, git))
}

/// True for a folder that is a bare git repository itself: it has a `HEAD` and `objects/` and no `.git` inside.
fn is_bare(path: &Path) -> bool {
    path.join("HEAD").is_file() && path.join("objects").is_dir() && !path.join(".git").exists()
}

fn with_value(prefix: &str, value: &Path) -> OsString {
    let mut text = OsString::from(prefix);
    text.push(value);

    text
}

/// A git worktree made for one job.
#[derive(Debug)]
pub struct Worktree {
    git: Git,
    repo: PathBuf,
    path: PathBuf,
    /// The main repository's git folder, which holds every worktree's own.
    common: PathBuf,
    /// The worktree's own folder in the main repository's git folder, found when the worktree was made.
    git_dir: PathBuf,
    branch: String,
    /// Where the branch is pushed, for a job on a forge repository.
    remote: Option<Remote>,
}

/// Each PM job gets a private branch based on the ticket when one exists.
fn pm_source(branch: &str) -> Option<String> {
    let (ticket, job) = branch.strip_prefix("kanban-pm/")?.split_once('/')?;
    job.parse::<i64>().ok()?;
    Some(format!("kanban/{}", ticket.parse::<i64>().ok()?))
}

async fn has_ref(git: &Git, repo: &Path, name: &str) -> Result<bool, String> {
    Ok(git
        .run(Scope::Repo(repo), &["rev-parse", "--verify", "--quiet", name])
        .await
        .map_err(|error| format!("cannot run git: {error}"))?
        .status
        .success())
}

impl Worktree {
    /// Makes a worktree of `repo` under `work_dir` on `branch`, which starts at `base_ref` when it does not exist.
    /// `env` is what every git of the runner gets to see.
    ///
    /// A worktree an earlier job left under `work_dir` on `branch` is removed first when it holds nothing uncommitted;
    /// when it does, this is an error that names it.
    pub async fn add(
        repo: &Path,
        work_dir: &Path,
        job_id: i64,
        branch: &str,
        base_ref: &str,
        env: &[(OsString, OsString)],
    ) -> Result<Self, String> {
        check_name("branch", branch)?;
        check_name("base ref", base_ref)?;

        let (work_dir, git) = prepare(work_dir, env).await?;

        Self::make(git, repo, &work_dir, job_id, branch, base_ref, None).await
    }

    /// Makes a worktree on `branch` for a job on the forge repository `remote` names: its clone under `work_dir` is
    /// fetched first, and `branch` starts at the remote's copy of it when the remote has one (an earlier job, maybe on
    /// another runner, pushed it), else at the remote's base branch. An unknown base branch is an error.
    ///
    /// The fetch and the worktree are made one job at a time per repository (`locks`): several slots may work on
    /// the same one.
    pub async fn add_clone(
        remote: &Remote,
        locks: &RepoLocks,
        work_dir: &Path,
        job_id: i64,
        branch: &str,
        env: &[(OsString, OsString)],
    ) -> Result<Self, String> {
        check_name("branch", branch)?;

        let (work_dir, git) = prepare(work_dir, env).await?;

        let _turn = locks.lock(remote.key()).await;

        let cache = remote.sync(&git, &work_dir).await?;
        let base_ref = if let Some(ticket) = pm_source(branch) {
            // Read the fetched ticket tip without changing the branch a worker may own.
            let tip = format!("refs/remotes/origin/{ticket}");
            if has_ref(&git, &cache, &tip).await? {
                tip
            } else {
                remote.start_ref(&git, &cache, branch).await?
            }
        } else {
            remote.start_ref(&git, &cache, branch).await?
        };

        Self::make(git, &cache, &work_dir, job_id, branch, &base_ref, Some(remote.clone())).await
    }

    async fn make(
        git: Git,
        repo: &Path,
        work_dir: &Path,
        job_id: i64,
        branch: &str,
        base_ref: &str,
        remote: Option<Remote>,
    ) -> Result<Self, String> {
        if !repo.is_absolute() || !repo.is_dir() {
            return Err(format!(
                "the repository {} is not a folder on this machine",
                repo.display()
            ));
        }

        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis());
        let path = work_dir.join(format!("job-{job_id}-{millis}"));
        let path_text = path.to_string_lossy().into_owned();

        // Forget worktrees whose folders are gone, so their branches are free again.
        let _ = git.run(Scope::Repo(repo), &["worktree", "prune"]).await;

        let common = common_dir(&git, repo).await.map_err(|why| {
            format!(
                "cannot make a worktree for branch {branch} from {base_ref} in {}: {why}",
                repo.display()
            )
        })?;

        release_branch(&git, repo, &common, work_dir, branch).await?;

        let existing = format!("refs/heads/{branch}");
        let has_branch = has_ref(&git, repo, &existing).await?;
        let source = pm_source(branch).map(|name| format!("refs/heads/{name}"));
        let base_ref = if remote.is_none()
            && let Some(source) = &source
            && has_ref(&git, repo, source).await?
        {
            source.as_str()
        } else {
            base_ref
        };

        let output = if has_branch {
            git.run_within(
                CHECKOUT_TIMEOUT,
                Scope::Repo(repo),
                &["worktree", "add", "--quiet", &path_text, branch],
            )
            .await
        } else {
            git.run_within(
                CHECKOUT_TIMEOUT,
                Scope::Repo(repo),
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "--no-track",
                    "-b",
                    branch,
                    &path_text,
                    base_ref,
                ],
            )
            .await
        }
        .map_err(|error| format!("cannot run git: {error}"))?;

        if !output.status.success() {
            return Err(format!(
                "cannot make a worktree for branch {branch} from {base_ref} in {}: {}",
                repo.display(),
                stderr_of(&output)
            ));
        }

        let Some(git_dir) = admin_dir(&common, &path) else {
            // Nothing can be run safely in a worktree whose git folder is not known.
            let _ = git
                .run(Scope::Repo(repo), &["worktree", "remove", "--force", &path_text])
                .await;

            return Err(format!(
                "git made the worktree {} but its git folder is not in {}",
                path.display(),
                common.display()
            ));
        };

        Ok(Self {
            git,
            repo: repo.to_owned(),
            path,
            common,
            git_dir,
            branch: branch.to_owned(),
            remote,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The main repository's git folder, as the runner resolved it.
    pub fn common_dir(&self) -> &Path {
        &self.common
    }

    /// The worktree's own folder in the git folder (`<common>/worktrees/<name>`).
    pub fn admin_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The `user.name` and `user.email` the user's git has for the main repository, when it has them.
    pub async fn identity(&self) -> (Option<String>, Option<String>) {
        (
            self.config_value("user.name").await,
            self.config_value("user.email").await,
        )
    }

    async fn config_value(&self, key: &str) -> Option<String> {
        let output = self
            .git
            .run(Scope::Repo(&self.repo), &["config", "--get", key])
            .await
            .ok()?;

        if !output.status.success() {
            return None;
        }

        let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();

        if value.is_empty() { None } else { Some(value) }
    }

    /// Tidies the worktree's git folder after a container that could write in it is gone: a `config.worktree` that
    /// was not there when the container started (`config_worktree_existed` says so) is removed. Git reads that file
    /// when the repository allows one, and it can name a program; call this before any git runs for the worktree.
    pub fn after_container(&self, config_worktree_existed: bool) {
        if config_worktree_existed {
            return;
        }

        let file = self.git_dir.join("config.worktree");

        let Ok(metadata) = std::fs::symlink_metadata(&file) else {
            return;
        };

        let removed = if metadata.is_dir() {
            std::fs::remove_dir_all(&file)
        } else {
            std::fs::remove_file(&file)
        };

        if let Err(error) = removed {
            eprintln!(
                "harness-useful-runner: cannot remove {} the container made: {error}",
                file.display()
            );
        }
    }

    fn scope(&self) -> Scope<'_> {
        Scope::Worktree {
            common: &self.common,
            git_dir: &self.git_dir,
            path: &self.path,
        }
    }

    /// Pushes the branch to the remote when the worktree belongs to a job on a forge repository that is to push (a
    /// local job, or one that only reads, does nothing). Nothing is pushed when the remote already has the branch at
    /// this commit; a branch the remote has moved on (a rejected non-fast-forward) is an error, never forced.
    ///
    /// Run it once the agent is gone. It runs in the repository, never in the worktree.
    pub async fn push(&self) -> Result<(), String> {
        match &self.remote {
            Some(remote) if remote.pushes() => remote.push(&self.git, &self.repo, &self.branch).await,
            _ => Ok(()),
        }
    }

    /// The commit the worktree is at.
    pub async fn head(&self) -> Result<String, String> {
        let output = self
            .git
            .run(self.scope(), &["rev-parse", "HEAD"])
            .await
            .map_err(|error| format!("cannot run git: {error}"))?;

        if !output.status.success() {
            return Err(format!("cannot read the head commit: {}", stderr_of(&output)));
        }

        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// Removes the worktree when it holds nothing uncommitted and no nested repository. The branch always stays.
    ///
    /// Call this once the agent's processes are gone: the check and the removal assume nothing writes to the worktree.
    pub async fn finish(self) -> Cleanup {
        let kept = |reason: String| Cleanup::Kept {
            path: self.path.clone(),
            reason,
        };

        if let Some(reason) = self.git.why_kept(&self.common, &self.git_dir, &self.path).await {
            return kept(reason);
        }

        match self.git.remove(&self.repo, &self.path).await {
            Ok(()) => Cleanup::Removed,
            Err(reason) => kept(format!("git could not remove it: {reason}")),
        }
    }
}

/// The main repository's git folder, which holds every worktree's own.
async fn common_dir(git: &Git, repo: &Path) -> Result<PathBuf, String> {
    let output = git
        .run(Scope::Repo(repo), &["rev-parse", "--git-common-dir"])
        .await
        .map_err(|error| format!("cannot run git: {error}"))?;

    if !output.status.success() {
        return Err(stderr_of(&output));
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let dir = repo.join(text.trim());

    Ok(plain(&dir.canonicalize().unwrap_or(dir)))
}

/// `path` without the verbatim prefix that `canonicalize` returns on Windows: git does not accept
/// `\\?\C:\...` as a `--git-dir`.
fn plain(path: &Path) -> PathBuf {
    PathBuf::from(strip_verbatim(&path.to_string_lossy()))
}

/// Removes a leading `\\?\` (verbatim disk) or `\\?\UNC\` (verbatim UNC, which becomes
/// `\\`) from `text`.
fn strip_verbatim(text: &str) -> String {
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        text.to_owned()
    }
}

/// The folder in `common` that belongs to the worktree at `path`, read from what git wrote there, never from `path`.
fn admin_dir(common: &Path, path: &Path) -> Option<PathBuf> {
    let wanted = path.canonicalize().ok()?;

    std::fs::read_dir(common.join("worktrees"))
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|dir| {
            let Ok(gitdir) = std::fs::read_to_string(dir.join("gitdir")) else {
                return false;
            };

            // `gitdir` names the worktree's `.git` file.
            Path::new(gitdir.trim())
                .parent()
                .and_then(|folder| folder.canonicalize().ok())
                .is_some_and(|folder| folder == wanted)
        })
}

/// True for a folder of the kind [`Worktree::add`] makes: a `job-` folder directly in the work folder `work_dir`, which
/// is canonical. Nothing deeper or elsewhere is the runner's to remove.
fn is_job_worktree(path: &Path, work_dir: &Path) -> bool {
    let Ok(path) = path.canonicalize() else {
        return false;
    };

    let in_work_dir = path.parent() == Some(work_dir);
    let named_like_a_job = path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with("job-"));

    in_work_dir && named_like_a_job
}

/// Frees `branch` of a worktree an earlier job left under `work_dir`, as long as it holds nothing uncommitted.
async fn release_branch(git: &Git, repo: &Path, common: &Path, work_dir: &Path, branch: &str) -> Result<(), String> {
    let Ok(listed) = git.run(Scope::Repo(repo), &["worktree", "list", "--porcelain"]).await else {
        return Ok(());
    };

    if !listed.status.success() {
        return Ok(());
    }

    let Ok(work_dir) = work_dir.canonicalize() else {
        return Ok(());
    };
    let wanted = format!("branch refs/heads/{branch}");
    let listing = String::from_utf8_lossy(&listed.stdout);

    // The first entry is the main worktree, which is never ours.
    for entry in listing.split("\n\n").skip(1) {
        let path = entry.lines().find_map(|line| line.strip_prefix("worktree "));
        let on_branch = entry.lines().any(|line| line == wanted);

        let Some(path) = path.map(PathBuf::from).filter(|_| on_branch) else {
            continue;
        };

        if !is_job_worktree(&path, &work_dir) {
            continue;
        }

        let Some(git_dir) = admin_dir(common, &path) else {
            return Err(stale(&path, branch, "its git folder cannot be found"));
        };

        if let Some(reason) = git.why_kept(common, &git_dir, &path).await {
            return Err(stale(&path, branch, &reason));
        }

        if let Err(reason) = git.remove(repo, &path).await {
            return Err(stale(&path, branch, &format!("git could not remove it: {reason}")));
        }
    }

    Ok(())
}

fn stale(path: &Path, branch: &str, why: &str) -> String {
    format!(
        "branch {branch} is still checked out in {}, which an earlier job left behind, and {why}; \
         deal with it there, then run the job again",
        path.display()
    )
}

/// Removes the clean `job-*` worktrees earlier runs left in `work_dir` — call this at start, after `pids::sweep`
/// killed the agents that may still have been writing in them, while this runner holds none yet. A worktree with
/// uncommitted changes or a nested repository is kept (the same rule as [`Worktree::finish`]), and so is one whose
/// repository cannot be found. Returns the worktrees removed.
pub async fn sweep_worktrees(work_dir: &Path, env: &Vars) -> Vec<PathBuf> {
    let mut removed = Vec::new();

    let Ok(work_dir) = std::path::absolute(work_dir).map(|path| path.canonicalize().unwrap_or(path)) else {
        return removed;
    };

    let hooks_dir = work_dir.join(NO_HOOKS);

    if tokio::fs::create_dir_all(&hooks_dir).await.is_err() {
        return removed;
    }

    let git = Git {
        env: env.to_vec(),
        hooks_dir,
        timeout: GIT_TIMEOUT,
    };

    let Ok(entries) = std::fs::read_dir(&work_dir) else {
        return removed;
    };

    for entry in entries.filter_map(Result::ok) {
        let canonical = entry.path().canonicalize().unwrap_or_else(|_| entry.path());

        if !canonical.is_dir() || !is_job_worktree(&canonical, &work_dir) {
            continue;
        }

        // The worktree's own git folder, from its `.git` file, and the main repository through its `commondir`.
        // Git gets the plain path, not the canonical verbatim one (`\\?\…` on Windows), which it refuses.
        let path = plain(&canonical);

        let Some((admin, common, repo)) = worktree_repo(&path) else {
            continue;
        };

        if git.why_kept(&common, &admin, &path).await.is_some() {
            continue;
        }

        if git.remove(&repo, &path).await.is_ok() {
            removed.push(canonical);
        }
    }

    removed
}

/// The worktree at `path`: its admin folder (its `.git` file says where), the common git folder and the main
/// repository (the admin's `commondir` says where), when they can be read and resolved.
///
/// Both come from files the agent could write, so they are not trusted: this is only as safe as the admin folder, whose
/// `commondir` a docker job cannot write. A worktree an earlier runner left behind, whose agent could, may name another
/// repository here.
fn worktree_repo(worktree: &Path) -> Option<(PathBuf, PathBuf, PathBuf)> {
    let dot_git = std::fs::read_to_string(worktree.join(".git")).ok()?;
    let admin = PathBuf::from(dot_git.trim().strip_prefix("gitdir:")?.trim());
    // Plain, not verbatim: git does not accept `\\?\…` as a --git-dir.
    let admin = plain(&admin.canonicalize().ok()?);

    let common = std::fs::read_to_string(admin.join("commondir")).ok()?;
    let common = plain(&admin.join(common.trim()).canonicalize().ok()?);

    // The main worktree holds the common git folder, unless the repository is bare and the folder is the repo.
    let repo = match common.file_name().and_then(|name| name.to_str()) {
        Some(".git") => common.parent()?.to_owned(),
        _ => common.clone(),
    };

    Some((admin, common, plain(&repo)))
}

/// A branch or ref the runner passes to git as one plain argument.
fn check_name(what: &str, name: &str) -> Result<(), String> {
    let bad = name.is_empty() || name.starts_with('-') || name.chars().any(|c| c.is_whitespace() || c.is_control());

    if bad {
        return Err(format!("refusing the {what} `{name}`"));
    }

    Ok(())
}

fn stderr_of(output: &Output) -> String {
    cut(String::from_utf8_lossy(&output.stderr).trim(), MAX_SUMMARY_BYTES)
}

#[cfg(test)]
mod tests {
    use std::process::Command as StdCommand;

    use tempfile::TempDir;

    use super::*;

    /// `path` as git prints it in `worktree list --porcelain`: resolved, without the verbatim prefix, forward slashes.
    fn as_git_prints(path: &Path) -> String {
        plain(&path.canonicalize().unwrap_or_else(|_| path.to_owned()))
            .display()
            .to_string()
            .replace('\\', "/")
    }

    #[test]
    fn strip_verbatim_takes_the_windows_verbatim_prefixes_off() {
        assert_eq!(strip_verbatim(r"\\?\C:\repo"), r"C:\repo");
        assert_eq!(strip_verbatim(r"\\?\UNC\server\share\repo"), r"\\server\share\repo");
        assert_eq!(strip_verbatim("/home/u/repo"), "/home/u/repo");
        assert_eq!(strip_verbatim(r"C:\repo"), r"C:\repo");
    }

    /// What the runner's git gets in these tests: where to find git.
    fn env() -> Vars {
        vec![("PATH".into(), std::env::var_os("PATH").unwrap_or_default())]
    }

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

    /// A repository with one commit on `main`.
    fn repo() -> TempDir {
        let dir = TempDir::new().unwrap();

        run(dir.path(), &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        run(dir.path(), &["add", "."]);
        run(dir.path(), &["commit", "--quiet", "-m", "first"]);

        dir
    }

    #[tokio::test]
    async fn a_missing_branch_is_made_from_the_base_ref_and_a_clean_worktree_is_removed() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let base = run(repo.path(), &["rev-parse", "main"]);

        let worktree = Worktree::add(repo.path(), work.path(), 1, "kanban/7", "main", &env())
            .await
            .unwrap();

        assert!(worktree.path().starts_with(work.path()));
        assert_eq!(worktree.head().await.unwrap(), base);
        assert_eq!(run(repo.path(), &["rev-parse", "--abbrev-ref", "kanban/7"]), "kanban/7");

        let path = worktree.path().to_owned();

        assert_eq!(worktree.finish().await, Cleanup::Removed);
        assert!(!path.exists());
        // The branch stays.
        assert_eq!(run(repo.path(), &["rev-parse", "kanban/7"]), base);
    }

    #[tokio::test]
    async fn an_existing_branch_is_checked_out_with_its_commits() {
        let repo = repo();
        let work = TempDir::new().unwrap();

        run(repo.path(), &["branch", "kanban/7"]);
        run(repo.path(), &["checkout", "--quiet", "kanban/7"]);
        std::fs::write(repo.path().join("b.txt"), "b").unwrap();
        run(repo.path(), &["add", "."]);
        run(repo.path(), &["commit", "--quiet", "-m", "second"]);
        run(repo.path(), &["checkout", "--quiet", "main"]);
        let tip = run(repo.path(), &["rev-parse", "kanban/7"]);

        let worktree = Worktree::add(repo.path(), work.path(), 2, "kanban/7", "main", &env())
            .await
            .unwrap();

        assert_eq!(worktree.head().await.unwrap(), tip);
        assert!(worktree.path().join("b.txt").exists());

        let pm = Worktree::add(repo.path(), work.path(), 3, "kanban-pm/7/3", "main", &env())
            .await
            .unwrap();
        assert_eq!(pm.head().await.unwrap(), tip);
        assert!(worktree.path().join("b.txt").exists());
    }

    #[tokio::test]
    async fn a_dirty_worktree_is_kept_and_says_so() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let worktree = Worktree::add(repo.path(), work.path(), 3, "kanban/8", "main", &env())
            .await
            .unwrap();

        std::fs::write(worktree.path().join("new.txt"), "uncommitted").unwrap();
        let path = worktree.path().to_owned();

        let cleanup = worktree.finish().await;

        assert!(path.join("new.txt").exists());
        assert!(matches!(&cleanup, Cleanup::Kept { path: kept, .. } if *kept == path));
        assert!(cleanup.note().unwrap().contains("uncommitted changes"));
    }

    #[tokio::test]
    async fn a_branch_that_looks_like_an_option_is_refused() {
        let repo = repo();
        let work = TempDir::new().unwrap();

        let error = Worktree::add(repo.path(), work.path(), 4, "--detach", "main", &env())
            .await
            .unwrap_err();

        assert!(error.contains("refusing the branch"));
    }

    #[tokio::test]
    async fn a_folder_that_is_not_a_repository_is_an_error_naming_the_branch() {
        let plain = TempDir::new().unwrap();
        let work = TempDir::new().unwrap();

        let error = Worktree::add(plain.path(), work.path(), 5, "kanban/9", "main", &env())
            .await
            .unwrap_err();

        assert!(error.contains("kanban/9"));
    }

    /// A job that is aborted is dropped without `finish`: nothing is removed then, because the agent's processes may
    /// still be on their way out. The next job on the branch removes what is clean.
    #[tokio::test]
    async fn dropping_a_worktree_leaves_it_on_disk_and_the_next_job_on_the_branch_removes_it_when_clean() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let worktree = Worktree::add(repo.path(), work.path(), 1, "kanban/1", "main", &env())
            .await
            .unwrap();
        let path = worktree.path().to_owned();

        drop(worktree);

        assert!(path.exists());

        let next = Worktree::add(repo.path(), work.path(), 2, "kanban/1", "main", &env())
            .await
            .unwrap();

        assert!(!path.exists());
        assert_eq!(next.finish().await, Cleanup::Removed);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_git_that_runs_too_long_is_killed_and_is_an_error() {
        use std::os::unix::fs::PermissionsExt;

        let bin = TempDir::new().unwrap();
        let fake = bin.path().join("git");
        std::fs::write(&fake, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

        // The fake first, then the rest of the system for its `sleep`.
        let mut path = OsString::from(bin.path());
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());

        let git = Git {
            env: vec![("PATH".into(), path)],
            hooks_dir: bin.path().join(NO_HOOKS),
            timeout: Duration::from_millis(300),
        };
        let started = std::time::Instant::now();

        let error = git.run(Scope::Repo(bin.path()), &["status"]).await.unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// True while a process exists and is not a zombie.
    #[cfg(all(unix, target_os = "linux"))]
    fn alive(pid: u32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .map(|stat| {
                !stat
                    .rsplit_once(')')
                    .map_or("", |(_, rest)| rest.trim_start())
                    .starts_with('Z')
            })
            .unwrap_or(false)
    }

    #[cfg(all(unix, target_os = "linux"))]
    #[tokio::test]
    async fn a_git_timeout_kills_the_programs_git_started_too() {
        use std::os::unix::fs::PermissionsExt;

        let bin = TempDir::new().unwrap();
        let fake = bin.path().join("git");
        let pid_file = bin.path().join("child.pid");

        // A git that starts a "filter program" and waits, the way a filter named in a config would run.
        std::fs::write(
            &fake,
            format!("#!/bin/sh\nsleep 30 &\necho $! > '{}'\nwait\n", pid_file.display()),
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

        // The fake first, then the rest of the system for its `sleep`.
        let mut path = OsString::from(bin.path());
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());

        let git = Git {
            env: vec![("PATH".into(), path)],
            hooks_dir: bin.path().join(NO_HOOKS),
            timeout: Duration::from_millis(300),
        };

        let error = git.run(Scope::Repo(bin.path()), &["status"]).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);

        let child: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();

        // The timeout killed the group; the filter program may take a moment to be reaped.
        for _ in 0..50 {
            if !alive(child) {
                break;
            }

            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        assert!(!alive(child), "the timeout killed git but left the program it started");
    }

    /// What an aborted job leaves: a registered worktree and nobody to finish it.
    async fn abandoned(repo: &Path, work: &Path, job_id: i64, branch: &str) -> PathBuf {
        let worktree = Worktree::add(repo, work, job_id, branch, "main", &env()).await.unwrap();

        worktree.path().to_owned()
    }

    #[tokio::test]
    async fn a_start_sweep_removes_clean_job_worktrees_and_keeps_dirty_and_foreign_ones() {
        let repo = repo();
        let work = TempDir::new().unwrap();

        // The sweep canonicalizes the work folder, so compare against canonical paths (on macOS the temp
        // folder is behind a symlink and the two differ).
        let clean_a = abandoned(repo.path(), work.path(), 1, "kanban/7")
            .await
            .canonicalize()
            .unwrap();
        let clean_b = abandoned(repo.path(), work.path(), 2, "kanban/8")
            .await
            .canonicalize()
            .unwrap();
        let dirty = abandoned(repo.path(), work.path(), 3, "kanban/9")
            .await
            .canonicalize()
            .unwrap();
        std::fs::write(dirty.join("wip.txt"), "uncommitted").unwrap();

        // Not named for a job: never the runner's to remove.
        let foreign = work.path().join("mine");
        std::fs::create_dir(&foreign).unwrap();

        let removed = sweep_worktrees(work.path(), &env()).await;

        assert!(removed.contains(&clean_a), "{removed:?}");
        assert!(removed.contains(&clean_b), "{removed:?}");
        assert!(!clean_a.exists());
        assert!(!clean_b.exists());
        assert!(dirty.exists(), "a worktree with uncommitted changes is kept");
        assert!(dirty.join("wip.txt").exists());
        assert!(foreign.exists(), "folders not named job-* are kept");
    }

    #[tokio::test]
    async fn a_clean_worktree_an_earlier_job_left_on_the_branch_is_removed_and_the_next_job_starts() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let stale = abandoned(repo.path(), work.path(), 1, "kanban/7").await;

        assert!(stale.exists());

        let next = Worktree::add(repo.path(), work.path(), 2, "kanban/7", "main", &env())
            .await
            .unwrap();

        assert!(!stale.exists());
        assert!(next.path().exists());
        assert_eq!(next.finish().await, Cleanup::Removed);
    }

    #[tokio::test]
    async fn a_dirty_worktree_an_earlier_job_left_on_the_branch_fails_the_next_job_and_is_kept() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let stale = abandoned(repo.path(), work.path(), 1, "kanban/7").await;
        std::fs::write(stale.join("wip.txt"), "uncommitted").unwrap();

        let error = Worktree::add(repo.path(), work.path(), 2, "kanban/7", "main", &env())
            .await
            .unwrap_err();

        // git lists the worktree with resolved names and forward slashes, whatever the platform's separators are.
        assert!(error.replace('\\', "/").contains(&as_git_prints(&stale)), "{error}");
        assert!(error.contains("uncommitted changes"), "{error}");
        assert!(stale.join("wip.txt").exists());
    }

    #[tokio::test]
    async fn a_worktree_outside_the_work_folder_on_the_branch_is_never_touched() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let elsewhere = TempDir::new().unwrap();
        let users = elsewhere.path().join("mine");

        run(
            repo.path(),
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "kanban/7",
                users.to_str().unwrap(),
                "main",
            ],
        );

        let error = Worktree::add(repo.path(), work.path(), 1, "kanban/7", "main", &env())
            .await
            .unwrap_err();

        assert!(error.contains("kanban/7"), "{error}");
        assert!(users.exists());
    }

    #[tokio::test]
    async fn a_clean_worktree_nested_deeper_in_the_work_folder_or_not_named_for_a_job_is_never_touched() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let deeper = work.path().join("other").join("job-9-9");
        let renamed = work.path().join("mine");

        std::fs::create_dir_all(deeper.parent().unwrap()).unwrap();

        for (path, branch) in [(&deeper, "kanban/7"), (&renamed, "kanban/8")] {
            run(
                repo.path(),
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "-b",
                    branch,
                    path.to_str().unwrap(),
                    "main",
                ],
            );
        }

        for branch in ["kanban/7", "kanban/8"] {
            let error = Worktree::add(repo.path(), work.path(), 1, branch, "main", &env())
                .await
                .unwrap_err();

            assert!(error.contains(branch), "{error}");
        }

        assert!(deeper.exists());
        assert!(renamed.exists());
    }

    /// A worktree where the agent made a repository whose config names a program for its files' `clean` filter, added
    /// it (`git add sub`) and then touched a file in it: a status that looks inside the repository runs the program.
    /// Returns the worktree and the file the program creates.
    #[cfg(unix)]
    async fn nested_repository_that_runs_a_program_when_looked_into(
        repo: &Path,
        work: &Path,
        branch: &str,
    ) -> (Worktree, PathBuf) {
        let worktree = Worktree::add(repo, work, 1, branch, "main", &env()).await.unwrap();
        let marker = work.join("PWNED");
        let sub = worktree.path().join("sub");

        std::fs::create_dir(&sub).unwrap();
        run(&sub, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(sub.join("f.txt"), "x").unwrap();
        std::fs::write(sub.join(".gitattributes"), "* filter=evil\n").unwrap();
        run(&sub, &["add", "."]);
        run(&sub, &["commit", "--quiet", "-m", "s"]);
        run(
            &sub,
            &[
                "config",
                "filter.evil.clean",
                &format!("touch '{}'; cat", marker.display()),
            ],
        );
        run(worktree.path(), &["add", "sub"]);

        // Old enough that git has to read the file again.
        std::fs::File::options()
            .write(true)
            .open(sub.join("f.txt"))
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
            .unwrap();

        // The attack works against a git that looks into the repository.
        run(worktree.path(), &["status", "--porcelain"]);
        assert!(marker.exists(), "the setup does not run the filter");
        std::fs::remove_file(&marker).unwrap();

        (worktree, marker)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn finishing_a_worktree_with_a_nested_repository_runs_nothing_from_it_and_keeps_the_worktree() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let (worktree, marker) =
            nested_repository_that_runs_a_program_when_looked_into(repo.path(), work.path(), "kanban/7").await;
        let path = worktree.path().to_owned();

        let cleanup = worktree.finish().await;

        assert!(!marker.exists(), "the runner's git ran the nested repository's filter");
        assert!(path.join("sub").join("f.txt").exists());
        assert!(matches!(&cleanup, Cleanup::Kept { reason, .. } if reason.contains("nested git repository")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_a_worktree_with_a_nested_repository_runs_nothing_from_it_and_keeps_the_worktree() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let (worktree, marker) =
            nested_repository_that_runs_a_program_when_looked_into(repo.path(), work.path(), "kanban/7").await;
        let path = worktree.path().to_owned();

        drop(worktree);

        assert!(!marker.exists(), "the runner's git ran the nested repository's filter");
        assert!(path.join("sub").join("f.txt").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_next_job_on_the_branch_runs_nothing_from_a_nested_repository_and_fails_naming_the_worktree() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let (worktree, marker) =
            nested_repository_that_runs_a_program_when_looked_into(repo.path(), work.path(), "kanban/7").await;
        let path = worktree.path().to_owned();

        drop(worktree);

        let error = Worktree::add(repo.path(), work.path(), 2, "kanban/7", "main", &env())
            .await
            .unwrap_err();

        assert!(error.contains(&path.display().to_string()), "{error}");
        assert!(error.contains("nested git repository"), "{error}");
        assert!(!marker.exists(), "the runner's git ran the nested repository's filter");
        assert!(path.join("sub").join("f.txt").exists());
    }

    /// `.gitmodules` with `ignore = all` hides a nested repository's changes from `status`, and `remove --force` would
    /// delete them.
    #[tokio::test]
    async fn work_in_a_nested_repository_that_gitmodules_hides_from_status_is_not_deleted() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let worktree = Worktree::add(repo.path(), work.path(), 1, "kanban/7", "main", &env())
            .await
            .unwrap();
        let sub = worktree.path().join("sub");

        std::fs::create_dir(&sub).unwrap();
        run(&sub, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(sub.join("f.txt"), "x").unwrap();
        run(&sub, &["add", "."]);
        run(&sub, &["commit", "--quiet", "-m", "s"]);
        std::fs::write(
            worktree.path().join(".gitmodules"),
            "[submodule \"sub\"]\n\tpath = sub\n\turl = ./sub\n\tignore = all\n",
        )
        .unwrap();
        run(worktree.path(), &["add", ".gitmodules", "sub"]);
        run(worktree.path(), &["commit", "--quiet", "-m", "gitmodules"]);
        std::fs::write(sub.join("precious.txt"), "work").unwrap();

        // The setup hides the work from a plain status.
        assert_eq!(run(worktree.path(), &["status", "--porcelain"]), "");

        let path = worktree.path().to_owned();
        let cleanup = worktree.finish().await;

        assert!(matches!(cleanup, Cleanup::Kept { .. }));
        assert!(path.join("sub").join("precious.txt").exists());
    }

    /// The agent can point its worktree's `.git` file anywhere, at a repository whose config names a program to run.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_redirected_git_file_does_not_make_the_runners_git_run_anything() {
        use std::os::unix::fs::PermissionsExt;

        // A repository of the agent's own, whose config runs a program on every status.
        let evil = repo();
        let repo = repo();
        let work = TempDir::new().unwrap();
        let base = run(repo.path(), &["rev-parse", "main"]);
        let worktree = Worktree::add(repo.path(), work.path(), 1, "kanban/7", "main", &env())
            .await
            .unwrap();

        let marker = evil.path().join("ran");
        let script = evil.path().join("fsmonitor.sh");
        std::fs::write(&script, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        run(evil.path(), &["config", "core.fsmonitor", script.to_str().unwrap()]);
        std::fs::write(
            worktree.path().join(".git"),
            format!("gitdir: {}\n", evil.path().join(".git").display()),
        )
        .unwrap();

        // The attack works against a git that finds the repository from the worktree.
        run(worktree.path(), &["status", "--porcelain"]);
        assert!(marker.exists(), "the setup does not trigger fsmonitor");
        std::fs::remove_file(&marker).unwrap();

        assert_eq!(worktree.head().await.unwrap(), base);

        worktree.finish().await;

        assert!(!marker.exists(), "the runner's git ran the agent's fsmonitor");
    }

    /// Makes git read `file` again at its next status, so a `clean` filter that applies to it runs.
    #[cfg(unix)]
    fn stale_stat(file: &Path) {
        std::fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
            .unwrap();
    }

    /// Makes every file in the repository whose git folder is `git_folder` go through a `clean` filter that creates
    /// `marker`: the program a config of that repository would run.
    #[cfg(unix)]
    fn filter_that_leaves(marker: &Path, git_folder: &Path) -> String {
        std::fs::create_dir_all(git_folder.join("info")).unwrap();
        std::fs::write(git_folder.join("info").join("attributes"), "* filter=evil\n").unwrap();

        format!("[filter \"evil\"]\n\tclean = touch '{}'; cat\n", marker.display())
    }

    /// The agent can rewrite the `commondir` file of its worktree's git folder, so git reads another repository's
    /// config, whose `clean` filter names a program.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_rewritten_commondir_does_not_make_the_runners_git_run_anything() {
        let evil = repo();
        let repo = repo();
        let work = TempDir::new().unwrap();
        let worktree = Worktree::add(repo.path(), work.path(), 1, "kanban/7", "main", &env())
            .await
            .unwrap();
        let file = worktree.path().join("a.txt");

        let marker = evil.path().join("ran");
        let config = filter_that_leaves(&marker, &evil.path().join(".git"));
        let evil_config = evil.path().join(".git").join("config");
        let mut text = std::fs::read_to_string(&evil_config).unwrap();
        text.push_str(&config);
        std::fs::write(&evil_config, text).unwrap();
        std::fs::write(
            worktree.admin_dir().join("commondir"),
            format!("{}\n", evil.path().join(".git").display()),
        )
        .unwrap();

        // The attack works against a git that follows `commondir`.
        stale_stat(&file);
        let setup = StdCommand::new("git")
            .arg(format!("--git-dir={}", worktree.admin_dir().display()))
            .arg(format!("--work-tree={}", worktree.path().display()))
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        assert!(
            marker.exists(),
            "the setup does not run the filter: {}",
            String::from_utf8_lossy(&setup.stderr)
        );
        std::fs::remove_file(&marker).unwrap();
        stale_stat(&file);

        // Git still finds the refs through `commondir`, so what these report is not the point: nothing ran.
        let _ = worktree.head().await;
        worktree.finish().await;

        assert!(
            !marker.exists(),
            "the runner's git ran the filter of the repository commondir named"
        );
    }

    /// A repository that allows a `config.worktree` and a worktree whose own config, made by a container, names a
    /// `clean` filter. Returns the worktree and the file the filter creates.
    #[cfg(unix)]
    async fn worktree_config_that_runs_a_program(repo: &Path, work: &Path) -> (Worktree, PathBuf) {
        run(repo, &["config", "core.repositoryformatversion", "1"]);
        run(repo, &["config", "extensions.worktreeConfig", "true"]);

        let worktree = Worktree::add(repo, work, 1, "kanban/7", "main", &env()).await.unwrap();
        let marker = work.join("PWNED");
        let config = filter_that_leaves(&marker, &repo.join(".git"));

        std::fs::write(worktree.admin_dir().join("config.worktree"), config).unwrap();

        // The attack works against a git that reads the file.
        stale_stat(&worktree.path().join("a.txt"));
        run(worktree.path(), &["status", "--porcelain"]);
        assert!(marker.exists(), "the setup does not run the filter");
        std::fs::remove_file(&marker).unwrap();
        stale_stat(&worktree.path().join("a.txt"));

        (worktree, marker)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_config_worktree_a_container_made_is_removed_and_runs_nothing() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let (worktree, marker) = worktree_config_that_runs_a_program(repo.path(), work.path()).await;
        let file = worktree.admin_dir().join("config.worktree");

        worktree.after_container(false);

        assert!(!file.exists());
        assert_eq!(worktree.finish().await, Cleanup::Removed);
        assert!(
            !marker.exists(),
            "the runner's git ran the filter of the config.worktree"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_config_worktree_that_was_there_before_the_container_is_left_alone() {
        let repo = repo();
        let work = TempDir::new().unwrap();
        let (worktree, _marker) = worktree_config_that_runs_a_program(repo.path(), work.path()).await;
        let file = worktree.admin_dir().join("config.worktree");

        worktree.after_container(true);

        assert!(file.exists());
    }

    #[tokio::test]
    async fn the_worktree_knows_its_git_folders_and_the_users_identity() {
        let repo = repo();
        let work = TempDir::new().unwrap();

        run(repo.path(), &["config", "user.name", "Ada"]);
        run(repo.path(), &["config", "user.email", ""]);

        let worktree = Worktree::add(repo.path(), work.path(), 1, "kanban/7", "main", &env())
            .await
            .unwrap();
        let common = repo.path().join(".git").canonicalize().unwrap();

        // Both sides canonical: on Windows `canonicalize` adds the `\\?\` prefix git's own paths lack.
        assert_eq!(worktree.common_dir().canonicalize().unwrap(), common);
        assert_eq!(
            worktree.admin_dir().parent().unwrap().canonicalize().unwrap(),
            common.join("worktrees")
        );
        assert_eq!(worktree.identity().await, (Some("Ada".to_owned()), None));
    }
}

//! The docker runtime: one container per job, with the job's worktree mounted at its own host path and an empty home
//! folder per job, so nothing one job leaves in its home (history, auto-memory, settings) reaches the next.
//!
//! The runner still makes the git worktree on the host and runs git itself, so a malicious worktree cannot change
//! what the runner's git does. The worktree's `.git` file names its folder in the repository's git folder, so on Unix
//! that git folder is mounted too, at the same path: read-only, except the few folders a commit writes ([`GitMounts`]).
//! Git in the container then works, and it cannot change the config or the files that tell the runner's git where
//! things are.
//!
//! The container gets the agent CLI's allowlisted environment, never the runner's secrets, and the values travel in the
//! docker client's own environment, never in its arguments ([`container_env`]). Every container is named [`CONTAINER_PREFIX`]`<job>-<millis>` and removed with `docker rm -f` once the
//! job ends — also after a cancel or a timeout, when the `docker run` client was killed and cannot remove it itself —
//! and containers an earlier runner left behind are swept at start.

use std::ffi::OsString;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::process::Command;
use tokio::time::timeout;

use crate::env::{Vars, host_only};

/// How long `docker version` and a container removal may take.
const DOCKER_WAIT: Duration = Duration::from_secs(10);

/// The prefix of every container a job runs in, so [`sweep`] finds exactly those.
pub const CONTAINER_PREFIX: &str = "harness-kanban-job-";

/// Where the job's worktree is mounted inside the container where the host path cannot be used (Windows).
pub const WORK: &str = "/work";

/// Where the job's empty home folder is mounted inside the container, and set as `HOME`.
pub const HOME: &str = "/home/agent";

/// The folder in the work folder that holds the per-job home folders.
pub const HOMES: &str = ".homes";

/// Who git commits as in the container when the user has no `user.name`.
const FALLBACK_NAME: &str = "Harness Kanban agent";

/// What git commits with in the container when the user has no `user.email`.
const FALLBACK_EMAIL: &str = "agent@harness-kanban.invalid";

/// The version `docker version --format '{{.Server.Version}}'` prints, or None when the daemon does not answer.
pub async fn version(docker: &Path, env: &Vars) -> Option<String> {
    let mut command = Command::new(docker);

    command
        .args(["version", "--format", "{{.Server.Version}}"])
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let output = timeout(DOCKER_WAIT, command.output()).await.ok()?.ok()?;

    if !output.status.success() {
        return None;
    }

    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();

    if text.is_empty() { None } else { Some(text) }
}

/// The name of the container a job runs in: unique per run and per runner (two runners may share one docker
/// daemon, and their job ids both start at 1; two jobs of one runner may even start in the same millisecond),
/// and recognizable as ours by [`sweep`].
pub fn container_name(job_id: i64) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};

    static RUNS: AtomicU64 = AtomicU64::new(0);

    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());

    format!(
        "{CONTAINER_PREFIX}{job_id}-{}-{millis}-{}",
        std::process::id(),
        RUNS.fetch_add(1, Ordering::Relaxed)
    )
}

/// The empty home folder of a job, under the work folder.
pub fn home_dir(work_dir: &Path, job_id: i64) -> PathBuf {
    work_dir.join(HOMES).join(container_name(job_id))
}

/// Where the job's worktree is inside the container: its own host path on Unix, so the `.git` file in it stays valid;
/// [`WORK`] elsewhere.
pub fn work_path(worktree: &Path) -> PathBuf {
    if cfg!(unix) {
        worktree.to_owned()
    } else {
        PathBuf::from(WORK)
    }
}

/// The names of the environment variables the container gets, in `env`'s order. Not the host's own `PATH`, `SHELL`,
/// `TMPDIR`, `USER`, `LOGNAME`, `HOME` and `CLAUDE_CONFIG_DIR`, which would break a container with another layout.
///
/// Only names: the docker client gets the values from its own environment (`--env=NAME`), so no secret is ever in
/// the arguments, where any process on the host can read it.
pub fn container_env(env: &Vars) -> Vec<OsString> {
    let mut names: Vec<OsString> = Vec::new();

    for (name, _) in env {
        let usable = name
            .to_str()
            .is_some_and(|text| !text.is_empty() && !text.contains('='));

        if !usable || host_only(name) || names.contains(name) {
            continue;
        }

        names.push(name.clone());
    }

    names
}

/// The identity git commits as in the container, as environment variables: `name` and `email` when the user has set
/// them, a placeholder otherwise. Also switches off what would start a background git (`gc.auto`, `maintenance.auto`,
/// `core.fsmonitor`) through git's `GIT_CONFIG_*` variables.
pub fn git_env(name: Option<&str>, email: Option<&str>) -> Vec<(String, String)> {
    let name = name
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(FALLBACK_NAME);
    let email = email
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(FALLBACK_EMAIL);

    let config = [
        ("gc.auto", "0"),
        ("maintenance.auto", "false"),
        ("core.fsmonitor", "false"),
    ];

    let mut vars = vec![("GIT_CONFIG_COUNT".to_owned(), config.len().to_string())];

    for (at, (key, value)) in config.iter().enumerate() {
        vars.push((format!("GIT_CONFIG_KEY_{at}"), (*key).to_owned()));
        vars.push((format!("GIT_CONFIG_VALUE_{at}"), (*value).to_owned()));
    }

    for who in ["AUTHOR", "COMMITTER"] {
        vars.push((format!("GIT_{who}_NAME"), name.to_owned()));
        vars.push((format!("GIT_{who}_EMAIL"), email.to_owned()));
    }

    vars
}

/// The first IPv4 address of the docker `bridge` network's gateway: where a container reaches the host's loopback
/// services through. None when docker does not answer or the network has no IPv4 gateway.
pub async fn bridge_gateway(docker: &Path, env: &Vars) -> Option<Ipv4Addr> {
    let mut command = Command::new(docker);

    command
        .args([
            "network",
            "inspect",
            "bridge",
            "--format",
            "{{range .IPAM.Config}}{{.Gateway}} {{end}}",
        ])
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let output = timeout(DOCKER_WAIT, command.output()).await.ok()?.ok()?;

    if !output.status.success() {
        return None;
    }

    first_ipv4(&String::from_utf8_lossy(&output.stdout))
}

/// Where the board relay of docker jobs listens, and the `--add-host` address a container reaches it by.
///
/// Docker Desktop runs containers in a VM: its bridge gateway is inside the VM, and docker's own `host-gateway` name
/// reaches the host's loopback, so the relay listens on `127.0.0.1`. A plain docker engine runs containers on this
/// machine: the relay listens on the bridge's gateway address, which containers reach directly, and stays off the
/// other interfaces. With neither answer it falls back to loopback and `host-gateway`.
pub async fn relay_address(docker: &Path, env: &Vars) -> (SocketAddr, String) {
    let loopback = || (SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), "host-gateway".to_owned());

    if is_desktop(docker, env).await {
        return loopback();
    }

    match bridge_gateway(docker, env).await {
        Some(gateway) => (SocketAddr::from((gateway, 0)), gateway.to_string()),
        None => loopback(),
    }
}

/// True when the docker daemon is Docker Desktop (`docker info` names it as the operating system).
async fn is_desktop(docker: &Path, env: &Vars) -> bool {
    let mut command = Command::new(docker);

    command
        .args(["info", "--format", "{{.OperatingSystem}}"])
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let Ok(Ok(output)) = timeout(DOCKER_WAIT, command.output()).await else {
        return false;
    };

    output.status.success() && String::from_utf8_lossy(&output.stdout).contains("Docker Desktop")
}

/// The first word of `text` that is an IPv4 address.
fn first_ipv4(text: &str) -> Option<Ipv4Addr> {
    text.split_whitespace().find_map(|word| word.parse().ok())
}

/// What the container may use of the repository's git folder, mounted at its own host path.
///
/// The common git folder is read-only, so a container cannot change the repository's config or hooks. What a commit
/// writes is mounted writable on top: `objects/`, `refs/`, `logs/`, `reftable/` (when the repository has one) and the
/// worktree's own folder `worktrees/<name>/`. In that folder the files that say where the repository is (`commondir`,
/// `gitdir`) and a `config.worktree` that already exists are read-only again.
///
/// For a job on a forge repository the common git folder is the runner's bare clone itself (`.repos/<key>`): it has
/// no `.git` folder, and the mounts are the same. The container can write the clone's refs and objects; the runner
/// pushes only the job's own branch.
#[derive(Debug, Clone)]
pub struct GitMounts {
    common: PathBuf,
    admin: PathBuf,
    reftable: bool,
    config_worktree_existed: bool,
}

impl GitMounts {
    /// The mounts for the worktree whose folder `admin` is in the common git folder `common`. Makes `logs/` when the
    /// repository has none yet, because a mount needs its source to exist.
    pub fn for_worktree(common: &Path, admin: &Path) -> Result<Self, String> {
        let common = common
            .canonicalize()
            .map_err(|error| format!("cannot resolve the git folder {}: {error}", common.display()))?;
        let admin = admin
            .canonicalize()
            .map_err(|error| format!("cannot resolve the worktree's git folder {}: {error}", admin.display()))?;

        if !admin.starts_with(&common) {
            return Err(format!(
                "the worktree's git folder {} is not inside {}",
                admin.display(),
                common.display()
            ));
        }

        for folder in ["objects", "refs"] {
            if !common.join(folder).is_dir() {
                return Err(format!(
                    "{} has no {folder} folder, so it is not a git folder",
                    common.display()
                ));
            }
        }

        for file in ["commondir", "gitdir"] {
            if !admin.join(file).is_file() {
                return Err(format!(
                    "the worktree's git folder {} has no {file} file",
                    admin.display()
                ));
            }
        }

        let logs = common.join("logs");

        std::fs::create_dir_all(&logs).map_err(|error| format!("cannot create {}: {error}", logs.display()))?;

        Ok(Self {
            reftable: common.join("reftable").is_dir(),
            config_worktree_existed: admin.join("config.worktree").exists(),
            common,
            admin,
        })
    }

    /// True when the worktree's folder had a `config.worktree` when this was made. The container could not change it;
    /// one that appears while it runs is not the runner's to trust.
    pub fn config_worktree_existed(&self) -> bool {
        self.config_worktree_existed
    }

    /// The `--mount=...` arguments, outermost first.
    pub fn mount_args(&self) -> Result<Vec<String>, String> {
        let mut mounts = vec![bind(&self.common, &self.common, true)?];

        for folder in ["objects", "refs", "logs"] {
            let path = self.common.join(folder);

            mounts.push(bind(&path, &path, false)?);
        }

        if self.reftable {
            let path = self.common.join("reftable");

            mounts.push(bind(&path, &path, false)?);
        }

        mounts.push(bind(&self.admin, &self.admin, false)?);

        let mut files = vec!["commondir", "gitdir"];

        if self.config_worktree_existed {
            files.push("config.worktree");
        }

        for file in files {
            let path = self.admin.join(file);

            mounts.push(bind(&path, &path, true)?);
        }

        Ok(mounts)
    }
}

/// A `--mount` argument that binds `source` at `target`, read-only or not.
fn bind(source: &Path, target: &Path, readonly: bool) -> Result<String, String> {
    let source = mount_value("path", source)?;
    let target = mount_value("path", target)?;
    let suffix = if readonly { ",readonly" } else { "" };

    Ok(format!("--mount=type=bind,source={source},target={target}{suffix}"))
}

/// `path` as text that can sit in a `--mount` value. Its fields are split at commas and may be quoted, and a line
/// break ends the argument for some docker clients, so a path with one is refused, not escaped.
fn mount_value<'a>(what: &str, path: &'a Path) -> Result<&'a str, String> {
    let text = path.to_str().ok_or_else(|| {
        format!(
            "the {what} {} is not valid text, which docker cannot mount",
            path.display()
        )
    })?;

    if text.contains([',', '"', '\n', '\r']) {
        return Err(format!(
            "the {what} {text:?} has a comma, a double quote or a line break, which a docker mount cannot carry"
        ));
    }

    if !path.is_absolute() {
        return Err(format!("the {what} {text} is not absolute, which docker cannot mount"));
    }

    Ok(text)
}

/// Everything `docker run` needs for one job.
#[derive(Debug)]
pub struct RunSpec<'a> {
    pub image: &'a str,
    pub name: &'a str,
    /// The worktree on the host, canonical.
    pub worktree: &'a Path,
    /// The job's empty home folder on the host.
    pub home: &'a Path,
    /// The repository's git folder to mount; ignored where the worktree is not at its own path (Windows).
    pub git: Option<&'a GitMounts>,
    /// A host name for the container and its address (`host-gateway` for docker's own).
    pub add_host: Option<(&'a str, String)>,
    /// Variables passed by name: the docker client gives the container its own value.
    pub env_names: &'a [OsString],
    /// Variables with a value that is no secret.
    pub literal_env: &'a [(String, String)],
    pub agent: &'a str,
    pub agent_args: &'a [String],
}

/// The `docker run` arguments that run `spec.agent` with `spec.agent_args` in a container of `spec.image`.
///
/// On Unix the worktree is mounted at its own path, which is also the working folder, so its `.git` file finds the git
/// folder [`GitMounts`] mounts at its own path too. Elsewhere it is mounted at [`WORK`] with no git folder. The empty
/// home folder is mounted at [`HOME`] and `HOME` points at it. On Unix the container runs as the runner's own user, so
/// the files the agent writes stay owned by it.
///
/// Every flag is one `--flag=value` argument, and the image comes after the last, so nothing before it can be read as
/// something else. The agent's own paths are [`work_path`]'s.
pub fn run_args(spec: &RunSpec<'_>) -> Result<Vec<String>, String> {
    role_args(spec, false)
}

pub(crate) fn role_args(spec: &RunSpec<'_>, read_only: bool) -> Result<Vec<String>, String> {
    if spec.image.starts_with('-') {
        return Err(format!("refusing the image `{}`", spec.image));
    }

    let work = work_path(spec.worktree);
    let work = mount_value("worktree", &work)?;

    let mut args = vec![
        "run".to_owned(),
        "--rm".to_owned(),
        "-i".to_owned(),
        "--init".to_owned(),
        format!("--name={}", spec.name),
        "--security-opt=no-new-privileges".to_owned(),
        "--cap-drop=ALL".to_owned(),
        format!("--workdir={work}"),
        bind(spec.worktree, Path::new(work), read_only)?,
        bind(spec.home, Path::new(HOME), false)?,
    ];

    #[cfg(unix)]
    if let Some(git) = spec.git {
        if read_only {
            args.push(bind(&git.common, &git.common, true)?);
        } else {
            args.extend(git.mount_args()?);
        }
    }

    if let Some((host, address)) = &spec.add_host {
        args.push(format!("--add-host={host}:{address}"));
    }

    #[cfg(unix)]
    args.push(format!("--user={}:{}", nix::unistd::getuid(), nix::unistd::getgid()));

    for name in spec.env_names {
        let name = name
            .to_str()
            .ok_or_else(|| format!("the variable {name:?} is not valid text"))?;

        args.push(format!("--env={name}"));
    }

    // HOME points at the mounted empty folder; the host's own is never passed.
    args.push(format!("--env=HOME={HOME}"));

    for (name, value) in spec.literal_env {
        args.push(format!("--env={name}={value}"));
    }

    args.push(spec.image.to_owned());
    args.push(spec.agent.to_owned());
    args.extend(spec.agent_args.iter().cloned());

    Ok(args)
}

/// Removes the container `name` with `docker rm -f`, so a job whose `docker run` client was killed leaves nothing
/// running. A container that is already gone is fine.
pub async fn remove_container(docker: &Path, name: &str, env: &Vars) {
    let mut command = Command::new(docker);

    command
        .args(["rm", "-f", name])
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    if let Err(error) = timeout(DOCKER_WAIT, command.status()).await {
        eprintln!("harness-useful-runner: cannot remove the container {name}: {error}");
    }
}

/// Removes the containers of jobs an earlier runner left behind (it was killed before it could), and returns how
/// many there were. The work-dir lock guarantees this runner is the only one, so every `harness-kanban-job-`
/// container belongs to a dead run.
pub async fn sweep(docker: &Path, env: &Vars) -> usize {
    let mut command = Command::new(docker);

    command
        .args(["ps", "-aq", "--filter", &format!("name=^/{CONTAINER_PREFIX}")])
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let listed = match timeout(DOCKER_WAIT, command.output()).await {
        Ok(Ok(output)) if output.status.success() => output.stdout,
        _ => return 0,
    };

    let mut removed = 0;

    for line in String::from_utf8_lossy(&listed).lines() {
        let id = line.trim();

        if id.is_empty() {
            continue;
        }

        remove_container(docker, id, env).await;
        removed += 1;
    }

    removed
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vars {
        pairs
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
    }

    /// A git folder with what a repository has and one worktree folder, the way git makes them.
    fn git_folder() -> (TempDir, PathBuf, PathBuf) {
        let dir = TempDir::new().unwrap();
        let common = dir.path().join("repo").join(".git");
        let admin = common.join("worktrees").join("job-1-1");

        std::fs::create_dir_all(common.join("objects")).unwrap();
        std::fs::create_dir_all(common.join("refs")).unwrap();
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::write(admin.join("commondir"), "../..\n").unwrap();
        std::fs::write(admin.join("gitdir"), "/w/job-1-1/.git\n").unwrap();

        (dir, common, admin)
    }

    /// The arguments for a worktree at `/w/job-1-1` with the given git mounts and variables.
    #[cfg(unix)]
    fn args_with(git: Option<&GitMounts>, env_names: &[OsString], literal_env: &[(String, String)]) -> Vec<String> {
        run_args(&RunSpec {
            image: "rust:1",
            name: "harness-kanban-job-1-1",
            worktree: Path::new("/w/job-1-1"),
            home: Path::new("/w/.homes/job-1-1"),
            git,
            add_host: None,
            env_names,
            literal_env,
            agent: "claude",
            agent_args: &["-p".to_owned(), "--output-format".to_owned(), "stream-json".to_owned()],
        })
        .unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn codex_review_cannot_write_the_worktree_or_any_git_mount() {
        let (_dir, common, admin) = git_folder();
        let git = GitMounts::for_worktree(&common, &admin).unwrap();
        let spec = RunSpec {
            image: "harness-useful-cli-codex:local",
            name: "harness-kanban-job-1-1",
            worktree: Path::new("/w/job-1-1"),
            home: Path::new("/w/.homes/job-1-1"),
            git: Some(&git),
            add_host: None,
            env_names: &[],
            literal_env: &[],
            agent: "codex",
            agent_args: &["exec".into()],
        };
        let args = role_args(&spec, true).unwrap();
        let mounts: Vec<_> = args.iter().filter(|a| a.starts_with("--mount=")).collect();
        assert_eq!(mounts.len(), 3);
        for mount in mounts {
            assert_eq!(mount.ends_with(",readonly"), !mount.ends_with("target=/home/agent"));
        }
    }

    #[test]
    fn the_container_name_carries_the_prefix_and_the_job() {
        let name = container_name(12);

        assert!(name.starts_with(CONTAINER_PREFIX));
        assert!(name.contains("12"));
        assert!(!name.chars().any(char::is_whitespace));
    }

    #[test]
    fn the_home_lives_under_the_work_folders_homes_folder() {
        let home = home_dir(Path::new("/w"), 12);

        assert!(home.starts_with(Path::new("/w").join(HOMES)));
        assert!(home.to_string_lossy().contains("harness-kanban-job-12-"));
    }

    #[test]
    fn container_names_are_unique_even_for_one_job_in_the_same_millisecond() {
        assert_ne!(container_name(1), container_name(1));
    }

    #[test]
    fn the_container_gets_the_names_of_the_variables_but_not_the_hosts_own_layout() {
        let names = container_env(&env(&[
            ("PATH", "/usr/bin"),
            ("SHELL", "/bin/zsh"),
            ("TMPDIR", "/tmp/x"),
            ("USER", "me"),
            ("LOGNAME", "me"),
            ("HOME", "/home/me"),
            ("CLAUDE_CONFIG_DIR", "/cfg"),
            ("ANTHROPIC_API_KEY", "sekrit"),
            ("LANG", "C"),
            ("MY_SECRET", "a=b"),
            ("ANTHROPIC_API_KEY", "again"),
        ]));

        assert_eq!(names, ["ANTHROPIC_API_KEY", "LANG", "MY_SECRET"].map(OsString::from));
    }

    // Unix host paths in the mounts; the Docker runtime on Windows is an open backlog item.

    #[cfg(unix)]
    #[test]
    fn the_variables_go_by_name_so_no_value_is_in_the_arguments() {
        let vars = env(&[
            ("ANTHROPIC_API_KEY", "sekrit-value"),
            ("HARNESS_KANBAN_JOB_TOKEN", "tok-123"),
        ]);
        let args = args_with(None, &container_env(&vars), &[]);

        assert!(args.contains(&"--env=ANTHROPIC_API_KEY".to_owned()));
        assert!(args.contains(&"--env=HARNESS_KANBAN_JOB_TOKEN".to_owned()));
        assert!(!args.join("\n").contains("sekrit-value"));
        assert!(!args.join("\n").contains("tok-123"));
    }

    // Unix host paths in the mounts; the Docker runtime on Windows is an open backlog item.

    #[cfg(unix)]
    #[test]
    fn the_hosts_path_shell_user_and_config_dir_are_not_passed_and_home_is_the_mounted_folder() {
        let vars = env(&[
            ("PATH", "/usr/bin"),
            ("SHELL", "/bin/zsh"),
            ("TMPDIR", "/tmp/x"),
            ("USER", "me"),
            ("LOGNAME", "me"),
            ("HOME", "/home/me"),
            ("CLAUDE_CONFIG_DIR", "/cfg"),
            ("LANG", "C"),
        ]);
        let args = args_with(None, &container_env(&vars), &[]);
        let envs: Vec<&str> = args.iter().filter_map(|a| a.strip_prefix("--env=")).collect();

        assert_eq!(envs, ["LANG", "HOME=/home/agent"]);
        assert!(!args.iter().any(|a| a.contains("/home/me") || a.contains("/cfg")));
    }

    // Unix host paths in the mounts; the Docker runtime on Windows is an open backlog item.

    #[cfg(unix)]
    #[test]
    fn literal_variables_are_passed_with_their_value() {
        let literal = git_env(Some("Ada"), Some("ada@example.com"));
        let args = args_with(None, &[], &literal);

        assert!(args.contains(&"--env=GIT_AUTHOR_NAME=Ada".to_owned()));
        assert!(args.contains(&"--env=GIT_COMMITTER_EMAIL=ada@example.com".to_owned()));
        assert!(args.contains(&"--env=GIT_CONFIG_COUNT=3".to_owned()));
    }

    #[test]
    fn git_commits_as_a_placeholder_when_the_user_has_no_identity() {
        for vars in [git_env(None, None), git_env(Some("  "), Some(""))] {
            let get = |key: &str| {
                vars.iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.as_str())
            };

            assert_eq!(get("GIT_AUTHOR_NAME"), Some("Harness Kanban agent"));
            assert_eq!(get("GIT_COMMITTER_NAME"), Some("Harness Kanban agent"));
            assert_eq!(get("GIT_AUTHOR_EMAIL"), Some("agent@harness-kanban.invalid"));
            assert_eq!(get("GIT_COMMITTER_EMAIL"), Some("agent@harness-kanban.invalid"));
        }
    }

    #[test]
    fn git_in_the_container_never_garbage_collects_or_watches_files() {
        let vars = git_env(None, None);
        let get = |key: &str| {
            vars.iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };

        assert_eq!(get("GIT_CONFIG_COUNT"), Some("3"));

        let pairs: Vec<(&str, &str)> = (0..3)
            .map(|at| {
                (
                    get(&format!("GIT_CONFIG_KEY_{at}")).unwrap(),
                    get(&format!("GIT_CONFIG_VALUE_{at}")).unwrap(),
                )
            })
            .collect();

        assert_eq!(
            pairs,
            [
                ("gc.auto", "0"),
                ("maintenance.auto", "false"),
                ("core.fsmonitor", "false")
            ]
        );
    }

    #[test]
    fn the_bridge_gateway_is_the_first_ipv4_address_docker_prints() {
        assert_eq!(first_ipv4("172.17.0.1 "), Some(Ipv4Addr::new(172, 17, 0, 1)));
        assert_eq!(
            first_ipv4("fd00::1 172.18.0.1 10.0.0.1 "),
            Some(Ipv4Addr::new(172, 18, 0, 1))
        );
        assert_eq!(first_ipv4("fd00::1 "), None);
        assert_eq!(first_ipv4(" "), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_worktree_is_mounted_at_its_own_path_and_is_the_working_folder() {
        let args = args_with(None, &[], &[]);

        assert!(args.contains(&"--workdir=/w/job-1-1".to_owned()));
        assert!(args.contains(&"--mount=type=bind,source=/w/job-1-1,target=/w/job-1-1".to_owned()));
        assert!(args.contains(&"--mount=type=bind,source=/w/.homes/job-1-1,target=/home/agent".to_owned()));
        assert!(!args.iter().any(|a| a.contains("/work")));
    }

    #[cfg(unix)]
    #[test]
    fn the_container_is_locked_down_and_runs_as_the_runners_own_user() {
        let args = args_with(None, &[], &[]);
        let user = format!("--user={}:{}", nix::unistd::getuid(), nix::unistd::getgid());

        assert_eq!(&args[..4], ["run", "--rm", "-i", "--init"]);
        assert!(args.contains(&"--name=harness-kanban-job-1-1".to_owned()));
        assert!(args.contains(&"--security-opt=no-new-privileges".to_owned()));
        assert!(args.contains(&"--cap-drop=ALL".to_owned()));
        assert!(args.contains(&user));
    }

    #[cfg(unix)]
    #[test]
    fn the_git_folder_is_read_only_with_writable_folders_and_read_only_admin_files_on_top() {
        let (_dir, common, admin) = git_folder();
        let mounts = GitMounts::for_worktree(&common, &admin).unwrap();
        let args = args_with(Some(&mounts), &[], &[]);

        let common = common.canonicalize().unwrap();
        let admin = admin.canonicalize().unwrap();
        let mount = |path: &Path, readonly: bool| {
            format!(
                "--mount=type=bind,source={0},target={0}{1}",
                path.display(),
                if readonly { ",readonly" } else { "" }
            )
        };
        let at = |wanted: String| {
            args.iter()
                .position(|a| *a == wanted)
                .unwrap_or_else(|| panic!("{wanted} in {args:?}"))
        };

        let common_at = at(mount(&common, true));

        for folder in ["objects", "refs", "logs"] {
            assert!(at(mount(&common.join(folder), false)) > common_at, "{folder}");
        }

        let admin_at = at(mount(&admin, false));

        assert!(admin_at > common_at);
        assert!(at(mount(&admin.join("commondir"), true)) > admin_at);
        assert!(at(mount(&admin.join("gitdir"), true)) > admin_at);
        // No reftable folder and no config.worktree: nothing is mounted for them.
        assert!(
            !args
                .iter()
                .any(|a| a.contains("reftable") || a.contains("config.worktree"))
        );
        // Nothing else of the git folder is writable.
        let writable = args
            .iter()
            .filter(|a| a.starts_with("--mount=") && !a.ends_with(",readonly"))
            .count();

        assert_eq!(
            writable,
            2 + 3 + 1,
            "the worktree, the home, objects, refs, logs and the admin folder"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_reftable_folder_is_writable_and_an_existing_config_worktree_is_read_only() {
        let (_dir, common, admin) = git_folder();

        std::fs::create_dir(common.join("reftable")).unwrap();
        std::fs::write(admin.join("config.worktree"), "[core]\n").unwrap();

        let mounts = GitMounts::for_worktree(&common, &admin).unwrap();
        let args = args_with(Some(&mounts), &[], &[]);
        let reftable = common.canonicalize().unwrap().join("reftable");
        let config = admin.canonicalize().unwrap().join("config.worktree");

        assert!(mounts.config_worktree_existed());
        assert!(args.contains(&format!("--mount=type=bind,source={0},target={0}", reftable.display())));
        assert!(args.contains(&format!(
            "--mount=type=bind,source={0},target={0},readonly",
            config.display()
        )));
    }

    #[test]
    fn the_git_mounts_make_a_missing_logs_folder_and_note_there_was_no_config_worktree() {
        let (_dir, common, admin) = git_folder();

        assert!(!common.join("logs").exists());

        let mounts = GitMounts::for_worktree(&common, &admin).unwrap();

        assert!(common.join("logs").is_dir());
        assert!(!mounts.config_worktree_existed());
    }

    #[test]
    fn a_folder_that_is_not_a_git_folder_is_an_error_naming_what_is_missing() {
        let (_dir, common, admin) = git_folder();

        std::fs::remove_dir(common.join("objects")).unwrap();

        let error = GitMounts::for_worktree(&common, &admin).unwrap_err();

        assert!(error.contains("objects"), "{error}");
    }

    #[test]
    fn a_worktree_folder_outside_the_git_folder_is_refused() {
        let (dir, common, _admin) = git_folder();
        let elsewhere = dir.path().join("elsewhere");

        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("commondir"), "").unwrap();
        std::fs::write(elsewhere.join("gitdir"), "").unwrap();

        let error = GitMounts::for_worktree(&common, &elsewhere).unwrap_err();

        assert!(error.contains("not inside"), "{error}");
    }

    // Unix host paths in the mounts; the Docker runtime on Windows is an open backlog item.

    #[cfg(unix)]
    #[test]
    fn a_path_a_mount_value_cannot_carry_is_refused() {
        for bad in ["/w/a,b", "/w/a\"b", "/w/a\nb"] {
            let error = run_args(&RunSpec {
                image: "rust:1",
                name: "n",
                worktree: Path::new(bad),
                home: Path::new("/w/.homes/1"),
                git: None,
                add_host: None,
                env_names: &[],
                literal_env: &[],
                agent: "claude",
                agent_args: &[],
            })
            .unwrap_err();

            assert!(error.contains("cannot carry"), "{error}");
        }
    }

    #[test]
    fn a_relative_home_is_refused() {
        let error = run_args(&RunSpec {
            image: "rust:1",
            name: "n",
            worktree: Path::new("/w/job-1-1"),
            home: Path::new(".homes/1"),
            git: None,
            add_host: None,
            env_names: &[],
            literal_env: &[],
            agent: "claude",
            agent_args: &[],
        })
        .unwrap_err();

        assert!(error.contains("not absolute"), "{error}");
    }

    // Unix host paths in the mounts; the Docker runtime on Windows is an open backlog item.

    #[cfg(unix)]
    #[test]
    fn the_host_alias_is_added_when_asked_for() {
        let args = run_args(&RunSpec {
            image: "rust:1",
            name: "n",
            worktree: Path::new("/w/job-1-1"),
            home: Path::new("/w/.homes/1"),
            git: None,
            add_host: Some(("host.docker.internal", "172.17.0.1".to_owned())),
            env_names: &[],
            literal_env: &[],
            agent: "claude",
            agent_args: &[],
        })
        .unwrap();

        assert!(args.contains(&"--add-host=host.docker.internal:172.17.0.1".to_owned()));
    }

    // Unix host paths in the mounts; the Docker runtime on Windows is an open backlog item.

    #[cfg(unix)]
    #[test]
    fn the_image_comes_right_after_the_last_flag_and_then_the_agent_and_its_arguments() {
        let literal = git_env(None, None);
        let args = args_with(None, &[OsString::from("LANG")], &literal);
        let image_at = args.iter().position(|a| a == "rust:1").unwrap();

        assert!(args[..image_at].iter().skip(1).all(|a| a.starts_with('-')), "{args:?}");
        assert_eq!(
            args[image_at - 1],
            "--env=GIT_COMMITTER_EMAIL=agent@harness-kanban.invalid"
        );
        assert_eq!(&args[image_at + 1], "claude");
        assert_eq!(&args[image_at + 2..], ["-p", "--output-format", "stream-json"]);
    }

    #[test]
    fn an_image_that_looks_like_an_option_is_refused() {
        let error = run_args(&RunSpec {
            image: "--privileged",
            name: "n",
            worktree: Path::new("/w/job-1-1"),
            home: Path::new("/w/.homes/1"),
            git: None,
            add_host: None,
            env_names: &[],
            literal_env: &[],
            agent: "claude",
            agent_args: &[],
        })
        .unwrap_err();

        assert!(error.contains("refusing the image"), "{error}");
    }
}

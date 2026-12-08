//! The docker runtime: one container per job, with the job's worktree mounted at [`WORK`] and an empty home folder
//! per job, so nothing one job leaves in its home (history, auto-memory, settings) reaches the next.
//!
//! The runner still makes the git worktree on the host and runs git itself, so a malicious worktree cannot change
//! what the runner's git does. The container gets only the agent CLI's allowlisted environment, never the runner's
//! secrets. Every container is named [`CONTAINER_PREFIX`]`<job>-<millis>` and removed with `docker rm -f` once the
//! job ends — also after a cancel or a timeout, when the `docker run` client was killed and cannot remove it itself —
//! and containers an earlier runner left behind are swept at start.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::process::Command;
use tokio::time::timeout;

use crate::env::Vars;

/// How long `docker version` and a container removal may take.
const DOCKER_WAIT: Duration = Duration::from_secs(10);

/// The prefix of every container a job runs in, so [`sweep`] finds exactly those.
pub const CONTAINER_PREFIX: &str = "harness-kanban-job-";

/// Where the job's worktree is mounted inside the container.
pub const WORK: &str = "/work";

/// Where the job's empty home folder is mounted inside the container, and set as `HOME`.
pub const HOME: &str = "/home/agent";

/// The folder in the work folder that holds the per-job home folders.
pub const HOMES: &str = ".homes";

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

/// The `docker run` arguments that run `agent` with `agent_args` in a container of `image`: the worktree `worktree`
/// mounted at [`WORK`], the empty `home` folder mounted at [`HOME`], and exactly the environment `env` — the
/// allowlisted one — passed with `-e`, with `HOME` pointed at the mounted folder. On Unix the container runs as the
/// runner's own user, so the files the agent writes in the worktree stay owned by it.
///
/// `agent` and `agent_args` are what runs inside the container, where the worktree is at [`WORK`], not `worktree`.
pub fn run_args(
    image: &str,
    name: &str,
    worktree: &Path,
    home: &Path,
    agent: &str,
    agent_args: &[String],
    env: &Vars,
) -> Vec<String> {
    let mut args = vec![
        "run".to_owned(),
        "--rm".to_owned(),
        "-i".to_owned(),
        "--name".to_owned(),
        name.to_owned(),
        "--workdir".to_owned(),
        WORK.to_owned(),
        "-v".to_owned(),
        format!("{}:{WORK}", worktree.display()),
        "-v".to_owned(),
        format!("{}:{HOME}", home.display()),
    ];

    #[cfg(unix)]
    args.extend([
        "--user".to_owned(),
        format!("{}:{}", nix::unistd::getuid(), nix::unistd::getgid()),
    ]);

    // The environment is passed as `NAME=VALUE` arguments, never through a shell; HOME points at the mounted
    // empty folder, so it comes after the inherited one and wins.
    for (name, value) in env {
        if name == "HOME" {
            continue;
        }

        args.push("-e".to_owned());
        args.push(format!("{}={}", name.to_string_lossy(), value.to_string_lossy()));
    }

    args.push("-e".to_owned());
    args.push(format!("HOME={HOME}"));

    args.push(image.to_owned());
    args.push(agent.to_owned());
    args.extend(agent_args.iter().cloned());

    args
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
    use std::ffi::OsString;

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vars {
        pairs
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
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
    fn run_args_mounts_the_worktree_and_an_empty_home_and_passes_only_the_given_env() {
        let args = run_args(
            "rust:1",
            &container_name(7),
            Path::new("/w/job-7-1"),
            Path::new("/w/.homes/job-7-1"),
            "claude",
            &["-p".to_owned(), "--output-format".to_owned(), "stream-json".to_owned()],
            &env(&[("PATH", "/usr/bin"), ("HOME", "/home/me"), ("ANTHROPIC_API_KEY", "key")]),
        );

        let joined = args.join(" ");

        assert!(
            joined.starts_with("run --rm -i --name harness-kanban-job-7-"),
            "{joined}"
        );
        assert!(args.contains(&"--workdir".to_owned()));
        assert_eq!(args[args.iter().position(|a| a == "--workdir").unwrap() + 1], WORK);
        assert!(args.contains(&"-v".to_owned()));
        assert!(args.contains(&format!("/w/job-7-1:{WORK}")));
        assert!(args.contains(&format!("/w/.homes/job-7-1:{HOME}")));
        // HOME is overridden, not passed twice.
        assert_eq!(args.iter().filter(|a| a.starts_with("HOME=")).count(), 1);
        assert!(args.contains(&format!("HOME={HOME}")));
        assert!(!args.iter().any(|a| a == "/home/me"));
        assert!(args.contains(&"-e".to_owned()));
        assert!(args.contains(&"PATH=/usr/bin".to_owned()));
        assert!(args.contains(&"ANTHROPIC_API_KEY=key".to_owned()));
        // The image, then the agent and its arguments, last.
        let image_at = args.iter().position(|a| a == "rust:1").unwrap();
        assert_eq!(&args[image_at + 1], "claude");
        assert_eq!(&args[image_at + 2..], ["-p", "--output-format", "stream-json"]);
    }

    #[cfg(unix)]
    #[test]
    fn on_unix_the_container_runs_as_the_runners_own_user() {
        let args = run_args(
            "rust:1",
            "harness-kanban-job-1-1",
            Path::new("/w/job-1-1"),
            Path::new("/w/.homes/job-1-1"),
            "claude",
            &[],
            &env(&[("PATH", "/usr/bin")]),
        );

        let at = args.iter().position(|a| a == "--user").unwrap();
        let expected = format!("{}:{}", nix::unistd::getuid(), nix::unistd::getgid());

        assert_eq!(args[at + 1], expected);
    }

    #[test]
    fn the_image_comes_after_every_flag_so_a_name_can_never_be_read_as_one() {
        let args = run_args(
            "rust:1",
            &container_name(1),
            Path::new("/w/job-1-1"),
            Path::new("/w/.homes/job-1-1"),
            "claude",
            &[],
            &env(&[("PATH", "/usr/bin")]),
        );
        // After the last `-e` pair come only the image and the agent command, so nothing before the image can be
        // read as a flag.
        let last_env = args.iter().rposition(|a| a == "-e").unwrap();

        assert_eq!(args[last_env..], ["-e", &format!("HOME={HOME}"), "rust:1", "claude"]);
    }
}

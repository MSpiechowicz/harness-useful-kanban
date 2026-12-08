//! A child process the runner can stop together with everything it started.
//!
//! On Unix the child leads its own process group and the group gets the signals. On Windows `taskkill /T` walks the
//! tree. Either way the child is also killed when this handle is dropped, so a job that is cancelled, times out or
//! loses its connection leaves nothing running. While it runs its group is also recorded in a [`PidFile`], for the next
//! runner to find should this one die without cleaning up.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::watch;
use tokio::time::timeout;

use crate::pids::PidFile;

/// How long a stopped process may take to leave after the polite request before it is killed.
pub const GRACE: Duration = Duration::from_secs(5);

/// How long to wait for a killed process to be reaped.
const REAP_WAIT: Duration = Duration::from_secs(5);

/// What happened to the child, as the watcher saw it.
#[derive(Debug, Clone, Copy)]
enum State {
    Running,
    /// Gone; the status is None when it could not be read.
    Exited(Option<ExitStatus>),
}

/// The ends of the child's pipes.
pub struct Pipes {
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    pub stderr: ChildStderr,
}

/// A running child and its tree.
pub struct Process {
    pid: u32,
    state: watch::Receiver<State>,
    /// Dropped after [`Process::drop`] has killed the tree.
    _record: Option<PidFile>,
}

impl Process {
    /// Starts `program` in `dir` with exactly the environment `env`. With `records`, the work folder that holds the
    /// pid files, the child's group is recorded there while it runs.
    pub fn spawn(
        program: &Path,
        args: &[String],
        dir: &Path,
        env: &[(OsString, OsString)],
        records: Option<&Path>,
    ) -> io::Result<(Self, Pipes)> {
        let mut command = Command::new(program);

        command
            .args(args)
            .current_dir(dir)
            .env_clear()
            .envs(env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(unix)]
        command.process_group(0);

        let mut child = command.spawn()?;
        let pid = child
            .id()
            .ok_or_else(|| io::Error::other("the process ended before it could be watched"))?;

        let pipes = match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
            (Some(stdin), Some(stdout), Some(stderr)) => Pipes { stdin, stdout, stderr },
            _ => return Err(io::Error::other("the process has no pipes")),
        };

        let record = records.and_then(|work_dir| match PidFile::create(work_dir, pid) {
            Ok(record) => Some(record),
            Err(error) => {
                eprintln!("harness-useful-runner: cannot record process {pid}, so a crash of the runner would leave it running: {error}");

                None
            }
        });

        let (sender, state) = watch::channel(State::Running);

        tokio::spawn(async move {
            let status = child.wait().await.ok();

            // The child is gone; what it left running in its group goes too, so its pipes close.
            sweep_group(pid);

            let _ = sender.send(State::Exited(status));
        });

        Ok((
            Self {
                pid,
                state,
                _record: record,
            },
            pipes,
        ))
    }

    /// Waits until the child is gone and returns its exit status, if it could be read.
    pub async fn wait(&self) -> Option<ExitStatus> {
        let mut state = self.state.clone();

        match state.wait_for(|state| matches!(state, State::Exited(_))).await {
            Ok(state) => match *state {
                State::Exited(status) => status,
                State::Running => None,
            },
            Err(_) => None,
        }
    }

    fn has_exited(&self) -> bool {
        matches!(*self.state.borrow(), State::Exited(_))
    }

    /// Stops the child and its tree: asks politely, and kills after [`GRACE`].
    pub async fn terminate(&self) {
        self.terminate_within(GRACE).await;
    }

    async fn terminate_within(&self, grace: Duration) {
        if self.has_exited() {
            return;
        }

        request_stop(self.pid);

        if timeout(grace, self.wait()).await.is_ok() {
            return;
        }

        kill_tree(self.pid);

        let _ = timeout(REAP_WAIT, self.wait()).await;
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !self.has_exited() {
            kill_tree(self.pid);
        }
    }
}

/// Asks the group to stop: SIGTERM on Unix. Windows has no polite way, so the tree is killed.
fn request_stop(pid: u32) {
    #[cfg(unix)]
    signal_group(pid, nix::sys::signal::Signal::SIGTERM);

    #[cfg(windows)]
    kill_tree(pid);

    #[cfg(not(any(unix, windows)))]
    let _ = pid;
}

/// Kills the whole tree: the process group on Unix, `taskkill /T` on Windows.
pub(crate) fn kill_tree(pid: u32) {
    #[cfg(unix)]
    signal_group(pid, nix::sys::signal::Signal::SIGKILL);

    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    #[cfg(not(any(unix, windows)))]
    let _ = pid;
}

/// Kills what the child left behind once it is gone: the group on Unix. A Windows process id may be reused at
/// once, so nothing is killed by id there after the child is gone.
pub(crate) fn sweep_group(pid: u32) {
    #[cfg(unix)]
    signal_group(pid, nix::sys::signal::Signal::SIGKILL);

    // A Windows process id may be reused at once, so nothing is killed by id after the child is gone.
    #[cfg(not(unix))]
    let _ = pid;
}

#[cfg(unix)]
fn signal_group(pid: u32, signal: nix::sys::signal::Signal) {
    let Ok(pid) = i32::try_from(pid) else {
        return;
    };

    // The group may be gone already; that is the goal.
    let _ = nix::sys::signal::killpg(nix::unistd::Pid::from_raw(pid), signal);
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::time::Instant;

    use tokio::io::{AsyncBufReadExt, BufReader};

    use super::*;

    fn env() -> Vec<(OsString, OsString)> {
        vec![("PATH".into(), std::env::var_os("PATH").unwrap_or_default())]
    }

    fn shell(script: &str) -> (Process, Pipes) {
        Process::spawn(
            Path::new("sh"),
            &["-c".to_owned(), script.to_owned()],
            Path::new("/"),
            &env(),
            None,
        )
        .unwrap()
    }

    /// True while the process exists and is not a zombie.
    #[cfg(target_os = "linux")]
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

    #[tokio::test]
    async fn a_process_that_exits_reports_its_status() {
        let (process, _pipes) = shell("exit 3");

        assert_eq!(process.wait().await.unwrap().code(), Some(3));
    }

    #[tokio::test]
    async fn terminate_asks_with_sigterm_first() {
        let (process, _pipes) = shell("sleep 100");

        process.terminate().await;

        assert_eq!(process.wait().await.unwrap().signal(), Some(15));
    }

    #[tokio::test]
    async fn a_process_that_ignores_sigterm_is_killed_after_the_grace() {
        let (process, mut pipes) = shell("trap '' TERM; echo ready; while :; do sleep 1; done");
        BufReader::new(&mut pipes.stdout)
            .read_line(&mut String::new())
            .await
            .unwrap();
        let started = Instant::now();

        process.terminate_within(Duration::from_millis(300)).await;

        assert_eq!(process.wait().await.unwrap().signal(), Some(9));
        assert!(started.elapsed() >= Duration::from_millis(300));
    }

    #[tokio::test]
    async fn the_group_is_recorded_while_the_process_runs_and_the_record_goes_with_it() {
        let work = tempfile::TempDir::new().unwrap();
        let (process, _pipes) = Process::spawn(
            Path::new("sleep"),
            &["100".to_owned()],
            Path::new("/"),
            &env(),
            Some(work.path()),
        )
        .unwrap();
        let records = || std::fs::read_dir(work.path().join(".pids")).unwrap().count();

        assert_eq!(records(), 1);

        process.terminate().await;
        drop(process);

        assert_eq!(records(), 0);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn what_the_process_started_is_stopped_with_it() {
        let (process, pipes) = shell("sleep 100 & echo $!; wait");
        let mut line = String::new();
        BufReader::new(pipes.stdout).read_line(&mut line).await.unwrap();
        let child: u32 = line.trim().parse().unwrap();

        assert!(alive(child));

        process.terminate().await;
        // The group is signalled as a whole; the child may take a moment to be reaped by init.
        for _ in 0..50 {
            if !alive(child) {
                break;
            }

            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        assert!(!alive(child));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn dropping_the_handle_kills_the_tree() {
        let (process, pipes) = shell("sleep 100 & echo $!; wait");
        let mut line = String::new();
        BufReader::new(pipes.stdout).read_line(&mut line).await.unwrap();
        let child: u32 = line.trim().parse().unwrap();

        drop(process);

        for _ in 0..50 {
            if !alive(child) {
                break;
            }

            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        assert!(!alive(child));
    }
}

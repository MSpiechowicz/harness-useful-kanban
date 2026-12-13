//! The runner: connects to the daemon, takes its jobs and runs each in a git worktree with an agent CLI.
//!
//! [`cli::parse`] reads the command line into [`Settings`]; [`run`] serves the daemon until told to stop. The adapter
//! for Claude Code is in [`claude`] (the command and the prompt) and [`stream`] (its output, as job events).

pub mod capabilities;
pub mod claude;
pub mod cli;
mod codex;
mod codex_auth;
mod connection;
pub mod daemon_url;
pub mod docker;
pub mod env;
pub mod git;
mod job;
pub mod lines;
pub mod lock;
pub mod pids;
pub mod process;
pub mod relay;
mod secrets;
pub mod stream;
pub mod text;
pub mod token;

use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

pub use claude::Floor;
pub use connection::Backoff;
pub use daemon_url::DaemonUrl;
pub use token::{TokenError, TokenSource};

/// The version the binary reports (`<version>-dev` outside a release build).
pub const VERSION: &str = env!("HARNESS_KANBAN_VERSION");

/// Everything the runner is configured with: the connection to the daemon and what its jobs may do.
#[derive(Debug)]
pub struct Settings {
    pub daemon: DaemonUrl,
    pub token: TokenSource,
    /// The `claude` program.
    pub claude: PathBuf,
    /// The `codex` program.
    pub codex: PathBuf,
    /// The `docker` program, for `runtime = "docker"` jobs.
    pub docker: PathBuf,
    /// How many jobs this runner takes at once; advertised as the runner's slots.
    pub slots: u32,
    /// How often a connected runner asks again what it offers (a CLI or docker that came or went), so a job queued for
    /// something that was missing starts once it is there. Zero turns it off.
    pub recheck: Duration,
    /// Labels this runner advertises; a role whose `requires` names them gets its jobs.
    pub labels: Vec<String>,
    /// What this runner calls itself on the board (`--id`), sent in the hello; the daemon records it on its jobs.
    pub id: Option<String>,
    /// Where jobs make their worktrees.
    pub work_dir: PathBuf,
    /// The machine owner's safety floor: what a job may ask for beyond the safe defaults (e.g. `bypassPermissions`
    /// with `--allow-bypass`). What each role's agent is configured with arrives per job, from the daemon.
    pub floor: Floor,
    /// The runner's own environment. The agent CLI gets only an allowlisted part of it (see [`env::child_env`]).
    pub env: env::Vars,
}

/// Why the runner stopped for good.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// The daemon will not have this runner: the protocol, the token or the address is wrong.
    #[error("{0}")]
    Refused(String),

    #[error(transparent)]
    Token(#[from] TokenError),

    /// The work folder is not ours: another runner holds its lock, or it cannot be made.
    #[error("{0}")]
    WorkDir(String),
}

/// Serves the daemon until `shutdown` completes (then `Ok`) or the daemon refuses this runner (then the error). A lost
/// connection is retried, 1 s after the first loss and up to 30 s after many.
pub async fn run(settings: Settings, shutdown: impl Future<Output = ()>) -> Result<(), RunError> {
    connection::run(settings, shutdown).await
}

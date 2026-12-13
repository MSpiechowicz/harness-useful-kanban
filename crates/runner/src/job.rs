//! One job: a worktree, the agent CLI running in it, what it did reported as events, and how it ended.

use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use harness_useful_kanban_protocol::{Harness, JobEvent, JobStart, RunnerMessage, Runtime, Usage};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStderr;
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::time::{sleep, timeout};

use crate::claude::{self, Floor};
use crate::docker;
use crate::env::{Vars, job_env};
use crate::git::{Cleanup, Remote, Worktree};
use crate::lines::{Line, LineReader};
use crate::process::Process;
use crate::stream::{self, Finished, Item};
use crate::text::{MAX_LINE_BYTES, MAX_STDERR_TAIL_BYTES, MAX_SUMMARY_BYTES, cut, tail};

/// How long to wait for the end of the agent's stderr once the agent is gone.
const STDERR_WAIT: Duration = Duration::from_secs(2);

/// What a job needs from the runner that is the same for every job.
#[derive(Debug)]
pub struct Shared {
    pub work_dir: PathBuf,
    /// The lock that keeps this the only runner on `work_dir`; held until the runner exits.
    pub _lock: crate::lock::WorkDirLock,
    pub claude: PathBuf,
    pub codex: PathBuf,
    /// The `docker` program, for `runtime = "docker"` jobs.
    pub docker: PathBuf,
    /// How many jobs this runner takes at once.
    pub slots: u32,
    /// How often a connected runner asks again what it offers; zero is never.
    pub recheck: Duration,
    /// Whether the sweep of containers an earlier run left behind has run: it runs once, when docker first answers.
    pub docker_swept: AtomicBool,
    pub floor: Floor,
    /// The environment the agent gets, already cut down to what it may see.
    pub env: Vars,
    /// The runner's own environment, before the allowlist: the providers resolve a job's secret references
    /// against it (design 9). Never passed to an agent as it is.
    pub runner_env: Vars,
    /// The daemon's HTTP address, where the board's MCP server lives (named in the prompt with the job token).
    pub board_url: String,
    /// The relay docker jobs reach the board through, started with the first docker job (a failed start is tried
    /// again by the next one) and stopped when the runner drops this.
    pub relay: tokio::sync::OnceCell<Relayed>,
    /// Which repositories a job is fetching and making its worktree from right now, for jobs on a forge repository.
    pub repos: crate::git::RepoLocks,
}

/// The board relay of docker jobs and how a container names its host.
#[derive(Debug)]
pub struct Relayed {
    relay: crate::relay::Relay,
    /// The `--add-host` target: the bridge gateway's address, or `host-gateway` where the runner listens on loopback.
    target: String,
}

impl Shared {
    /// The relay docker jobs use, listening where [`docker::relay_address`] says containers reach this machine.
    async fn relay(&self) -> Result<&Relayed, String> {
        self.relay
            .get_or_try_init(|| async {
                let upstream = self
                    .board_url
                    .strip_prefix("http://")
                    .unwrap_or(&self.board_url)
                    .trim_end_matches('/')
                    .to_owned();

                let (bind, target) = docker::relay_address(&self.docker, &self.env).await;

                let relay = crate::relay::Relay::start(bind, crate::relay::BOARD_HOST, &upstream)
                    .await
                    .map_err(|error| format!("cannot start the board relay for docker jobs on {bind}: {error}"))?;

                Ok(Relayed { relay, target })
            })
            .await
    }
}

/// What a job task hands to the connection that owns it.
#[derive(Debug)]
pub enum Out {
    /// A message for the daemon.
    Frame(RunnerMessage),
    /// The job's task is over; its bookkeeping can go.
    Ended(i64),
}

/// How a job ended.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done {
        branch: String,
        head: String,
        summary: String,
        /// What the run cost, as the CLI's result line reported it; the daemon logs it with the job (design 12).
        usage: Option<Usage>,
    },
    Failed(String),
    /// The daemon cancelled it; nothing is reported.
    Cancelled,
}

/// The job's way to tell the daemon what its agent does.
#[derive(Clone)]
struct Reporter {
    harness: Harness,
    job_id: i64,
    tx: mpsc::Sender<Out>,
    /// The job's resolved secret values; masked out of every event the agent produces (design 9).
    secrets: crate::secrets::Resolved,
}

impl Reporter {
    async fn event(&self, event: JobEvent) {
        // A secret the agent prints must not reach the board: mask the text of every event kind.
        let event = match event {
            JobEvent::Progress { text } => JobEvent::Progress {
                text: self.secrets.mask(&text),
            },
            JobEvent::Tool { name, detail } => JobEvent::Tool {
                name,
                detail: self.secrets.mask(&detail),
            },
            JobEvent::Message { text } => JobEvent::Message {
                text: self.secrets.mask(&text),
            },
            JobEvent::Ask { question } => JobEvent::Ask {
                question: self.secrets.mask(&question),
            },
            other => other,
        };

        let frame = RunnerMessage::Event {
            job_id: self.job_id,
            event,
        };

        // The connection is gone when this fails, and the job with it.
        let _ = self.tx.send(Out::Frame(frame)).await;
    }
}

/// Runs a job when a slot is free, and reports how it went. This is the body of the job's task.
pub async fn run(
    shared: Arc<Shared>,
    slots: Arc<Semaphore>,
    start: JobStart,
    mut cancel: watch::Receiver<bool>,
    tx: mpsc::Sender<Out>,
) {
    let job_id = start.job_id;

    // The job's secret references resolve on this runner, with its own access; a reference it cannot resolve
    // fails the job before the agent starts (design 9).
    let (secrets, remote) = match prepare(&shared, &start) {
        Ok(prepared) => prepared,
        Err(message) => {
            let _ = tx.send(Out::Frame(RunnerMessage::Error { job_id, message })).await;
            let _ = tx.send(Out::Ended(job_id)).await;

            return;
        }
    };

    let outcome = tokio::select! {
        biased;

        () = cancelled(&mut cancel) => Outcome::Cancelled,

        permit = slots.acquire_owned() => match permit {
            Ok(_permit) => {
                let mut reporter = Reporter {
                    harness: start.harness,
                    job_id,
                    tx: tx.clone(),
                    secrets,
                };

                execute(&shared, &start, remote.as_ref(), &mut cancel, &mut reporter).await
            }
            Err(_) => Outcome::Failed("the runner is shutting down".to_owned()),
        },
    };

    let frame = match outcome {
        Outcome::Done {
            branch,
            head,
            summary,
            usage,
        } => Some(RunnerMessage::Done {
            job_id,
            branch,
            head,
            summary,
            usage,
        }),
        Outcome::Failed(message) => Some(RunnerMessage::Error { job_id, message }),
        Outcome::Cancelled => None,
    };

    if let Some(frame) = frame {
        let _ = tx.send(Out::Frame(frame)).await;
    }

    let _ = tx.send(Out::Ended(job_id)).await;
}

/// What a job needs resolved before it runs: its secrets, and for a job on a forge repository the remote with the
/// token, which is masked in everything reported like the secrets are. A reference the runner cannot resolve, or a
/// remote it refuses, is the job's failure.
fn prepare(shared: &Shared, start: &JobStart) -> Result<(crate::secrets::Resolved, Option<Remote>), String> {
    let mut refs = start.env.clone();
    if start.harness == Harness::Codex
        && shared
            .runner_env
            .iter()
            .any(|(k, v)| k == "CODEX_API_KEY" && !v.is_empty())
    {
        refs.entry("CODEX_API_KEY".into())
            .or_insert_with(|| "env://CODEX_API_KEY".into());
    }
    let mut secrets = crate::secrets::resolve(&refs, &shared.runner_env)?;

    secrets.hide(&start.mcp_token);
    let Some(clone) = &start.clone else {
        return Ok((secrets, None));
    };

    let remote = Remote::new(clone, &shared.runner_env)?;

    for value in remote.secrets() {
        secrets.hide(value);
    }

    Ok((secrets, Some(remote)))
}

/// Completes when the job is cancelled; never when its connection handle is simply gone.
async fn cancelled(cancel: &mut watch::Receiver<bool>) {
    if cancel.wait_for(|cancelled| *cancelled).await.is_err() {
        std::future::pending::<()>().await;
    }
}

async fn execute(
    shared: &Shared,
    start: &JobStart,
    remote: Option<&Remote>,
    cancel: &mut watch::Receiver<bool>,
    reporter: &mut Reporter,
) -> Outcome {
    // A job on a forge repository works in the runner's own clone of it, fetched now; any other in the local
    // repository the daemon named.
    let added = match remote {
        Some(remote) => {
            Worktree::add_clone(
                remote,
                &shared.repos,
                &shared.work_dir,
                start.job_id,
                &start.branch,
                &shared.env,
            )
            .await
        }
        None => {
            Worktree::add(
                std::path::Path::new(&start.repo),
                &shared.work_dir,
                start.job_id,
                &start.branch,
                &start.base_ref,
                &shared.env,
            )
            .await
        }
    };

    let worktree = match added {
        Ok(worktree) => worktree,
        Err(message) => return Outcome::Failed(reporter.secrets.mask(&message)),
    };

    let (agent, usage, config_worktree_existed) = run_agent(shared, start, &worktree, cancel, reporter).await;

    // A container may have left a `config.worktree` the runner's own git would read: it goes before any git runs.
    if let Some(existed) = config_worktree_existed {
        worktree.after_container(existed);
    }

    let head = worktree.head().await;

    // A branch that is not on the remote when the job says it is done is not done.
    let done = matches!(&agent, Agent::Finished(finished) if !finished.is_error) && head.is_ok();
    let pushed = if done { worktree.push().await.err() } else { None };

    let cleanup = worktree.finish().await;

    conclude(start, agent, head, pushed, &cleanup, &reporter.secrets, usage)
}

/// How the agent's run ended.
#[derive(Debug)]
enum Agent {
    Finished(Finished),
    /// The CLI exited without saying it was done.
    NoResult {
        status: Option<ExitStatus>,
        stderr: String,
    },
    TimedOut,
    Cancelled,
    /// The agent's reported cost reached the job's budget.
    OverBudget {
        spent: f64,
        limit: f64,
    },
    /// The CLI could not be started.
    Failed(String),
}

/// What runs the agent for one job: the program and its arguments, and — for a docker job — the container and the
/// per-job home folder to remove once the agent is gone.
struct Launch {
    program: PathBuf,
    args: Vec<String>,
    container: Option<String>,
    home: Option<PathBuf>,
    /// Where the agent reaches the board: the daemon itself, or the relay for a docker job.
    board_url: String,
    /// Whether the worktree's `config.worktree` was there before the container started (None for a process job).
    config_worktree_existed: Option<bool>,
}

/// How the agent of `start` runs in `worktree`: the CLI as a plain process, or `docker run` around it in a container
/// of the job's image with the worktree mounted at [`docker::WORK`] and an empty home folder per job.
async fn launch(shared: &Shared, start: &JobStart, worktree: &Worktree, env: &Vars) -> Result<Launch, String> {
    let is_codex = start.harness == Harness::Codex;
    let program = if is_codex { &shared.codex } else { &shared.claude };
    let args_for = |path: &std::path::Path| {
        if is_codex {
            crate::codex::args(start)
        } else {
            claude::args_in(start, &shared.floor, worktree.path(), path).map_err(|error| error.to_string())
        }
    };
    match &start.runtime {
        Runtime::Process => {
            let args = args_for(worktree.path())?;

            Ok(Launch {
                program: program.clone(),
                args,
                container: None,
                home: None,
                board_url: shared.board_url.clone(),
                config_worktree_existed: None,
            })
        }
        Runtime::Docker { image } => {
            // The command line names the paths the agent sees inside the container; the files are checked on the
            // host, where the worktree really is.
            let agent_args = args_for(&docker::work_path(worktree.path()))?;

            let name = docker::container_name(start.job_id);
            let home = docker::home_dir(&shared.work_dir, start.job_id);

            tokio::fs::create_dir_all(&home)
                .await
                .map_err(|error| format!("cannot create the job's home folder {}: {error}", home.display()))?;

            // The image holds the CLI; it runs by the file name of the runner's selected program.
            let agent = program
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| program.to_string_lossy().into_owned());

            // On unix the container sees the repository's git folder at its own path: read-only, but for the objects,
            // refs and this worktree's own folder, so the agent commits and cannot change the config or the hooks.
            #[cfg(unix)]
            let git = Some(docker::GitMounts::for_worktree(
                worktree.common_dir(),
                worktree.admin_dir(),
            )?);
            #[cfg(not(unix))]
            let git: Option<docker::GitMounts> = None;

            let (author, email) = worktree.identity().await;
            let literal_env = docker::git_env(author.as_deref(), email.as_deref());

            let relayed = if start.mcp_token.is_empty() {
                None
            } else {
                Some(shared.relay().await?)
            };

            let env_names = docker::container_env(env);
            let spec = docker::RunSpec {
                image,
                name: &name,
                worktree: worktree.path(),
                home: &home,
                git: git.as_ref(),
                add_host: relayed.map(|relayed| (crate::relay::BOARD_HOST, relayed.target.clone())),
                env_names: &env_names,
                literal_env: &literal_env,
                agent: &agent,
                agent_args: &agent_args,
            };
            let args = docker::role_args(&spec, is_codex && !start.role.writes())?;

            Ok(Launch {
                program: shared.docker.clone(),
                args,
                container: Some(name),
                home: Some(home),
                board_url: relayed.map_or_else(|| shared.board_url.clone(), |relayed| relayed.relay.url()),
                config_worktree_existed: Some(git.as_ref().is_some_and(docker::GitMounts::config_worktree_existed)),
            })
        }
    }
}

async fn run_agent(
    shared: &Shared,
    start: &JobStart,
    worktree: &Worktree,
    cancel: &mut watch::Receiver<bool>,
    reporter: &mut Reporter,
) -> (Agent, Option<Usage>, Option<bool>) {
    if *cancel.borrow() {
        return (Agent::Cancelled, None, None);
    }

    // The job's scoped MCP token (design 6) and its resolved secret values (design 9) join the allowlisted
    // environment for this one agent.
    let mut env = job_env(&shared.env, &start.mcp_token);
    if start.harness == Harness::Codex {
        env.retain(|(name, _)| !crate::env::claude_credential(name));
    }
    env.extend(reporter.secrets.vars.iter().cloned());

    let mut plan = match launch(shared, start, worktree, &env).await {
        Ok(plan) => plan,
        Err(message) => return (Agent::Failed(message), None, None),
    };

    if start.harness == Harness::Codex
        && let Some(home) = &plan.home
        && let Err(message) = crate::codex_auth::install(home, &shared.runner_env, &mut reporter.secrets).await
    {
        remove_container(shared, &plan).await;
        return (Agent::Failed(message), None, plan.config_worktree_existed);
    }

    // Each CLI gets the board as a real MCP server its own way (images reach the model as images).
    match start.harness {
        Harness::Codex => crate::codex::add_board(&mut plan.args, start, &plan.board_url),
        Harness::Claude => claude::add_board(&mut plan.args, start, &plan.board_url),
        _ => {}
    }

    let (process, pipes) =
        match Process::spawn(&plan.program, &plan.args, worktree.path(), &env, Some(&shared.work_dir)) {
            Ok(spawned) => spawned,
            Err(error) => {
                remove_container(shared, &plan).await;

                return (
                    Agent::Failed(format!("cannot start {}: {error}", plan.program.display())),
                    None,
                    plan.config_worktree_existed,
                );
            }
        };

    let mut prompt = claude::prompt(start);
    prompt.push_str(&claude::board_note(start, &plan.board_url));

    let mut stdin = pipes.stdin;

    // Written on its own, so a CLI that does not read it cannot block the job.
    tokio::spawn(async move {
        let _ = stdin.write_all(prompt.as_bytes()).await;
        let _ = stdin.shutdown().await;
    });

    let stderr = Arc::new(Mutex::new(Vec::new()));
    let stderr_task = tokio::spawn(keep_tail(pipes.stderr, Arc::clone(&stderr)));

    let mut reader = LineReader::new(BufReader::new(pipes.stdout), MAX_LINE_BYTES);
    let mut finished = None;
    // The most the agent reported spending; the result line carries the run's cumulative cost.
    let mut spent = 0.0f64;
    // The last usage the agent reported, sent with the done frame so the board can log the run's cost.
    let mut usage: Option<Usage> = None;
    let deadline = sleep(Duration::from_secs(start.limits.timeout_secs.max(1)));
    tokio::pin!(deadline);

    /// How the wait for the agent ended.
    enum End {
        Cancelled,
        TimedOut,
        Exited(Option<ExitStatus>),
        OverBudget { spent: f64, limit: f64 },
    }

    let end = tokio::select! {
        biased;

        () = cancelled(cancel) => {
            process.terminate().await;

            End::Cancelled
        }

        () = &mut deadline => {
            process.terminate().await;

            End::TimedOut
        }

        status = read(&mut reader, &process, reporter, &mut finished, start.limits.max_cost_usd, &mut spent, &mut usage) => {
            match status {
                ReadEnd::Exited(status) => End::Exited(status),
                ReadEnd::OverBudget => End::OverBudget {
                    spent,
                    limit: start.limits.max_cost_usd.unwrap_or(0.0),
                },
            }
        }
    };

    let agent = match end {
        End::Cancelled => Agent::Cancelled,
        End::TimedOut => Agent::TimedOut,
        End::OverBudget { spent, limit } => Agent::OverBudget { spent, limit },
        End::Exited(status) => match finished {
            Some(finished)
                if start.harness != Harness::Codex || finished.is_error || status.is_some_and(|s| s.success()) =>
            {
                Agent::Finished(finished)
            }
            _ => {
                // The agent is gone, so its stderr ends soon; what was read by then is the tail.
                let _ = timeout(STDERR_WAIT, stderr_task).await;
                let stderr = tail(
                    &stderr.lock().map(|bytes| bytes.clone()).unwrap_or_default(),
                    MAX_STDERR_TAIL_BYTES,
                );

                Agent::NoResult { status, stderr }
            }
        },
    };

    // A docker job's container and home folder go once the agent is gone, whichever way it ended: after a cancel or
    // a timeout the `docker run` client was killed and cannot remove its own container.
    remove_container(shared, &plan).await;

    (agent, usage, plan.config_worktree_existed)
}

/// Removes a docker job's container and per-job home folder, if it had them.
async fn remove_container(shared: &Shared, plan: &Launch) {
    if let Some(name) = &plan.container {
        docker::remove_container(&shared.docker, name, &shared.env).await;
    }

    if let Some(home) = &plan.home {
        let _ = tokio::fs::remove_dir_all(home).await;
    }
}

/// How reading the agent's output ended.
enum ReadEnd {
    Exited(Option<ExitStatus>),
    /// The cost budget was spent; the agent has been stopped.
    OverBudget,
}

/// Reads the agent's output to the end, sending what it did, then waits for it to exit. When the job has a cost
/// budget (`max_cost_usd`) and the agent's reported cumulative cost reaches it, the agent is stopped at once.
async fn read(
    reader: &mut LineReader<BufReader<tokio::process::ChildStdout>>,
    process: &Process,
    reporter: &Reporter,
    finished: &mut Option<Finished>,
    max_cost_usd: Option<f64>,
    spent: &mut f64,
    usage: &mut Option<Usage>,
) -> ReadEnd {
    let mut skipped = 0u64;
    let mut turn = crate::codex::Turn::default();

    loop {
        match reader.next_line().await {
            Ok(Some(Line::Text(text))) => {
                let items = if reporter.harness == Harness::Codex {
                    turn.parse(&text)
                } else {
                    stream::parse(&text)
                };
                for item in items {
                    match item {
                        Item::Event(
                            event @ JobEvent::Usage {
                                cost_usd: Some(cost), ..
                            },
                        ) => {
                            *spent = spent.max(cost);
                            *usage = event.as_usage();
                        }
                        Item::Event(event @ JobEvent::Usage { .. }) if reporter.harness == Harness::Codex => {
                            *usage = event.as_usage()
                        }
                        Item::Event(event) => reporter.event(event).await,
                        Item::Finished(result) => *finished = Some(result),
                    }
                }

                if max_cost_usd.is_some_and(|limit| *spent >= limit) {
                    reporter
                        .event(JobEvent::Progress {
                            text: format!("the cost budget is spent (${spent:.4}); stopping the agent"),
                        })
                        .await;
                    process.terminate().await;

                    return ReadEnd::OverBudget;
                }
            }
            Ok(Some(Line::TooLong)) => skipped += 1,
            Ok(None) | Err(_) => break,
        }
    }

    if skipped > 0 {
        reporter
            .event(JobEvent::Progress {
                text: format!("skipped {skipped} output line(s) longer than {MAX_LINE_BYTES} bytes"),
            })
            .await;
    }

    ReadEnd::Exited(process.wait().await)
}

/// Keeps the last [`MAX_STDERR_TAIL_BYTES`] of `stderr` in `kept` until the stream ends.
async fn keep_tail(mut stderr: ChildStderr, kept: Arc<Mutex<Vec<u8>>>) {
    let mut chunk = [0u8; 4096];

    loop {
        let Ok(read) = stderr.read(&mut chunk).await else {
            return;
        };

        if read == 0 {
            return;
        }

        let Ok(mut bytes) = kept.lock() else {
            return;
        };

        bytes.extend_from_slice(&chunk[..read]);

        if bytes.len() > 2 * MAX_STDERR_TAIL_BYTES {
            let drop = bytes.len() - MAX_STDERR_TAIL_BYTES;
            bytes.drain(..drop);
        }
    }
}

/// What the job amounts to, given how the agent ended and what became of the worktree.
fn conclude(
    start: &JobStart,
    agent: Agent,
    head: Result<String, String>,
    push_error: Option<String>,
    cleanup: &Cleanup,
    secrets: &crate::secrets::Resolved,
    usage: Option<Usage>,
) -> Outcome {
    let note = cleanup.note();
    // Everything the job reports is masked before it leaves the runner (design 9).
    let with_note = |text: String| {
        let text = secrets.mask(&text);

        match &note {
            Some(note) if text.is_empty() => note.clone(),
            Some(note) => format!("{text}\n\n{note}"),
            None => text,
        }
    };

    match agent {
        Agent::Cancelled => Outcome::Cancelled,
        Agent::Failed(message) => Outcome::Failed(with_note(message)),
        Agent::TimedOut => Outcome::Failed(with_note(format!(
            "the job timed out after {} s",
            start.limits.timeout_secs
        ))),
        Agent::OverBudget { spent, limit } => Outcome::Failed(with_note(format!(
            "the job's cost budget is spent: ${spent:.4} of ${limit:.4}"
        ))),
        Agent::NoResult { status, stderr } => {
            let exit = status.map_or_else(|| "unknown status".to_owned(), |status| status.to_string());
            let cli = if start.harness == Harness::Codex {
                "Codex"
            } else {
                "Claude Code"
            };
            let mut message = format!("{cli} exited ({exit}) without a result");

            if !stderr.trim().is_empty() {
                message.push_str(&format!(":\n{}", stderr.trim()));
            }

            Outcome::Failed(with_note(cut(&message, MAX_SUMMARY_BYTES)))
        }
        Agent::Finished(finished) if finished.is_error => Outcome::Failed(with_note(finished.text)),
        Agent::Finished(finished) => match (head, push_error) {
            (Ok(_), Some(message)) | (Err(message), _) => {
                // A failed push or head lookup should not discard the agent's handoff.
                let report = if finished.text.is_empty() {
                    message
                } else {
                    format!("{message}\n\n{}", finished.text)
                };
                Outcome::Failed(with_note(report))
            }
            (Ok(head), None) => Outcome::Done {
                branch: start.branch.clone(),
                head,
                summary: with_note(finished.text),
                usage,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use harness_useful_kanban_protocol::{Harness, Limits, Role, Runtime, TicketBrief};

    use super::*;

    fn secrets() -> crate::secrets::Resolved {
        crate::secrets::Resolved::default()
    }

    fn start() -> JobStart {
        JobStart {
            job_id: 1,
            key: "#1/dev/r1".to_owned(),
            ticket: TicketBrief {
                id: 1,
                title: "t".to_owned(),
                description: String::new(),
            },
            role: Role::Backend,
            harness: Harness::Claude,
            model: None,
            effort: None,
            runtime: Runtime::Process,
            agent: harness_useful_kanban_protocol::AgentConfig::default(),
            repo: "/work/app".to_owned(),
            base_ref: "main".to_owned(),
            clone: None,
            branch: "kanban/1".to_owned(),
            env: std::collections::BTreeMap::new(),
            limits: Limits::default(),
            mcp_token: String::new(),
        }
    }

    fn kept() -> Cleanup {
        Cleanup::Kept {
            path: "/work/job-1".into(),
            reason: "it has uncommitted changes".to_owned(),
        }
    }

    #[test]
    fn a_finished_job_is_done_on_its_branch_at_its_head() {
        let agent = Agent::Finished(Finished {
            is_error: false,
            text: "All done.".to_owned(),
        });

        assert_eq!(
            conclude(
                &start(),
                agent,
                Ok("abc".to_owned()),
                None,
                &Cleanup::Removed,
                &secrets(),
                None
            ),
            Outcome::Done {
                branch: "kanban/1".to_owned(),
                head: "abc".to_owned(),
                summary: "All done.".to_owned(),
                usage: None,
            }
        );
    }

    #[test]
    fn a_failed_push_turns_a_finished_job_into_a_failure_with_the_token_masked_and_the_note() {
        let mut secrets = secrets();

        secrets.hide("ghp_supersecret");

        let agent = Agent::Finished(Finished {
            is_error: false,
            text: "All done.".to_owned(),
        });

        let outcome = conclude(
            &start(),
            agent,
            Ok("abc".to_owned()),
            Some("pushing kanban/1 to https://forge failed: denied for ghp_supersecret".to_owned()),
            &kept(),
            &secrets,
            None,
        );

        let Outcome::Failed(message) = outcome else {
            panic!("not failed");
        };

        assert!(message.contains("All done."));
        assert!(message.starts_with("pushing kanban/1 to https://forge failed: denied for ***"));
        assert!(!message.contains("ghp_supersecret"));
        assert!(message.contains("uncommitted changes"));
    }

    #[test]
    fn a_kept_worktree_is_named_in_the_summary() {
        let agent = Agent::Finished(Finished {
            is_error: false,
            text: "All done.".to_owned(),
        });

        let Outcome::Done { summary, .. } =
            conclude(&start(), agent, Ok("abc".to_owned()), None, &kept(), &secrets(), None)
        else {
            panic!("not done");
        };

        assert!(summary.starts_with("All done."));
        assert!(summary.contains("/work/job-1"));
        assert!(summary.contains("uncommitted changes"));
    }

    #[test]
    fn an_error_result_fails_the_job_with_its_text() {
        let agent = Agent::Finished(Finished {
            is_error: true,
            text: "Claude Code ended with error_max_turns".to_owned(),
        });

        assert_eq!(
            conclude(
                &start(),
                agent,
                Ok("abc".to_owned()),
                None,
                &Cleanup::Removed,
                &secrets(),
                None
            ),
            Outcome::Failed("Claude Code ended with error_max_turns".to_owned())
        );
    }

    #[test]
    fn exit_without_a_result_fails_with_the_stderr_tail() {
        let agent = Agent::NoResult {
            status: None,
            stderr: "boom: not logged in\n".to_owned(),
        };

        let Outcome::Failed(message) = conclude(
            &start(),
            agent,
            Ok("abc".to_owned()),
            None,
            &Cleanup::Removed,
            &secrets(),
            None,
        ) else {
            panic!("not failed");
        };

        assert!(message.contains("without a result"));
        assert!(message.ends_with("boom: not logged in"));
    }

    #[test]
    fn an_over_budget_job_fails_naming_the_spent_and_the_limit() {
        assert_eq!(
            conclude(
                &start(),
                Agent::OverBudget {
                    spent: 0.62,
                    limit: 0.5
                },
                Ok("abc".to_owned()),
                None,
                &Cleanup::Removed,
                &secrets(),
                None
            ),
            Outcome::Failed("the job's cost budget is spent: $0.6200 of $0.5000".to_owned())
        );
    }

    #[test]
    fn a_timeout_names_the_limit_and_a_cancel_reports_nothing() {
        assert_eq!(
            conclude(
                &start(),
                Agent::TimedOut,
                Err("x".to_owned()),
                None,
                &Cleanup::Removed,
                &secrets(),
                None
            ),
            Outcome::Failed("the job timed out after 1800 s".to_owned())
        );
        assert_eq!(
            conclude(
                &start(),
                Agent::Cancelled,
                Err("x".to_owned()),
                None,
                &Cleanup::Removed,
                &secrets(),
                None
            ),
            Outcome::Cancelled
        );
    }
}

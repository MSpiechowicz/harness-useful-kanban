//! The whole v0 loop with no real Claude: the daemon and the runner run in this process, `fake-claude` stands in for
//! the CLI, and a temporary git repository is the project. A ticket goes to the dev station, a job is dispatched, the
//! runner works it in a worktree, and the result is a commit on `kanban/<ticket>`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use harness_useful_kanban::AppState;
use harness_useful_kanban::events::{EventHub, Shutdown};
use harness_useful_kanban::model::{Job, JobEventNotice, JobState};
use harness_useful_kanban::project::Project;
use harness_useful_kanban::squad::{RoleConfig, Squad};
use harness_useful_kanban::store::{Actor, Store};
use harness_useful_kanban_protocol::{Effort, Station};
use harness_useful_runner::{DaemonUrl, Floor, Settings, TokenSource};
use tempfile::TempDir;
use tokio::sync::{broadcast, oneshot};
use tokio::time::{sleep, timeout};

const TOKEN: &str = "5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e";

const WAIT: Duration = Duration::from_secs(30);

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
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

/// A daemon, a runner connected to it and a repository, all in this process.
struct World {
    store: Store,
    repo: PathBuf,
    work_dir: PathBuf,
    live: broadcast::Receiver<std::sync::Arc<JobEventNotice>>,
    stop: Option<oneshot::Sender<()>>,
    _dir: TempDir,
}

impl World {
    async fn start() -> Self {
        Self::start_with(|_, _| {}).await
    }

    /// A world whose backend role has two seats and whose runner takes two jobs at once (`--slots 2`).
    async fn start_two_seats() -> Self {
        let squad = Squad {
            backend: RoleConfig {
                model: Some("opus".to_owned()),
                effort: Some(Effort::High),
                seats: 2,
                ..RoleConfig::default()
            },
            ..Squad::default()
        };

        Self::start_full(|_, _| {}, squad, "/no/such/docker", 2, Vec::new()).await
    }

    /// A world whose backend role has a cost budget below what the fake agent reports (0.01 USD).
    async fn start_with_tiny_budget() -> Self {
        let mut squad = Squad::default();
        squad.backend.limits = harness_useful_kanban_protocol::runner::Limits {
            timeout_secs: 1800,
            max_cost_usd: Some(0.005),
        };

        Self::start_full(|_, _| {}, squad, "/no/such/docker", 1, Vec::new()).await
    }

    /// A world whose backend role requires the `gpu` label and whose runner advertises it.
    async fn start_with_label() -> Self {
        let mut squad = Squad::default();
        squad.backend.requires = vec!["gpu".to_owned()];

        Self::start_full(|_, _| {}, squad, "/no/such/docker", 1, vec!["gpu".to_owned()]).await
    }

    /// A world whose backend role runs its jobs in a docker container of `fake:latest`, with `fake-docker` as the
    /// docker program.
    #[cfg(unix)]
    async fn start_docker() -> Self {
        let squad = Squad {
            backend: RoleConfig {
                model: Some("opus".to_owned()),
                effort: Some(Effort::High),
                runtime: harness_useful_kanban_protocol::Runtime::Docker {
                    image: "fake:latest".to_owned(),
                },
                ..RoleConfig::default()
            },
            ..Squad::default()
        };

        Self::start_full(|_, _| {}, squad, env!("CARGO_BIN_EXE_fake-docker"), 1, Vec::new()).await
    }

    /// Like [`World::start_docker`], but `docker` is a program that answers only while `docker_up` exists, and the
    /// runner re-checks what it offers every 100 ms.
    #[cfg(unix)]
    async fn start_docker_later(docker: &Path) -> Self {
        let squad = Squad {
            backend: RoleConfig {
                runtime: harness_useful_kanban_protocol::Runtime::Docker {
                    image: "fake:latest".to_owned(),
                },
                ..RoleConfig::default()
            },
            ..Squad::default()
        };

        Self::start_rechecking(
            |_, _| {},
            squad,
            docker.to_str().unwrap(),
            1,
            Vec::new(),
            Duration::from_millis(100),
        )
        .await
    }

    /// Like [`World::start`], but the backend role gets `E2E_SECRET` resolved from the runner's own
    /// `E2E_RUNNER_SECRET` (design 9).
    async fn start_with_secrets() -> Self {
        let mut squad = Squad {
            backend: RoleConfig {
                model: Some("opus".to_owned()),
                effort: Some(Effort::High),
                ..RoleConfig::default()
            },
            ..Squad::default()
        };
        squad.backend.env =
            std::collections::BTreeMap::from([("E2E_SECRET".to_owned(), "env://E2E_RUNNER_SECRET".to_owned())]);

        Self::start_full(|_, _| {}, squad, "/no/such/docker", 1, Vec::new()).await
    }

    /// Like [`World::start`], but the backend role references a secret the runner cannot resolve.
    async fn start_with_broken_secret() -> Self {
        let mut squad = Squad {
            backend: RoleConfig {
                model: Some("opus".to_owned()),
                effort: Some(Effort::High),
                ..RoleConfig::default()
            },
            ..Squad::default()
        };
        squad.backend.env =
            std::collections::BTreeMap::from([("E2E_BROKEN".to_owned(), "env://E2E_MISSING".to_owned())]);

        Self::start_full(|_, _| {}, squad, "/no/such/docker", 1, Vec::new()).await
    }

    /// Like [`World::start`], with `before` called on the work folder and the repository once they exist and before
    /// the runner starts.
    async fn start_with(before: impl FnOnce(&Path, &Path)) -> Self {
        let squad = Squad {
            backend: RoleConfig {
                model: Some("opus".to_owned()),
                effort: Some(Effort::High),
                ..RoleConfig::default()
            },
            ..Squad::default()
        };

        // No docker on purpose: these worlds expect a process-only runner.
        Self::start_full(before, squad, "/no/such/docker", 1, Vec::new()).await
    }

    async fn start_full(
        before: impl FnOnce(&Path, &Path),
        squad: Squad,
        docker: &str,
        slots: u32,
        labels: Vec<String>,
    ) -> Self {
        Self::start_rechecking(before, squad, docker, slots, labels, Duration::ZERO).await
    }

    /// Like [`World::start_full`], with the runner asking again every `recheck` what it offers.
    async fn start_rechecking(
        before: impl FnOnce(&Path, &Path),
        squad: Squad,
        docker: &str,
        slots: u32,
        labels: Vec<String>,
        recheck: Duration,
    ) -> Self {
        let dir = TempDir::new().unwrap();
        let repo = dir.path().join("repo");
        let work_dir = dir.path().join("work");
        std::fs::create_dir(&repo).unwrap();

        git(&repo, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(repo.join("README.md"), "# app\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "--quiet", "-m", "first"]);
        let store = Store::open(
            &dir.path().join("kanban.sqlite3"),
            EventHub::new(),
            squad,
            Project::default(),
        )
        .unwrap();
        let live = store.subscribe_job_events();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = AppState::new(store.clone(), TOKEN.to_owned(), addr, Shutdown::new()).with_project(Project {
            repo: Some(repo.clone()),
            base_ref: "HEAD".to_owned(),
            ..Project::default()
        });

        tokio::spawn(async move { axum::serve(listener, harness_useful_kanban::app(state)).await });

        before(&work_dir, &repo);

        let (stop, stopped) = oneshot::channel::<()>();
        let settings = Settings {
            id: None,
            daemon: DaemonUrl::parse(&format!("http://{addr}")).unwrap(),
            token: TokenSource::Value(TOKEN.to_owned()),
            codex: "/missing-codex".into(),
            claude: env!("CARGO_BIN_EXE_fake-claude").into(),
            docker: docker.into(),
            slots,
            recheck,
            labels,
            work_dir: work_dir.clone(),
            floor: Floor::default(),
            // What a real runner would have: its own secrets next to what the agent needs.
            env: vec![
                ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
                ("HARNESS_KANBAN_TOKEN".into(), TOKEN.into()),
                ("ANTHROPIC_API_KEY".into(), "fake-key".into()),
                ("UNLISTED_SECRET".into(), "hunter2".into()),
                ("E2E_RUNNER_SECRET".into(), "s3cr3t-value".into()),
            ],
        };

        tokio::spawn(harness_useful_runner::run(settings, async move {
            let _ = stopped.await;
        }));

        Self {
            store,
            repo,
            work_dir,
            live,
            stop: Some(stop),
            _dir: dir,
        }
    }

    /// A ticket at the dev station with a job queued for it.
    async fn dispatch(&self, title: &str, description: &str) -> Job {
        let ticket = self
            .store
            .create_ticket(Actor::User, title.to_owned(), description.to_owned())
            .await
            .unwrap();
        self.store
            .move_ticket(Actor::User, ticket.summary.id, Station::Dev)
            .await
            .unwrap();

        self.store
            .dispatch_job(Actor::User, ticket.summary.id, None)
            .await
            .unwrap()
    }

    /// The next live event of `job` that matches `wanted`, with the job's state at that moment.
    async fn live_event(&mut self, job: i64, wanted: impl Fn(&JobEventNotice) -> bool) -> (JobEventNotice, JobState) {
        let found = timeout(WAIT, async {
            loop {
                let notice = self.live.recv().await.expect("the event stream ended");

                if notice.row.job_id == job && wanted(&notice) {
                    return (*notice).clone();
                }
            }
        })
        .await
        .expect("the event did not arrive");

        let state = self.store.job(job).await.unwrap().state;

        (found, state)
    }

    async fn until_finished(&self, job: i64) -> Job {
        timeout(WAIT, async {
            loop {
                let job = self.store.job(job).await.unwrap();

                if !matches!(job.state, JobState::Queued | JobState::Running) {
                    return job;
                }

                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the job did not finish")
    }

    async fn messages(&self, job: i64) -> Vec<String> {
        self.store
            .job_events(job, None, 100)
            .await
            .unwrap()
            .items
            .iter()
            .filter(|row| row.kind == "message")
            .filter_map(|row| row.data["text"].as_str().map(str::to_owned))
            .collect()
    }

    /// The job folders left in the work folder; the runner's own folders (`.pids`, ...) are not among them.
    fn worktrees(&self) -> Vec<String> {
        std::fs::read_dir(&self.work_dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .filter(|name| !name.starts_with('.'))
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

#[tokio::test]
async fn a_dispatched_job_ends_as_a_commit_with_both_trailers_on_the_ticket_branch() {
    let mut world = World::start().await;
    let job = world.dispatch("Add a login page", "With a form.").await;
    let ticket = job.ticket_id;
    let branch = format!("kanban/{ticket}");

    // The first thing the agent says reaches the board while the job still runs.
    let (event, state) = world.live_event(job.id, |_| true).await;

    assert_eq!(event.row.kind, "progress");
    assert_eq!(event.ticket_id, ticket);
    assert_eq!(state, JobState::Running);

    let done = world.until_finished(job.id).await;

    assert_eq!(done.state, JobState::Done, "{:?}", done.result);
    assert_eq!(done.branch.as_deref(), Some(branch.as_str()));
    assert!(done.result.as_deref().unwrap().contains("committed the fake change"));

    let head = git(&world.repo, &["rev-parse", &branch]);

    assert_eq!(done.head.as_deref(), Some(head.as_str()));

    let message = git(&world.repo, &["log", "-1", "--format=%B", &branch]);

    assert!(message.contains(&format!("Kanban-Ticket: #{ticket}")), "{message}");
    assert!(message.contains(&format!("Kanban-Job: {}", job.key)), "{message}");

    // The commit is on top of the project's history, and the clean worktree is gone.
    assert_eq!(git(&world.repo, &["rev-list", "--count", &branch]), "2");
    assert!(world.worktrees().is_empty(), "{:?}", world.worktrees());
}

// Unix host paths in the mounts; the Docker runtime on Windows is an open backlog item.

#[cfg(unix)]
#[tokio::test]
async fn a_docker_job_runs_in_a_container_with_the_worktree_mounted_and_is_cleaned_up_afterwards() {
    let world = World::start_docker().await;
    let job = world.dispatch("Add a login page", "With a form.").await;
    let ticket = job.ticket_id;
    let branch = format!("kanban/{ticket}");

    let done = world.until_finished(job.id).await;

    assert_eq!(done.state, JobState::Done, "{:?}", done.result);
    assert_eq!(done.branch.as_deref(), Some(branch.as_str()));

    // The agent ran inside the container, in the mounted worktree: the commit is on the ticket's branch.
    let head = git(&world.repo, &["rev-parse", &branch]);

    assert_eq!(done.head.as_deref(), Some(head.as_str()));

    let message = git(&world.repo, &["log", "-1", "--format=%B", &branch]);

    assert!(message.contains(&format!("Kanban-Ticket: #{ticket}")), "{message}");
    assert!(message.contains(&format!("Kanban-Job: {}", job.key)), "{message}");

    // The container got the role's model and the allowlisted environment, never the runner's secrets.
    let messages = world.messages(job.id).await;
    let argv = messages.iter().find(|text| text.starts_with("argv: ")).unwrap();

    assert!(argv.contains("--model opus"), "{argv}");
    assert!(argv.contains("--effort high"), "{argv}");

    let env = messages.iter().find(|text| text.starts_with("env: ")).unwrap();

    assert!(env.contains("PATH"), "{env}");
    assert!(env.contains("ANTHROPIC_API_KEY"), "{env}");
    assert!(env.contains("HOME"), "{env}");
    // The job's scoped MCP token reaches the agent (design 6); the runner's own token never does.
    assert!(env.contains("HARNESS_KANBAN_JOB_TOKEN"), "{env}");
    assert!(!env.contains("HARNESS_KANBAN_TOKEN"), "{env}");
    assert!(!env.contains("UNLISTED_SECRET"), "{env}");

    // The container was removed after the job, and the per-job home folder went with it; the worktree was clean.
    let log = std::fs::read_to_string(world.work_dir.join(".docker-log")).unwrap();
    let name = format!("harness-kanban-job-{}", job.id);

    assert!(log.contains(&format!("run {name}")), "{log}");
    assert!(log.contains(&format!("rm -f {name}")), "{log}");
    assert!(
        std::fs::read_dir(world.work_dir.join(".homes"))
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(true),
        "the per-job home folder should be gone"
    );
    assert!(world.worktrees().is_empty(), "{:?}", world.worktrees());
}

#[cfg(unix)]
#[tokio::test]
async fn a_docker_job_queued_while_docker_is_down_runs_once_docker_comes_up_without_restarting_the_runner() {
    use std::os::unix::fs::PermissionsExt;

    use harness_useful_kanban::model::Waiting;
    use harness_useful_kanban_protocol::RuntimeKind;

    // A docker that answers only while `docker-up` exists, and is `fake-docker` then.
    let switch = TempDir::new().unwrap();
    let docker_up = switch.path().join("docker-up");
    let docker = switch.path().join("docker");
    std::fs::write(
        &docker,
        format!(
            "#!/bin/sh\n[ -e '{}' ] || exit 1\nexec '{}' \"$@\"\n",
            docker_up.display(),
            env!("CARGO_BIN_EXE_fake-docker")
        ),
    )
    .unwrap();
    std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();

    let world = World::start_docker_later(&docker).await;
    let job = world.dispatch("Add a login page", "With a form.").await;

    // The runner is connected, but offers no docker: the job waits, and the board says why.
    let waiting = timeout(WAIT, async {
        loop {
            let waiting = world.store.waiting(0).await.unwrap();
            let reason = waiting
                .iter()
                .find(|entry| entry.job_id == job.id)
                .map(|entry| entry.reason.clone());

            if let Some(reason @ Waiting::NoRuntime { .. }) = reason {
                return reason;
            }

            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the job never waited for docker");

    assert_eq!(
        waiting,
        Waiting::NoRuntime {
            runtime: RuntimeKind::Docker
        }
    );
    assert_eq!(world.store.job(job.id).await.unwrap().state, JobState::Queued);

    std::fs::write(&docker_up, "").unwrap();

    let done = world.until_finished(job.id).await;

    assert_eq!(done.state, JobState::Done, "{:?}", done.result);
}

#[tokio::test]
async fn the_agent_runs_with_the_roles_model_and_effort_and_without_the_runners_secrets() {
    let world = World::start().await;
    let job = world.dispatch("Check the environment", "").await;

    let done = world.until_finished(job.id).await;
    let messages = world.messages(job.id).await;

    assert_eq!(done.state, JobState::Done, "{:?}", done.result);

    let argv = messages.iter().find(|text| text.starts_with("argv: ")).unwrap();

    assert!(argv.contains("--model opus"), "{argv}");
    assert!(argv.contains("--effort high"), "{argv}");
    assert!(argv.contains("--permission-mode acceptEdits"), "{argv}");
    assert!(argv.contains("--strict-mcp-config"), "{argv}");
    assert!(argv.contains("--settings"), "{argv}");

    let env = messages.iter().find(|text| text.starts_with("env: ")).unwrap();

    assert!(env.contains("PATH"), "{env}");
    assert!(env.contains("ANTHROPIC_API_KEY"), "{env}");
    // The job's scoped MCP token reaches the agent (design 6); the runner's own token never does.
    assert!(env.contains("HARNESS_KANBAN_JOB_TOKEN"), "{env}");
    assert!(!env.contains("HARNESS_KANBAN_TOKEN"), "{env}");
    assert!(!env.contains("UNLISTED_SECRET"), "{env}");
}

#[tokio::test]
async fn a_cancelled_job_leaves_no_process_behind_and_the_runner_takes_the_next_job() {
    let mut world = World::start().await;
    let job = world.dispatch("Sleep", "fake-claude: sleep").await;

    let (event, state) = world
        .live_event(job.id, |notice| {
            notice.row.data["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("pids "))
        })
        .await;
    let pids: Vec<u32> = event.row.data["text"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .skip(1)
        .map(|pid| pid.parse().unwrap())
        .collect();

    assert_eq!(state, JobState::Running);
    assert_eq!(pids.len(), 2);
    assert!(
        pids.iter().all(|pid| alive(*pid)),
        "the agent and its child should be running"
    );

    world.store.cancel_job(Actor::User, job.id).await.unwrap();

    // The runner kills the process group within 6 seconds.
    let gone = timeout(Duration::from_secs(6), async {
        while pids.iter().any(|pid| alive(*pid)) {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await;

    assert!(gone.is_ok(), "a process of the cancelled job is still running");
    assert_eq!(world.store.job(job.id).await.unwrap().state, JobState::Cancelled);

    // The seat and the slot are free again.
    let next = world.dispatch("After the cancel", "").await;

    assert_eq!(world.until_finished(next.id).await.state, JobState::Done);

    // Only the cancelled job's worktree could be left over, and it was clean.
    assert!(world.worktrees().is_empty(), "{:?}", world.worktrees());
}

#[tokio::test]
async fn two_seats_and_two_slots_run_two_jobs_of_a_role_at_once() {
    let world = World::start_two_seats().await;
    let a = world.dispatch("Sleep A", "fake-claude: sleep").await;
    let b = world.dispatch("Sleep B", "fake-claude: sleep").await;

    // Both jobs reach running — on the role's two seats — because the runner advertised two slots.
    for id in [a.id, b.id] {
        timeout(WAIT, async {
            loop {
                if matches!(world.store.job(id).await.unwrap().state, JobState::Running) {
                    return;
                }

                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the job did not start");
    }

    let seat_a = world.store.job(a.id).await.unwrap().seat;
    let seat_b = world.store.job(b.id).await.unwrap().seat;

    assert_eq!(seat_a.as_deref(), Some("backend-1"));
    assert_eq!(seat_b.as_deref(), Some("backend-2"));

    // Both agents run at once: two pid records in the work folder (the store says running at claim time,
    // before the runner has spawned, so wait for the records).
    let records = || {
        std::fs::read_dir(world.work_dir.join(".pids"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    };

    timeout(WAIT, async {
        while records() < 2 {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("both agents should be running and recorded");

    assert_eq!(records(), 2);

    world.store.cancel_job(Actor::User, a.id).await.unwrap();
    world.store.cancel_job(Actor::User, b.id).await.unwrap();

    for id in [a.id, b.id] {
        assert_eq!(world.until_finished(id).await.state, JobState::Cancelled);
    }

    // The store says cancelled as soon as the cancel is recorded; the runner removes the clean worktrees
    // after its agents die, so wait for that.
    timeout(WAIT, async {
        while !world.worktrees().is_empty() {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the cancelled jobs' worktrees should be removed");
}

#[tokio::test]
async fn a_job_whose_role_requires_a_label_runs_on_a_runner_that_has_it() {
    let world = World::start_with_label().await;
    let job = world.dispatch("Add a login page", "With a form.").await;

    let done = world.until_finished(job.id).await;

    assert_eq!(done.state, JobState::Done, "{:?}", done.result);
    assert_eq!(done.seat.as_deref(), Some("backend-1"));
}

#[tokio::test]
async fn a_job_over_its_cost_budget_fails_and_names_the_amounts() {
    let world = World::start_with_tiny_budget().await;
    let job = world.dispatch("Expensive", "").await;

    let failed = world.until_finished(job.id).await;

    assert_eq!(failed.state, JobState::Failed);

    let reason = failed.result.unwrap();

    assert!(reason.contains("cost budget is spent"), "{reason}");
    assert!(reason.contains("$0.0100 of $0.0050"), "{reason}");
}

// Unix host paths in the mounts; the Docker runtime on Windows is an open backlog item.

#[cfg(unix)]
#[tokio::test]
async fn a_cancelled_docker_job_kills_the_agent_and_removes_the_container() {
    let mut world = World::start_docker().await;
    let job = world.dispatch("Sleep", "fake-claude: sleep").await;

    let (event, state) = world
        .live_event(job.id, |notice| {
            notice.row.data["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("pids "))
        })
        .await;
    let pids: Vec<u32> = event.row.data["text"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .skip(1)
        .map(|pid| pid.parse().unwrap())
        .collect();

    assert_eq!(state, JobState::Running);
    assert!(pids.iter().all(|pid| alive(*pid)));

    world.store.cancel_job(Actor::User, job.id).await.unwrap();

    // The agent's process group dies with the cancel.
    let gone = timeout(Duration::from_secs(6), async {
        while pids.iter().any(|pid| alive(*pid)) {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await;

    assert!(gone.is_ok(), "a process of the cancelled job is still running");
    assert_eq!(world.store.job(job.id).await.unwrap().state, JobState::Cancelled);

    // The container the killed `docker run` client could not remove itself is removed by the runner — the
    // removal runs after the processes die, so wait for its log line.
    let name = format!("harness-kanban-job-{}", job.id);
    let log_path = world.work_dir.join(".docker-log");
    let removed = timeout(Duration::from_secs(6), async {
        loop {
            if let Ok(log) = std::fs::read_to_string(&log_path)
                && log.contains(&format!("rm -f {name}"))
            {
                return;
            }

            sleep(Duration::from_millis(50)).await;
        }
    })
    .await;

    assert!(
        removed.is_ok(),
        "the container was not removed: {:?}",
        std::fs::read_to_string(&log_path)
    );
}

#[tokio::test]
async fn an_agent_that_exits_without_a_result_fails_the_job_with_its_stderr() {
    let world = World::start().await;
    let job = world.dispatch("Not logged in", "fake-claude: silent").await;

    let failed = world.until_finished(job.id).await;

    assert_eq!(failed.state, JobState::Failed);

    let reason = failed.result.unwrap();

    assert!(reason.contains("without a result"), "{reason}");
    assert!(reason.contains("fake claude: not logged in"), "{reason}");
}

#[tokio::test]
async fn an_error_result_fails_the_job_with_the_agents_words() {
    let world = World::start().await;
    let job = world.dispatch("Give up", "fake-claude: error").await;

    let failed = world.until_finished(job.id).await;

    assert_eq!(failed.state, JobState::Failed);
    assert_eq!(failed.result.as_deref(), Some("the fake agent gave up"));
}

/// The group of an agent that sleeps, started the way a runner starts one, whose runner is gone.
#[cfg(target_os = "linux")]
fn orphan(work_dir: &Path) -> (std::process::Child, Vec<u32>) {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    let mut agent = Command::new(env!("CARGO_BIN_EXE_fake-claude"))
        .args(["-p", "--output-format", "stream-json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()
        .unwrap();

    let mut stdin = agent.stdin.take().unwrap();
    stdin.write_all(b"fake-claude: sleep\n").unwrap();
    drop(stdin);

    let line = BufReader::new(agent.stdout.take().unwrap())
        .lines()
        .map(Result::unwrap)
        .find(|line| line.contains("pids "))
        .unwrap();
    let pids: Vec<u32> = line
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|number| number.parse().ok())
        .collect();

    // The runner that started it died: its process id is one nobody has.
    harness_useful_runner::pids::write_record(work_dir, pids[0], i32::MAX as u32).unwrap();

    (agent, pids)
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_new_runner_kills_the_agents_a_dead_runner_left_running() {
    use std::os::unix::process::ExitStatusExt;

    let mut orphaned = None;
    let world = World::start_with(|work_dir, _| {
        std::fs::create_dir_all(work_dir).unwrap();
        orphaned = Some(orphan(work_dir));
    })
    .await;
    let (mut agent, left) = orphaned.unwrap();

    assert_eq!(left.len(), 2);

    // The fake and its child die with the sweep at the start of the runner.
    let gone = timeout(Duration::from_secs(6), async {
        while left.iter().any(|pid| alive(*pid)) {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await;

    assert!(gone.is_ok(), "an agent of the dead runner is still running");
    assert_eq!(agent.wait().unwrap().signal(), Some(9));
    assert!(
        std::fs::read_dir(world.work_dir.join(".pids"))
            .unwrap()
            .next()
            .is_none(),
        "the record of the dead runner's agent is still there"
    );
}

#[tokio::test]
async fn a_running_job_is_recorded_for_the_next_runner_and_the_record_goes_with_the_job() {
    let mut world = World::start().await;
    let job = world.dispatch("Sleep", "fake-claude: sleep").await;

    world
        .live_event(job.id, |notice| {
            notice.row.data["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("pids "))
        })
        .await;

    let records = || std::fs::read_dir(world.work_dir.join(".pids")).unwrap().count();

    assert_eq!(records(), 1);

    world.store.cancel_job(Actor::User, job.id).await.unwrap();

    timeout(Duration::from_secs(6), async {
        while records() > 0 {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the record of the cancelled job is still there");
}

/// A worktree on `branch` under `work_dir`, as a job that was aborted leaves it.
fn leftover(work_dir: &Path, repo: &Path, branch: &str) -> PathBuf {
    std::fs::create_dir_all(work_dir).unwrap();

    let path = work_dir.join("job-0-0");

    git(
        repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            branch,
            path.to_str().unwrap(),
            "HEAD",
        ],
    );

    path
}

#[tokio::test]
async fn a_clean_worktree_an_aborted_job_left_on_the_branch_does_not_block_the_next_job() {
    let mut stale = PathBuf::new();
    let world = World::start_with(|work_dir, repo| stale = leftover(work_dir, repo, "kanban/1")).await;
    let job = world.dispatch("Retry", "").await;

    let done = world.until_finished(job.id).await;

    assert_eq!(done.state, JobState::Done, "{:?}", done.result);
    assert!(!stale.exists());
}

#[tokio::test]
async fn a_dirty_worktree_an_aborted_job_left_on_the_branch_fails_the_next_job_naming_it() {
    let mut stale = PathBuf::new();
    let world = World::start_with(|work_dir, repo| {
        stale = leftover(work_dir, repo, "kanban/1");
        std::fs::write(stale.join("wip.txt"), "uncommitted").unwrap();
    })
    .await;
    let job = world.dispatch("Retry", "").await;

    let failed = world.until_finished(job.id).await;
    let reason = failed.result.unwrap();

    assert_eq!(failed.state, JobState::Failed);
    // The message names the stale worktree; compare branch and folder name, not the path formatting,
    // which differs per platform (git prints forward slashes and resolved names).
    assert!(
        reason.contains("kanban/1") && reason.contains("job-0-0"),
        "the failure should name the stale worktree: {reason}"
    );
    assert!(stale.join("wip.txt").exists());
}

/// True while the process exists and is not a zombie waiting to be reaped.
fn alive(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            return false;
        };

        // `pid (name) state ...`; the name may hold spaces and parentheses, so look after the last one.
        let state = stat.rsplit_once(')').map_or("", |(_, rest)| rest.trim_start());

        !state.starts_with('Z')
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let Ok(pid) = i32::try_from(pid) else {
            return false;
        };

        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
    }

    #[cfg(windows)]
    {
        let output = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .unwrap();

        String::from_utf8_lossy(&output.stdout).contains(&pid.to_string())
    }
}

#[tokio::test]
async fn a_job_gets_its_roles_secret_reference_resolved_into_the_agents_environment() {
    let world = World::start_with_secrets().await;
    let job = world.dispatch("Use the database", "").await;

    let done = world.until_finished(job.id).await;
    assert_eq!(done.state, JobState::Done, "{:?}", done.result);

    // The reference was resolved on the runner: the agent sees E2E_SECRET, never the runner's own variable name
    // or the value through any other channel (design 9).
    let messages = world.messages(job.id).await;
    let env = messages.iter().find(|text| text.starts_with("env: ")).unwrap();

    assert!(env.contains("E2E_SECRET"), "{env}");
    assert!(!env.contains("E2E_RUNNER_SECRET"), "{env}");
    assert!(!env.contains("HARNESS_KANBAN_TOKEN"), "{env}");
}

#[tokio::test]
async fn a_job_whose_secret_reference_cannot_be_resolved_fails_before_the_agent_starts() {
    let world = World::start_with_broken_secret().await;
    let job = world.dispatch("Needs a missing secret", "").await;

    let done = world.until_finished(job.id).await;

    assert_eq!(done.state, JobState::Failed, "{:?}", done.result);
    let message = done.result.as_deref().unwrap();
    assert!(message.contains("env://E2E_MISSING"), "{message}");
    assert!(message.contains("E2E_BROKEN"), "{message}");

    // The agent never ran: no environment was logged.
    let messages = world.messages(job.id).await;
    assert!(!messages.iter().any(|text| text.starts_with("env: ")), "{messages:?}");
}

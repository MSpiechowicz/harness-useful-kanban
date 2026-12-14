//! The runner connection: `GET /runner` upgrades to a WebSocket that a runner uses to take jobs.
//!
//! The runner speaks first (`hello`, within [`HELLO_TIMEOUT`]); the daemon answers `welcome`, or `refusal` and closes
//! when it cannot speak the runner's protocol. From then on one task per connection hands the runner the oldest
//! queued job it can run (see [`crate::store::Store::claim_next`]) whenever a slot is free, forwards the cancellation
//! of a job it owns, and stores the events and the end of its jobs. When the connection drops, the jobs it owned
//! fail: nothing is left running that nobody can report.
//!
//! Each connection also has a row in the `runners` table for as long as it lasts: what the runner offers (its hello,
//! replaced by each `capabilities` message), how many jobs it runs, and when it was last seen. A heartbeat touches the
//! row and looks for work again, so a job queued on another daemon that shares the database is picked up too.
//!
//! The guard in [`crate::auth`] has already checked the `Host`, refused any `Origin` and required the bearer token.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::response::Response;
use harness_useful_kanban_protocol::handshake::is_valid_label;
use harness_useful_kanban_protocol::{
    Capabilities, DaemonMessage, DaemonWelcome, Harness, JobStart, Role, RunnerHello, RunnerMessage, Runtime,
    RuntimeKind, TicketBrief, negotiate,
};
use serde_json::Value;
use tokio::sync::{broadcast, watch};
use tokio::time::{Instant, MissedTickBehavior, interval_at, timeout};

use crate::VERSION;
use crate::model::{ActivityEvent, Job};
use crate::state::AppState;
use crate::store::{Claimed, JobOutcome, RunnerOffer, StoreError};

/// Where a runner connects.
pub const PATH: &str = "/runner";

/// How long a new connection may take to send `hello`.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

/// How often a connection touches its row in `runners` and looks for work.
pub const RUNNER_HEARTBEAT: Duration = Duration::from_secs(30);

/// How long a row in `runners` may go untouched before its runner no longer counts as connected: three heartbeats.
pub const RUNNER_STALE: Duration = Duration::from_secs(90);

/// The largest message either side may send, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024;

/// Why a job fails when a runner takes it and the config names no repository.
pub const NO_REPO: &str = "set [project] repo in the config";

/// Why a job fails when its API-forge project has no `repo` and no https clone URL can be derived from the forge's
/// `api`.
pub const NO_CLONE_URL: &str = "the project has no `repo`, and no https clone URL follows from its forge `api` (https, with `/api/…` in the path); set `repo`";

/// The longest `result` stored for a job, in bytes.
const MAX_RESULT_BYTES: usize = 16 * 1024;

/// The longest `head` stored for a job, in bytes.
const MAX_HEAD_BYTES: usize = 128;

/// How long to wait for the peer's answer to our close frame.
const CLOSE_WAIT: Duration = Duration::from_secs(2);

/// The `type` of every message a runner sends; a message of another type comes from a newer protocol minor.
const KNOWN_TYPES: [&str; 5] = ["hello", "event", "done", "error", "capabilities"];

/// The `type` of every job event a runner sends; an event of another type comes from a newer protocol minor.
const KNOWN_EVENT_KINDS: [&str; 5] = ["progress", "tool", "message", "usage", "ask"];

/// True for `/runner` and anything under it.
pub fn is_runner_path(path: &str) -> bool {
    path == PATH || path.strip_prefix(PATH).is_some_and(|rest| rest.starts_with('/'))
}

/// `GET /runner`: the WebSocket upgrade.
pub async fn upgrade(State(state): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade
        .max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| connection(socket, state))
}

async fn connection(mut socket: WebSocket, state: AppState) {
    let Some(hello) = accept(&mut socket, &state).await else {
        return;
    };

    let id = match crate::auth::new_session_id() {
        Ok(id) => id,
        Err(error) => {
            tracing::error!("cannot make an id for a runner connection: {error}");
            close(&mut socket, close_code::ERROR, "cannot make a connection id").await;

            return;
        }
    };

    let mut session = Session::new(socket, state, id, &hello);

    session.run().await;
    session.disconnected().await;
}

/// Waits for `hello` and answers it. None when the connection must end: the runner was slow, spoke out of turn or
/// speaks a protocol the daemon refuses.
async fn accept(socket: &mut WebSocket, state: &AppState) -> Option<RunnerHello> {
    let first = match timeout(state.hello_timeout, first_text(socket)).await {
        Ok(Some(text)) => text,
        Ok(None) => return None,
        Err(_) => {
            close(socket, close_code::POLICY, "no hello in time").await;
            return None;
        }
    };

    let Some(RunnerMessage::Hello(hello)) = parse_runner_message(&first) else {
        close(socket, close_code::POLICY, "the first message must be hello").await;
        return None;
    };

    if let Some(id) = &hello.id
        && !harness_useful_kanban_protocol::handshake::is_valid_label(id)
    {
        close(socket, close_code::POLICY, "the runner id is not a valid id").await;
        return None;
    }

    match negotiate(hello.protocol, VERSION) {
        Ok(protocol) => {
            let welcome = DaemonMessage::Welcome(DaemonWelcome {
                protocol,
                daemon_version: VERSION.to_owned(),
            });

            send(socket, &welcome).await.ok()?;

            Some(hello)
        }
        Err(refusal) => {
            let reason = "protocol version refused";

            if send(socket, &DaemonMessage::Refusal(refusal)).await.is_ok() {
                close(socket, close_code::POLICY, reason).await;
            }

            None
        }
    }
}

/// Reads a runner message, leaving out the runtime names of a hello or a capabilities message that this daemon does
/// not know (a newer protocol minor may add some); the known ones stay.
fn parse_runner_message(text: &str) -> Option<RunnerMessage> {
    let mut value = serde_json::from_str::<Value>(text).ok()?;

    if matches!(
        value.get("type").and_then(Value::as_str),
        Some("hello" | "capabilities")
    ) && let Some(runtimes) = value
        .pointer_mut("/capabilities/runtimes")
        .and_then(Value::as_array_mut)
    {
        runtimes.retain(|name| name.as_str().is_some_and(|name| name.parse::<RuntimeKind>().is_ok()));
    }

    serde_json::from_value(value).ok()
}

/// The first text message; None when the peer closes, fails or sends binary data instead.
async fn first_text(socket: &mut WebSocket) -> Option<String> {
    loop {
        match socket.recv().await? {
            Ok(Message::Text(text)) => return Some(text.as_str().to_owned()),
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            Ok(Message::Binary(_)) => {
                close(socket, close_code::UNSUPPORTED, "text messages only").await;

                return None;
            }
            Ok(Message::Close(_)) | Err(_) => return None,
        }
    }
}

async fn send(socket: &mut WebSocket, message: &DaemonMessage) -> Result<(), axum::Error> {
    let text = serde_json::to_string(message).map_err(axum::Error::new)?;

    socket.send(Message::text(text)).await
}

/// Sends a close frame and waits briefly for the peer's, so the peer sees why.
async fn close(socket: &mut WebSocket, code: u16, reason: &'static str) {
    let frame = CloseFrame {
        code,
        reason: reason.into(),
    };

    if socket.send(Message::Close(Some(frame))).await.is_err() {
        return;
    }

    let drain = async { while let Some(Ok(_)) = socket.recv().await {} };

    let _ = timeout(CLOSE_WAIT, drain).await;
}

/// The connection ended.
struct Stop;

/// One accepted runner connection.
struct Session {
    socket: WebSocket,
    state: AppState,
    /// Names this connection's row in `runners`; made by the daemon, since runners may share the id they give.
    id: String,
    /// What the runner offers: its hello's capabilities, replaced by each `capabilities` message.
    offer: RunnerOffer,
    /// The id the runner gave in its hello; recorded on the jobs it takes.
    runner_id: Option<String>,
    /// Its version, from the hello.
    version: String,
    /// The ids of the running jobs this connection was given and has not seen end.
    owned: HashSet<i64>,
    /// How many jobs the row in `runners` says the runner runs.
    reported_busy: usize,
    activity: broadcast::Receiver<Arc<ActivityEvent>>,
    shutdown: watch::Receiver<bool>,
}

impl Session {
    fn new(socket: WebSocket, state: AppState, id: String, hello: &RunnerHello) -> Self {
        Self {
            socket,
            // Subscribed before the first claim, so a job queued from here on wakes the connection.
            activity: state.store.subscribe(),
            shutdown: state.shutdown.subscribe(),
            state,
            id,
            offer: offer_of(&hello.capabilities),
            runner_id: hello.id.clone(),
            version: hello.runner_version.clone(),
            owned: HashSet::new(),
            reported_busy: 0,
        }
    }

    /// Takes what the runner offers now in place of what it offered before.
    fn apply(&mut self, capabilities: &Capabilities) {
        self.offer = offer_of(capabilities);
    }

    /// Serves the runner until it leaves, misbehaves or the daemon stops.
    async fn run(&mut self) {
        self.register().await;

        if self.schedule().await.is_err() {
            return;
        }

        // The first beat is one interval away: the row was written just now.
        let beat = self.state.runner_heartbeat;
        let mut heartbeat = interval_at(Instant::now() + beat, beat);
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);

        loop {
            let step = tokio::select! {
                biased;

                () = stopped(&mut self.shutdown) => {
                    close(&mut self.socket, close_code::AWAY, "the daemon is stopping").await;

                    return;
                }

                frame = self.socket.recv() => match frame {
                    Some(Ok(message)) => Step::Frame(message),
                    Some(Err(_)) | None => return,
                },

                received = self.activity.recv() => Step::Activity(received),

                _ = heartbeat.tick() => Step::Heartbeat,
            };

            let outcome = match step {
                Step::Frame(message) => self.on_message(message).await,
                Step::Activity(received) => self.on_activity(received).await,
                Step::Heartbeat => self.on_heartbeat().await,
            };

            if outcome.is_err() {
                return;
            }
        }
    }

    async fn on_message(&mut self, message: Message) -> Result<(), Stop> {
        match message {
            Message::Text(text) => self.on_text(text.as_str()).await,
            Message::Ping(_) | Message::Pong(_) => Ok(()),
            Message::Close(_) => Err(Stop),
            Message::Binary(_) => {
                close(&mut self.socket, close_code::UNSUPPORTED, "text messages only").await;

                Err(Stop)
            }
        }
    }

    async fn on_text(&mut self, text: &str) -> Result<(), Stop> {
        let Some(message) = parse_runner_message(text) else {
            return self.on_unparsed(text).await;
        };

        match message {
            RunnerMessage::Hello(_) => {
                close(&mut self.socket, close_code::PROTOCOL, "hello twice").await;

                Err(Stop)
            }
            RunnerMessage::Capabilities { capabilities } => {
                self.apply(&capabilities);

                if let Err(error) = self.state.store.update_runner(&self.id, &self.offer).await {
                    tracing::error!("cannot store the capabilities of a runner: {error}");
                }

                // A runner that gained a CLI or docker may be able to take what was waiting.
                self.schedule().await
            }
            RunnerMessage::Event { job_id, event } => {
                self.on_event(job_id, event).await;

                Ok(())
            }
            RunnerMessage::Done {
                job_id,
                head,
                summary,
                usage,
                ..
            } => {
                let outcome = JobOutcome::Done {
                    summary: cut(summary, MAX_RESULT_BYTES),
                    head: cut(head, MAX_HEAD_BYTES),
                    usage,
                };

                self.on_end(job_id, outcome).await
            }
            RunnerMessage::Error { job_id, message } => {
                let outcome = JobOutcome::Failed {
                    message: cut(message, MAX_RESULT_BYTES),
                };

                self.on_end(job_id, outcome).await
            }
        }
    }

    /// A message that is not one the daemon knows: ignored when its type is one a newer protocol minor may add,
    /// otherwise the runner is broken and the connection ends.
    async fn on_unparsed(&mut self, text: &str) -> Result<(), Stop> {
        let value = serde_json::from_str::<Value>(text).ok();
        let kind = value
            .as_ref()
            .and_then(|value| value.get("type")?.as_str().map(str::to_owned));
        let event_kind = value
            .as_ref()
            .and_then(|value| value.get("event")?.get("type")?.as_str().map(str::to_owned));

        match (kind, event_kind) {
            (Some(kind), _) if !KNOWN_TYPES.contains(&kind.as_str()) => {
                tracing::warn!("ignoring a runner message of the unknown type {}", loggable(&kind));

                Ok(())
            }
            (Some(kind), Some(event_kind)) if kind == "event" && !KNOWN_EVENT_KINDS.contains(&event_kind.as_str()) => {
                tracing::warn!("ignoring a runner event of the unknown type {}", loggable(&event_kind));

                Ok(())
            }
            _ => {
                close(&mut self.socket, close_code::INVALID, "malformed message").await;

                Err(Stop)
            }
        }
    }

    /// Stores an event of a job this connection owns; an event of any other job is dropped.
    async fn on_event(&mut self, job_id: i64, event: harness_useful_kanban_protocol::JobEvent) {
        if !self.owned.contains(&job_id) {
            return;
        }

        if let Err(error) = self.state.store.append_job_event(job_id, event).await {
            tracing::error!("cannot store an event of job {job_id}: {error}");
        }
    }

    /// Ends a job this connection owns; the end of any other job is dropped. A slot is free afterwards.
    async fn on_end(&mut self, job_id: i64, outcome: JobOutcome) -> Result<(), Stop> {
        if !self.owned.remove(&job_id) {
            return Ok(());
        }

        match self.state.store.release_turn(job_id).await {
            Ok(true) => return self.schedule().await,
            Ok(false) => {}
            Err(error) => tracing::error!("cannot release job {job_id}: {error}"),
        }
        let outcome = if let JobOutcome::Done { head, summary, .. } = &outcome
            && let Ok(job) = self.state.store.job(job_id).await
            && job.is_ci_fix()
            && job.state == crate::model::JobState::Running
        {
            match publish_fix(&self.state, &job, head).await {
                Ok(()) => outcome,
                Err(message) => JobOutcome::Failed {
                    message: cut(format!("{message}\n\n{summary}"), MAX_RESULT_BYTES),
                },
            }
        } else {
            outcome
        };
        match self.state.store.finish_job(job_id, outcome).await {
            Ok(_) => {}
            // Cancelled in the meantime: the board already shows how it ended.
            Err(StoreError::Conflict(_) | StoreError::NotFound) => {}
            Err(error) => tracing::error!("cannot finish job {job_id}: {error}"),
        }

        self.schedule().await
    }

    /// Reacts to a change of the board: sends `cancel` for a job of this connection that was cancelled, and looks for
    /// work. A connection that fell behind checks all its jobs instead.
    async fn on_activity(
        &mut self,
        received: Result<Arc<ActivityEvent>, broadcast::error::RecvError>,
    ) -> Result<(), Stop> {
        match received {
            Ok(event) if event.activity.kind.starts_with("job.") => {
                if event.activity.kind == "job.cancelled"
                    && let Some(job_id) = event.activity.data["job"]["id"].as_i64()
                    && self.owned.remove(&job_id)
                {
                    self.cancel(job_id).await?;
                }
            }
            Ok(_) => return Ok(()),
            Err(broadcast::error::RecvError::Lagged(_)) => self.reconcile().await?,
            Err(broadcast::error::RecvError::Closed) => return Err(Stop),
        }

        self.schedule().await
    }

    /// Sends `cancel` for every owned job that is not running any more.
    async fn reconcile(&mut self) -> Result<(), Stop> {
        let owned: Vec<i64> = self.owned.iter().copied().collect();

        for job_id in owned {
            let running = match self.state.store.job(job_id).await {
                Ok(job) => matches!(
                    job.state,
                    crate::model::JobState::Running | crate::model::JobState::Parked
                ),
                Err(StoreError::NotFound) => false,
                Err(error) => {
                    tracing::error!("cannot look up job {job_id}: {error}");

                    continue;
                }
            };

            if !running {
                self.owned.remove(&job_id);
                self.cancel(job_id).await?;
            }
        }

        Ok(())
    }

    async fn cancel(&mut self, job_id: i64) -> Result<(), Stop> {
        send(&mut self.socket, &DaemonMessage::Cancel { job_id })
            .await
            .map_err(|_| Stop)
    }

    /// Touches the runner's row and looks for work, which also picks up a job another daemon queued. A row that is
    /// gone (pruned after a stall, or never stored because the database failed at connect) is stored again, so the
    /// runner does not stay invisible to the board until it reconnects.
    async fn on_heartbeat(&mut self) -> Result<(), Stop> {
        match self.state.store.touch_runner(&self.id).await {
            Ok(true) => {}
            Ok(false) => {
                self.register().await;

                // The new row says 0 jobs; the schedule below writes the real count.
                self.reported_busy = 0;
            }
            Err(error) => tracing::warn!("cannot touch the row of a runner: {error}"),
        }

        self.schedule().await
    }

    /// Hands the runner jobs while it has free slots and something it can run waits, then records how many it runs.
    /// Every change of `owned` is followed by a call to this.
    async fn schedule(&mut self) -> Result<(), Stop> {
        let scheduled = self.claim_available().await;

        self.report_busy().await;

        scheduled
    }

    async fn claim_available(&mut self) -> Result<(), Stop> {
        while self.owned.len() < self.offer.slots as usize {
            let claimed = match self
                .state
                .store
                .claim_next(
                    &self.offer.harnesses,
                    &self.offer.runtimes,
                    &self.offer.labels,
                    self.runner_id.as_deref(),
                )
                .await
            {
                Ok(Some(claimed)) => claimed,
                Ok(None) => return Ok(()),
                Err(error) => {
                    tracing::error!("cannot claim a job: {error}");

                    return Ok(());
                }
            };

            self.start(claimed).await?;
        }

        Ok(())
    }

    /// Sends `start` for a job just claimed, or fails the job when it cannot be started.
    async fn start(&mut self, claimed: Claimed) -> Result<(), Stop> {
        let job = claimed.job;
        let start = match job_start(&self.state, &job, &claimed.mcp_token).await {
            Ok(start) => start,
            Err(message) => {
                fail(&self.state, job.id, message).await;

                return Ok(());
            }
        };

        self.owned.insert(job.id);

        send(&mut self.socket, &DaemonMessage::Start(Box::new(start)))
            .await
            .map_err(|_| Stop)
    }

    /// Adds this connection's row to `runners`.
    async fn register(&mut self) {
        let registered = self
            .state
            .store
            .register_runner(&self.id, self.runner_id.as_deref(), &self.version, &self.offer)
            .await;

        if let Err(error) = registered {
            tracing::error!("cannot store a runner that connected: {error}");
        }
    }

    /// Writes how many jobs the runner runs to its row, when that changed.
    async fn report_busy(&mut self) {
        let busy = self.owned.len();

        if busy == self.reported_busy {
            return;
        }

        match self.state.store.set_runner_busy(&self.id, busy as u32).await {
            Ok(()) => self.reported_busy = busy,
            Err(error) => tracing::warn!("cannot store how many jobs a runner runs: {error}"),
        }
    }

    /// The connection ended: its row goes, and the jobs it still owns have no runner.
    async fn disconnected(&mut self) {
        if let Err(error) = self.state.store.remove_runner(&self.id).await {
            tracing::error!("cannot remove a runner that left: {error}");
        }

        if self.owned.is_empty() {
            return;
        }

        let ids: Vec<i64> = self.owned.drain().collect();

        if let Err(error) = self.state.store.fail_jobs(ids, "runner disconnected".to_owned()).await {
            tracing::error!("cannot fail the jobs of a runner that left: {error}");
        }
    }
}

/// What a runner offers, from its capabilities: the harnesses the daemon knows, the runtimes, and the valid labels.
fn offer_of(capabilities: &Capabilities) -> RunnerOffer {
    RunnerOffer {
        harnesses: capabilities
            .clis
            .iter()
            .filter_map(|cli| cli.name.parse::<Harness>().ok())
            .collect(),
        runtimes: capabilities.runtimes.clone(),
        // Unknown label names are dropped, like unknown runtime names when a message is read.
        labels: capabilities
            .labels
            .iter()
            .filter(|label| is_valid_label(label))
            .cloned()
            .collect(),
        slots: capabilities.slots,
    }
}

/// Clone workers already pushed. Local workers leave their commit on the shared ticket branch.
async fn publish_fix(state: &AppState, job: &Job, head: &str) -> Result<(), String> {
    let id = job.ticket_id;
    let (project, _) = state.project_of_ticket(id).await.map_err(|e| e.to_string())?;
    let pr = state
        .store
        .pr(id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("Missing PR")?;
    if pr.state != "open" {
        return Err("The pull request is no longer open.".into());
    }
    if head == pr.head {
        return Err("CI repair finished without a new commit.".into());
    }
    if project.repo.is_some() {
        let branch = format!("kanban/{id}");
        if crate::forge::branch_head(&project, &branch).await? != head {
            return Err("Repair branch changed before push".into());
        }
        crate::forge::push_branch(&project, &branch).await?;
    }
    Ok(())
}

/// What the runner needs to run `job`; the error is why the job fails instead.
async fn job_start(state: &AppState, job: &Job, mcp_token: &str) -> Result<JobStart, String> {
    // The job works in its ticket's project: a clone project has no local checkout, so the runner clones it.
    let (project, _) = state
        .project_of_ticket(job.ticket_id)
        .await
        .map_err(|error| error.to_string())?;
    let mut clone = project.clone_spec();
    if let Some(remote) = &mut clone
        && job.role == Role::Pm
    {
        remote.push = false;
    }

    let (repo, base_ref) = match (&clone, &project.repo) {
        (Some(_), _) => (String::new(), project.base_branch.clone()),
        (None, Some(repo)) => (repo.to_string_lossy().into_owned(), project.base_ref.clone()),
        (None, None) if project.forge.is_api() => return Err(NO_CLONE_URL.to_owned()),
        (None, None) => return Err(NO_REPO.to_owned()),
    };

    let harness: Harness = job.harness.parse().map_err(|error| format!("{error}"))?;

    let runtime = match (job.runtime, &job.image) {
        (RuntimeKind::Process, _) => Runtime::Process,
        (RuntimeKind::Docker, Some(image)) => Runtime::Docker { image: image.clone() },
        (RuntimeKind::Docker, None) => return Err("the job needs a docker image and has none".to_owned()),
    };

    let Some(branch) = job.branch.clone() else {
        return Err("the job has no branch".to_owned());
    };

    let ticket = state
        .store
        .ticket(job.ticket_id)
        .await
        .map_err(|error| error.to_string())?;

    Ok(JobStart {
        job_id: job.id,
        key: job.key.to_string(),
        ticket: TicketBrief {
            id: ticket.summary.id,
            title: ticket.summary.title,
            description: if job.role == Role::Pm {
                state.store.briefing(job).await.map_err(|error| error.to_string())?
            } else {
                match state
                    .store
                    .resume_answer(job.id)
                    .await
                    .map_err(|error| error.to_string())?
                {
                    Some(answer) => format!("{}\n\nResume after clarification:\n{answer}", ticket.description),
                    None => ticket.description,
                }
            },
        },
        role: job.role,
        harness,
        model: job.model.clone(),
        effort: job.effort,
        runtime,
        agent: job.agent.clone(),
        repo,
        base_ref,
        clone,
        branch,
        env: job.env.clone(),
        limits: job.limits,
        // An isolated repair is completed only after the runner has committed and pushed.
        mcp_token: if job.is_ci_fix() {
            String::new()
        } else {
            mcp_token.to_owned()
        },
    })
}

/// Fails a job the daemon cannot start.
async fn fail(state: &AppState, job_id: i64, message: String) {
    if let Err(error) = state.store.fail_jobs(vec![job_id], message).await {
        tracing::error!("cannot fail job {job_id}: {error}");
    }
}

/// What woke the connection task.
enum Step {
    Frame(Message),
    Activity(Result<Arc<ActivityEvent>, broadcast::error::RecvError>),
    Heartbeat,
}

/// Completes when the daemon starts shutting down.
async fn stopped(shutdown: &mut watch::Receiver<bool>) {
    // An error means the sender is gone, which also ends the connection.
    let _ = shutdown.wait_for(|stopping| *stopping).await;
}

/// The text cut to at most `limit` bytes, at a character boundary.
fn cut(mut text: String, limit: usize) -> String {
    if text.len() > limit {
        let mut end = limit;

        while !text.is_char_boundary(end) {
            end -= 1;
        }

        text.truncate(end);
    }

    text
}

/// How many characters of a name a runner sent are written to the log.
const LOGGED_NAME_CHARS: usize = 64;

/// A name a runner sent, for the log: cut short, in quotes, with control characters escaped, so a runner cannot fill
/// the log or forge lines in it.
fn loggable(name: &str) -> String {
    let short: String = name.chars().take(LOGGED_NAME_CHARS).collect();

    format!("{short:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_the_log_is_cut_short_and_its_control_characters_are_escaped() {
        let logged = loggable(&format!("a\nforged line\u{1b}[31m{}", "x".repeat(500)));

        assert!(logged.starts_with("\"a\\nforged line\\u{1b}[31mxxx"), "{logged}");
        assert!(!logged.contains(['\n', '\u{1b}']));
        assert_eq!(loggable(&"x".repeat(500)).chars().count(), LOGGED_NAME_CHARS + 2);
        assert_eq!(loggable("hello"), "\"hello\"");
    }
}

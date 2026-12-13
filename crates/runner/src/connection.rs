//! The runner's side of the `/runner` WebSocket: connecting and keeping at it, the handshake, and handing jobs to tasks.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use harness_useful_kanban_protocol::{
    Capabilities, DaemonMessage, JobStart, PROTOCOL_VERSION, ProtocolVersion, RunnerHello, RunnerMessage, RuntimeKind,
};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::capabilities::Offers;
use crate::env::child_env;
use crate::job::{self, Out, Shared};
use crate::{RunError, Settings, VERSION};

/// The wait before the first reconnect, and the longest wait.
const BACKOFF_START: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);

/// How long the daemon may take to open the socket, and to answer `hello`.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
const WELCOME_WAIT: Duration = Duration::from_secs(10);

/// How long running jobs get to stop when the runner shuts down: the polite request, then the kill, then the cleanup.
const STOP_WAIT: Duration = Duration::from_secs(8);

/// How many messages a connection queues from its jobs.
const QUEUE: usize = 256;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Sink = SplitSink<Socket, Message>;
type Frames = SplitStream<Socket>;

/// The waits between attempts to connect: 1 s, doubling to 30 s.
#[derive(Debug)]
pub struct Backoff {
    next: Duration,
}

impl Backoff {
    pub fn new() -> Self {
        Self { next: BACKOFF_START }
    }

    /// The wait before the next attempt.
    pub fn next_wait(&mut self) -> Duration {
        let wait = self.next;

        self.next = (self.next * 2).min(BACKOFF_MAX);

        wait
    }

    /// A connection worked: start from the short wait again.
    pub fn reset(&mut self) {
        self.next = BACKOFF_START;
    }
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new()
    }
}

/// Connects to the daemon and runs its jobs until `shutdown` completes or the daemon refuses this runner.
pub(crate) async fn run(settings: Settings, shutdown: impl Future<Output = ()>) -> Result<(), RunError> {
    let token = settings.token.load()?;
    let url = settings.daemon.runner_url();

    // One runner per work folder: the lock is held until this process exits, so a killed runner never blocks the next.
    let lock = crate::lock::acquire(&settings.work_dir).map_err(RunError::WorkDir)?;

    let shared = Arc::new(Shared {
        work_dir: settings.work_dir,
        _lock: lock,
        claude: settings.claude,
        codex: settings.codex,
        docker: settings.docker,
        slots: settings.slots,
        recheck: settings.recheck,
        docker_swept: AtomicBool::new(false),
        floor: settings.floor,
        runner_env: settings.env.clone(),
        env: child_env(&settings.env),
        board_url: settings.daemon.http_url(),
        relay: tokio::sync::OnceCell::new(),
        repos: crate::git::RepoLocks::default(),
    });

    // Agents an earlier runner left running when it died without cleaning up.
    crate::pids::sweep_agents(&shared.work_dir, &[&shared.claude, &shared.codex]);

    // Containers of jobs an earlier runner left running; this runner holds none yet (the lock is ours).
    if crate::docker::version(&shared.docker, &shared.env).await.is_some() {
        sweep_containers_once(&shared).await;
    }

    // Clean worktrees those runs left behind; this runner holds none yet.
    for path in crate::git::sweep_worktrees(&shared.work_dir, &shared.env).await {
        eprintln!(
            "harness-useful-runner: removed the clean worktree {} an earlier run left behind",
            path.display()
        );
    }

    tokio::pin!(shutdown);

    let mut backoff = Backoff::new();

    loop {
        let mut offers = Offers::detect(
            &shared.claude,
            &shared.codex,
            &shared.docker,
            &settings.env,
            shared.slots,
            settings.labels.clone(),
            settings.id.clone(),
        )
        .await;

        if !offers.offers_claude() {
            eprintln!(
                "harness-useful-runner: cannot run `{} --version`; Claude jobs stay queued (use --claude)",
                shared.claude.display()
            );
        }

        if offers.capabilities.runtimes.contains(&RuntimeKind::Docker) {
            // Docker may have come up since the start, when there was nothing to sweep it with.
            sweep_containers_once(&shared).await;
        } else {
            eprintln!(
                "harness-useful-runner: cannot run `{} version`; docker jobs stay queued until docker is found (use --docker)",
                shared.docker.display()
            );
        }

        match connect_once(&url, &token, &mut offers, &shared, &mut shutdown).await {
            Ended::Shutdown => return Ok(()),
            Ended::Fatal(error) => return Err(error),
            Ended::Reconnect => backoff.reset(),
            Ended::Lost { served, why } => {
                if served {
                    backoff.reset();
                }

                let wait = backoff.next_wait();

                eprintln!("harness-useful-runner: {why}; trying again in {} s", wait.as_secs());

                tokio::select! {
                    () = sleep(wait) => {}
                    () = &mut shutdown => return Ok(()),
                }
            }
        }
    }
}

/// Removes the job containers an earlier run left behind, the first time this is called with docker answering: at the
/// start, or later when docker came up after the runner did. Once is enough: from then on every container is ours.
async fn sweep_containers_once(shared: &Shared) {
    if shared.docker_swept.swap(true, Ordering::AcqRel) {
        return;
    }

    let swept = crate::docker::sweep(&shared.docker, &shared.env).await;

    if swept > 0 {
        eprintln!("harness-useful-runner: removed {swept} job container(s) an earlier run left behind");
    }
}

/// How one connection attempt ended.
enum Ended {
    Shutdown,
    /// The runner closed the connection to say what it now offers to a daemon that cannot be told on the open one:
    /// connect again at once.
    Reconnect,
    /// Trying again cannot help.
    Fatal(RunError),
    /// `served` is true when the daemon had accepted the runner.
    Lost {
        served: bool,
        why: String,
    },
}

impl Ended {
    fn lost(why: impl Into<String>) -> Self {
        Self::Lost {
            served: false,
            why: why.into(),
        }
    }
}

async fn connect_once<S>(url: &str, token: &str, offers: &mut Offers, shared: &Arc<Shared>, shutdown: &mut S) -> Ended
where
    S: Future<Output = ()> + Unpin,
{
    let request = match request(url, token) {
        Ok(request) => request,
        Err(error) => return Ended::Fatal(error),
    };

    let connecting = timeout(CONNECT_WAIT, connect_async(request));

    let socket = tokio::select! {
        biased;

        () = &mut *shutdown => return Ended::Shutdown,

        connected = connecting => match connected {
            Ok(Ok((socket, _))) => socket,
            Ok(Err(error)) => return connect_failed(&error),
            Err(_) => return Ended::lost("the daemon did not answer"),
        },
    };

    let (mut sink, mut frames) = socket.split();

    let hello = RunnerMessage::Hello(RunnerHello {
        protocol: PROTOCOL_VERSION,
        runner_version: VERSION.to_owned(),
        id: offers.id.clone(),
        capabilities: offers.capabilities.clone(),
    });

    if send(&mut sink, &hello).await.is_err() {
        return Ended::lost("cannot talk to the daemon");
    }

    let welcome = tokio::select! {
        biased;

        () = &mut *shutdown => return Ended::Shutdown,

        answer = timeout(WELCOME_WAIT, next_message(&mut frames)) => answer,
    };

    let daemon_protocol = match welcome {
        Ok(Some(DaemonMessage::Welcome(welcome))) => {
            eprintln!(
                "harness-useful-runner: connected to the daemon {} (protocol {})",
                welcome.daemon_version, welcome.protocol
            );

            welcome.protocol
        }
        Ok(Some(DaemonMessage::Refusal(refusal))) => return Ended::Fatal(RunError::Refused(refusal.message)),
        Ok(_) => return Ended::lost("the daemon did not welcome this runner"),
        Err(_) => return Ended::lost("the daemon did not answer the hello"),
    };

    serve(sink, frames, offers, daemon_protocol, shared, shutdown).await
}

fn request(url: &str, token: &str) -> Result<tokio_tungstenite::tungstenite::handshake::client::Request, RunError> {
    let mut request = url
        .into_client_request()
        .map_err(|error| RunError::Refused(format!("cannot connect to {url}: {error}")))?;

    let mut value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| crate::token::TokenError::Invalid)?;
    value.set_sensitive(true);

    request.headers_mut().insert("authorization", value);

    Ok(request)
}

/// A failed attempt to open the socket: a refusal to let this runner in is final, anything else is worth a retry.
fn connect_failed(error: &WsError) -> Ended {
    if let WsError::Http(response) = error {
        match response.status().as_u16() {
            401 => {
                return Ended::Fatal(RunError::Refused(
                    "the daemon rejected the token (401); check HARNESS_KANBAN_TOKEN or the token file".to_owned(),
                ));
            }
            403 => {
                return Ended::Fatal(RunError::Refused(
                    "the daemon refused the connection (403); check that --daemon is the daemon's own address"
                        .to_owned(),
                ));
            }
            _ => {}
        }
    }

    Ended::lost(format!("cannot connect to the daemon: {error}"))
}

/// Serves an accepted connection: takes the daemon's jobs and cancellations, and sends what the jobs report. While it
/// does, a task re-checks what the runner offers; a change goes to the daemon in a `capabilities` message (protocol
/// 1.1), or, for an older daemon that would ignore it, in a new hello once no job is running.
async fn serve<S>(
    mut sink: Sink,
    mut frames: Frames,
    offers: &mut Offers,
    daemon_protocol: ProtocolVersion,
    shared: &Arc<Shared>,
    shutdown: &mut S,
) -> Ended
where
    S: Future<Output = ()> + Unpin,
{
    let (tx, mut rx) = mpsc::channel::<Out>(QUEUE);
    let mut jobs = Jobs::new(Arc::clone(shared), tx);

    // Dropping the set at the end of this function stops the re-check, however the connection ended.
    let mut detector = JoinSet::new();
    let mut fresh = spawn_detector(&mut detector, shared, offers);

    // What the daemon knows this runner offers: the hello, then each `capabilities` message.
    let mut announced = offers.capabilities.clone();
    let can_announce = (daemon_protocol.major, daemon_protocol.minor) >= (1, 1);

    let ended = loop {
        // A daemon that cannot be told of a change learns it from a new hello, but not at the cost of a running job.
        if !can_announce && announced != offers.capabilities && jobs.is_idle() {
            eprintln!("harness-useful-runner: reconnecting to tell the daemon what this runner now offers");

            break Ended::Reconnect;
        }

        tokio::select! {
            biased;

            () = &mut *shutdown => break Ended::Shutdown,

            message = next_message(&mut frames) => {
                let Some(message) = message else {
                    break Ended::Lost { served: true, why: "the connection to the daemon closed".to_owned() };
                };

                if let Some(reply) = jobs.handle(message, offers)
                    && send(&mut sink, &reply).await.is_err()
                {
                    break Ended::Lost { served: true, why: "the connection to the daemon failed".to_owned() };
                }
            }

            Some(latest) = fresh.recv() => {
                if latest.capabilities == offers.capabilities {
                    continue;
                }

                report_change(&offers.capabilities, &latest.capabilities);

                // The runner takes the change at once, so a job it can no longer run is refused for the right reason.
                *offers = latest;

                if can_announce {
                    let update = RunnerMessage::Capabilities { capabilities: offers.capabilities.clone() };

                    if send(&mut sink, &update).await.is_err() {
                        break Ended::Lost { served: true, why: "the connection to the daemon failed".to_owned() };
                    }

                    announced = offers.capabilities.clone();
                }
            }

            out = rx.recv() => match out {
                Some(Out::Frame(frame)) => {
                    if send(&mut sink, &frame).await.is_err() {
                        break Ended::Lost { served: true, why: "the connection to the daemon failed".to_owned() };
                    }
                }
                Some(Out::Ended(job_id)) => jobs.forget(job_id),
                None => break Ended::Lost { served: true, why: "the runner lost its jobs".to_owned() },
            },
        }
    };

    // Jobs run for the daemon's sake: with the connection gone, or the runner stopping, none is left running.
    jobs.stop(matches!(ended, Ended::Shutdown)).await;

    // A clean close, so the daemon sees the runner leave instead of a connection that broke.
    if matches!(ended, Ended::Shutdown | Ended::Reconnect) {
        let _ = timeout(Duration::from_secs(2), sink.close()).await;
    }

    ended
}

/// Starts the task that asks again, every `recheck` (the first time one period from now), what the runner offers, and
/// returns what it finds. Asking runs the CLIs and docker, which may take seconds, so it is a task of its own: the
/// connection's messages and the jobs' output never wait for it. No task starts when re-checking is off.
fn spawn_detector(tasks: &mut JoinSet<()>, shared: &Arc<Shared>, offers: &Offers) -> mpsc::Receiver<Offers> {
    let (tx, rx) = mpsc::channel(1);

    if shared.recheck.is_zero() {
        return rx;
    }

    let shared = Arc::clone(shared);
    let id = offers.id.clone();
    let labels = offers.capabilities.labels.clone();

    tasks.spawn(async move {
        loop {
            sleep(shared.recheck).await;

            let latest = Offers::detect(
                &shared.claude,
                &shared.codex,
                &shared.docker,
                &shared.runner_env,
                shared.slots,
                labels.clone(),
                id.clone(),
            )
            .await;

            // Before the runner takes docker jobs: no container of this run exists yet to be swept by mistake.
            if latest.capabilities.runtimes.contains(&RuntimeKind::Docker) {
                sweep_containers_once(&shared).await;
            }

            if tx.send(latest).await.is_err() {
                return;
            }
        }
    });

    rx
}

/// Says on stderr what a re-check found different: which CLIs and runtimes came or went.
fn report_change(old: &Capabilities, new: &Capabilities) {
    let mut said = say_change(
        "docker",
        old.runtimes.contains(&RuntimeKind::Docker),
        new.runtimes.contains(&RuntimeKind::Docker),
    );

    for name in old.clis.iter().chain(&new.clis).map(|cli| cli.name.as_str()) {
        let offered_before = old.clis.iter().any(|cli| cli.name == name);
        let offered_now = new.clis.iter().any(|cli| cli.name == name);

        said |= say_change(name, offered_before, offered_now);
    }

    if !said {
        eprintln!("harness-useful-runner: what this runner offers changed; telling the daemon");
    }
}

/// Prints the line for one program that came or went; whether it did.
fn say_change(name: &str, offered_before: bool, offered_now: bool) -> bool {
    match (offered_before, offered_now) {
        (false, true) => eprintln!("harness-useful-runner: {name} is now available; offering {name} jobs"),
        (true, false) => eprintln!("harness-useful-runner: {name} no longer answers; {name} jobs stay queued"),
        _ => return false,
    }

    true
}

/// The jobs of one connection.
struct Jobs {
    shared: Arc<Shared>,
    slots: Arc<Semaphore>,
    tx: mpsc::Sender<Out>,
    cancels: HashMap<i64, watch::Sender<bool>>,
    tasks: JoinSet<()>,
}

impl Jobs {
    fn new(shared: Arc<Shared>, tx: mpsc::Sender<Out>) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(shared.slots as usize)),
            shared,
            tx,
            cancels: HashMap::new(),
            tasks: JoinSet::new(),
        }
    }

    /// Acts on a message of the daemon; the answer to send back, if there is one.
    fn handle(&mut self, message: DaemonMessage, offers: &Offers) -> Option<RunnerMessage> {
        match message {
            DaemonMessage::Start(start) => self.start(*start, offers),
            DaemonMessage::Cancel { job_id } => {
                if let Some(cancel) = self.cancels.get(&job_id) {
                    cancel.send_replace(true);
                }

                None
            }
            DaemonMessage::Welcome(_) | DaemonMessage::Refusal(_) => None,
        }
    }

    fn start(&mut self, start: JobStart, offers: &Offers) -> Option<RunnerMessage> {
        if let Some(message) = offers.refusal(&start, &self.shared.floor) {
            return Some(RunnerMessage::Error {
                job_id: start.job_id,
                message,
            });
        }

        if self.cancels.contains_key(&start.job_id) {
            return None;
        }

        let (cancel, cancelled) = watch::channel(false);

        self.cancels.insert(start.job_id, cancel);
        self.tasks.spawn(job::run(
            Arc::clone(&self.shared),
            Arc::clone(&self.slots),
            start,
            cancelled,
            self.tx.clone(),
        ));

        None
    }

    fn forget(&mut self, job_id: i64) {
        self.cancels.remove(&job_id);
    }

    /// Whether no job is running: each is in `cancels` from its start until its last message has been sent.
    fn is_idle(&self) -> bool {
        self.cancels.is_empty()
    }

    /// Ends every job. `politely` cancels them first, so each stops its process, tidies its worktree and goes; without
    /// it, or when that takes too long, the tasks are dropped, which kills the processes.
    async fn stop(&mut self, politely: bool) {
        if politely {
            for cancel in self.cancels.values() {
                cancel.send_replace(true);
            }

            let _ = timeout(STOP_WAIT, async { while self.tasks.join_next().await.is_some() {} }).await;
        }

        self.tasks.shutdown().await;
    }
}

async fn send(sink: &mut Sink, message: &RunnerMessage) -> Result<(), ()> {
    let text = serde_json::to_string(message).map_err(|_| ())?;

    sink.send(Message::text(text)).await.map_err(|_| ())
}

/// The next message of the daemon; None when the connection ended. Messages of a type this runner does not know
/// (a newer protocol minor) are skipped.
async fn next_message(frames: &mut Frames) -> Option<DaemonMessage> {
    loop {
        match frames.next().await? {
            Ok(Message::Text(text)) => match serde_json::from_str::<DaemonMessage>(text.as_str()) {
                Ok(message) => return Some(message),
                Err(_) => eprintln!("harness-useful-runner: ignoring a message it does not understand"),
            },
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_doubles_from_one_second_to_thirty_and_starts_over_after_a_success() {
        let mut backoff = Backoff::new();
        let waits: Vec<u64> = (0..8).map(|_| backoff.next_wait().as_secs()).collect();

        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30]);

        backoff.reset();

        assert_eq!(backoff.next_wait().as_secs(), 1);
    }
}

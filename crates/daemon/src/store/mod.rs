//! The ticket and job store over one SQLite connection.
//!
//! The connection sits behind a mutex and every call runs on a blocking thread. A mutation commits the ticket and its
//! activity row in one transaction, then publishes the new row to the hub while it still holds the connection, so the
//! stream sees rows in id order and never sees one that is not committed.

mod activity;
mod attachments;
mod comments;
mod job_events;
mod job_tokens;
mod jobs;
mod pm;
mod preferences;
mod projects;
mod prs;
mod queue;
mod runners;
mod sessions;
mod tickets;
mod users;

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use crate::db::{Connection, TransactionBehavior};
use harness_useful_kanban_protocol::{Harness, JobEvent, Role, RuntimeKind, Station};
use serde_json::{Value, json};
use tokio::sync::broadcast;

pub use activity::Actor;
pub use comments::MAX_COMMENTS_PER_JOB;
pub use job_events::{MAX_EVENT_BYTES, MAX_EVENTS_PER_JOB};
pub use prs::PrRow;
pub use runners::{RunnerOffer, RunnerRow};
pub use users::{MAX_USERNAME_CHARS, is_valid_username};

use crate::db::{self, DbError};
use crate::events::EventHub;
use crate::model::{
    Activity, ActivityEvent, ActivityPage, Attachment, AttachmentInfo, Board, Comment, CommentPage, Job,
    JobEventNotice, JobEventPage, JobEventRow, JobPage, JobState, Preferences, PreferencesUpdate, SquadStatus, Ticket,
    TicketSummary, User, WaitingJob, now_millis,
};
use crate::project::{Project, ProjectPayload};
use crate::squad::Squad;
use crate::store::activity::NewActivity;

/// How many missed rows an event stream replays before it asks the board to reload instead.
pub const REPLAY_CAP: usize = 500;

/// The longest activity retention in days (Settings → Data): 100 years. None keeps the log forever.
pub const MAX_RETENTION_DAYS: u32 = 36_500;

/// Why a store call failed.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found")]
    NotFound,

    /// The call is well formed but the state of the board refuses it, for example a second open job for a ticket.
    #[error("{0}")]
    Conflict(String),

    #[error("database error: {0}")]
    Sql(#[from] crate::db::Error),

    #[error("a store task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

fn publish(hub: &EventHub, event: Option<ActivityEvent>) {
    if let Some(event) = event {
        hub.publish(event);
    }
}

fn fail_running(
    conn: &mut Connection,
    hub: &EventHub,
    ids: Option<&[i64]>,
    message: &str,
) -> Result<Vec<Job>, StoreError> {
    let failed = jobs::fail_running(conn, ids, message, now_millis())?;
    let mut ended = Vec::with_capacity(failed.len());

    for changed in failed {
        hub.publish(changed.report);
        hub.publish(changed.event);
        ended.push(changed.job);
    }

    Ok(ended)
}

/// A job a runner just claimed, together with the scoped MCP token minted for it in the same transaction
/// (design 6). The raw token is handed to the runner once; the store keeps only its hash.
#[derive(Debug)]
pub struct Claimed {
    pub job: Job,
    pub mcp_token: String,
}

/// Field access to the claimed job reads through to `job`, so callers that only need the job can use a `Claimed`
/// directly.
impl std::ops::Deref for Claimed {
    type Target = Job;

    fn deref(&self) -> &Job {
        &self.job
    }
}

/// What a replay found after a cursor.
#[derive(Debug)]
pub enum Replay {
    Events(Vec<ActivityEvent>),
    /// More than [`REPLAY_CAP`] rows: the client should reload the board.
    TooMany,
}

/// The paging of an activity listing.
#[derive(Debug, Clone, Copy)]
pub struct ActivityQuery {
    pub before: Option<i64>,
    pub limit: usize,
    pub ticket: Option<i64>,
}

/// The paging and filters of a job listing.
#[derive(Debug, Clone, Copy)]
pub struct JobQuery {
    pub before: Option<i64>,
    pub limit: usize,
    pub ticket: Option<i64>,
    pub state: Option<JobState>,
}

/// How a running job ended.
#[derive(Debug, Clone, PartialEq)]
pub enum JobOutcome {
    /// It finished; `summary` becomes the job's `result` and `head` the commit its branch points at. `usage` is
    /// what the run cost, when the CLI reported it (design 12), and lands on the job row and in the activity.
    Done {
        summary: String,
        head: String,
        usage: Option<harness_useful_kanban_protocol::Usage>,
    },
    /// It failed; `message` becomes the job's `result`.
    Failed { message: String },
}

/// The tickets, the jobs, the activity log and the preferences. Cheap to clone; clones share the connection.
/// The squad (migration 010) and the projects (migrations 017 and 022) live in the database and are read per call, so a
/// change applies without a restart.
#[derive(Debug, Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    hub: EventHub,
}

impl Store {
    /// A store over `conn` that publishes changes to `hub`.
    pub fn new(conn: Connection, hub: EventHub) -> Self {
        Self {
            conn: Arc::new(Mutex::new(conn)),
            hub,
        }
    }

    /// Opens the database at `path` (creating and migrating it) and publishes changes to `hub`. When the database
    /// has no squad or project yet, `seed_squad` and `seed_project` — the config file's `[squad]` and `[project]`
    /// tables — are imported into it (the TOML import).
    pub fn open(path: &Path, hub: EventHub, seed_squad: Squad, seed_project: Project) -> Result<Self, DbError> {
        let conn = db::open(path)?;
        Self::seed(&conn, &seed_squad, &seed_project)?;

        Ok(Self::new(conn, hub))
    }

    /// Opens the backend's database — the local file, or a remote libSQL team database — migrates it and publishes
    /// changes to `hub`, seeding the squad and the project when the database is fresh. Remote connections are made
    /// asynchronously, hence the `async`.
    pub async fn open_backend(
        backend: &db::Backend,
        hub: EventHub,
        seed_squad: Squad,
        seed_project: Project,
    ) -> Result<Self, DbError> {
        let conn = db::open_backend(backend).await?;

        // The seed runs on a blocking thread for the same reason the open does: a remote transaction is
        // driven with `block_on`, which panics on a runtime worker.
        let conn = tokio::task::spawn_blocking(move || -> Result<Connection, DbError> {
            Self::seed(&conn, &seed_squad, &seed_project)?;

            Ok(conn)
        })
        .await??;

        Ok(Self::new(conn, hub))
    }

    /// Imports the config file's `[squad]` and `[project]` tables when the database has neither yet.
    fn seed(conn: &Connection, seed_squad: &Squad, seed_project: &Project) -> Result<(), DbError> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let empty: i64 = tx.query_row("SELECT COUNT(*) FROM squad", (), |row| row.get(0))?;

        if empty == 0 {
            Squad::replace(&tx, seed_squad)?;
        }

        let empty: i64 = tx.query_row("SELECT COUNT(*) FROM projects", (), |row| row.get(0))?;

        if empty == 0 {
            Project::insert(&tx, seed_project)?;
        }

        tx.commit()?;

        Ok(())
    }

    /// Whether the database answers a `SELECT 1` right now; `GET /api/data` reports this.
    pub async fn ping(&self) -> bool {
        self.run(|conn, _| Ok(conn.query_row("SELECT 1", (), |row| row.get::<i64>(0))?))
            .await
            .is_ok()
    }

    /// Receives every activity row committed from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<ActivityEvent>> {
        self.hub.subscribe()
    }

    /// Receives every job event stored from now on.
    pub fn subscribe_job_events(&self) -> broadcast::Receiver<Arc<JobEventNotice>> {
        self.hub.subscribe_job_events()
    }

    /// Tells the open event streams that the connected runners changed, for a change the store did not make itself
    /// (another daemon's runner, or a row that went stale).
    pub fn publish_runners(&self) {
        self.hub.publish_runners();
    }

    /// Hears every change of the connected runners from now on.
    pub fn subscribe_runners(&self) -> broadcast::Receiver<()> {
        self.hub.subscribe_runners()
    }

    /// Creates a ticket in the backlog, logged as `actor`'s doing. It belongs to the default project.
    pub async fn create_ticket(&self, actor: Actor, title: String, description: String) -> Result<Ticket, StoreError> {
        self.create_ticket_in(actor, title, description, None).await
    }

    /// As [`Self::create_ticket`], in project `project`; none means the default project (none at all when the board
    /// has no project). A project that does not exist is [`StoreError::NotFound`].
    pub async fn create_ticket_in(
        &self,
        actor: Actor,
        title: String,
        description: String,
        project: Option<i64>,
    ) -> Result<Ticket, StoreError> {
        self.run(move |conn, hub| {
            let created = tickets::create(conn, actor, &title, &description, project, now_millis())?;
            hub.publish(created.event);

            Ok(created.ticket)
        })
        .await
    }

    /// Moves a ticket to `station`, logged as `actor`'s doing. A job the ticket has open is cancelled first, in the
    /// same transaction, so the log reads `job.cancelled` then `ticket.moved`. Moving it to the station it is in
    /// changes nothing and writes no row.
    pub async fn move_ticket(&self, actor: Actor, id: i64, station: Station) -> Result<Ticket, StoreError> {
        self.move_if_current(actor, id, station, None).await
    }

    /// The PM may have waited on a forge. Check its decision again under the write lock.
    pub(crate) async fn move_if_current(
        &self,
        actor: Actor,
        id: i64,
        station: Station,
        expected: Option<(Ticket, String)>,
    ) -> Result<Ticket, StoreError> {
        self.run(move |conn, hub| {
            let moved = tickets::move_to(conn, actor, id, station, expected.as_ref(), now_millis())?;

            for event in moved.events {
                hub.publish(event);
            }

            Ok(moved.ticket)
        })
        .await
    }

    /// Sets the PM's route for the ticket — the stations it will pass through, starting at the current one; empty
    /// means the full train — logged as `actor`'s doing (`ticket.routed`).
    pub async fn set_route(&self, actor: Actor, id: i64, stations: Vec<Station>) -> Result<Ticket, StoreError> {
        self.run(move |conn, hub| {
            let routed = tickets::set_route(conn, actor, id, stations, now_millis())?;
            hub.publish(routed.event);

            Ok(routed.ticket)
        })
        .await
    }

    /// Writes the spec and/or the acceptance criteria of a ticket, logged as `actor`'s doing (`ticket.spec` with the
    /// fields that changed). Nothing new changes nothing and writes no row.
    pub async fn set_spec(
        &self,
        actor: Actor,
        id: i64,
        spec: Option<String>,
        acceptance: Option<String>,
    ) -> Result<Ticket, StoreError> {
        self.run(move |conn, hub| {
            let set = tickets::set_spec(conn, actor, id, spec, acceptance, now_millis())?;

            publish(hub, set.event);

            Ok(set.ticket)
        })
        .await
    }

    /// Answers a question on a ticket, logged as `actor`'s doing (`task.answered` with the question and the answer),
    /// and resumes the ticket's parked job when it has one (`job.resumed`). `question` is the caller's when given,
    /// else the newest `ask` event of the ticket's jobs; with neither it is a [`StoreError::Conflict`]. Returns the
    /// ticket.
    pub async fn answer_question(
        &self,
        actor: Actor,
        ticket_id: i64,
        answer: String,
        question: Option<String>,
    ) -> Result<Ticket, StoreError> {
        self.run(move |conn, hub| {
            let squad = Squad::load(conn)?;
            let answered = tickets::answer(conn, &squad, actor, ticket_id, answer, question, now_millis())?;
            hub.publish(answered.event);

            if let Some(resumed) = answered.resumed {
                hub.publish(resumed);
            }

            tickets::get(conn, ticket_id)
        })
        .await
    }

    /// Appends the `ask` event to a running job's log and parks the job — its seat is freed until the PM answers
    /// (design 5) — in one transaction. The ask lands on the job-event stream and `job.parked` on the activity
    /// hub. The job must exist and be running, and its log must not be full; anything else is a
    /// [`StoreError::Conflict`] or [`StoreError::NotFound`].
    pub async fn ask_job(&self, actor: Actor, job_id: i64, question: String) -> Result<(JobEventRow, Job), StoreError> {
        self.run(move |conn, hub| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

            let job = jobs::get(&tx, job_id)?;

            if job.state != JobState::Running {
                return Err(StoreError::Conflict(format!(
                    "{} is {}, not running",
                    job.key,
                    job.state.as_str()
                )));
            }

            let notice = job_events::append(&tx, job_id, JobEvent::Ask { question }, now_millis())?
                .filter(|notice| notice.row.kind == "ask")
                .ok_or_else(|| StoreError::Conflict(format!("{}'s log is full", job.key)))?;
            let parked = jobs::park(&tx, actor, &job, now_millis())?;

            tx.commit()?;

            hub.publish_job_event(notice.clone());
            publish(hub, parked.event);

            Ok((notice.row, parked.job))
        })
        .await
    }

    /// Logs a secret request as a `secret.requested` row with the name only — never a value (design 9: MCP carries
    /// names and requests only). `ticket` is the ticket it is about, when there is one; a missing ticket is
    /// [`StoreError::NotFound`]. Returns the row.
    pub async fn request_secret(
        &self,
        actor: Actor,
        ticket: Option<i64>,
        name: String,
    ) -> Result<Activity, StoreError> {
        self.run(move |conn, hub| {
            let (ticket_id, station, round, summary) = match ticket {
                Some(id) => {
                    let found = tickets::get(conn, id)?;

                    (
                        Some(id),
                        Some(found.summary.station),
                        Some(found.summary.round),
                        Some(found.summary),
                    )
                }
                None => (None, None, None, None),
            };

            let row = activity::insert(
                conn,
                now_millis(),
                &activity::NewActivity {
                    actor,
                    ticket_id,
                    kind: "secret.requested",
                    station,
                    round,
                    summary: format!("Requested the secret `{name}`"),
                    data: json!({ "name": name }),
                },
            )?;

            hub.publish(ActivityEvent {
                activity: row.clone(),
                ticket: summary,
            });

            Ok(row)
        })
        .await
    }

    /// The branch of the ticket's newest finished job that has one, with its head commit: what approving the ticket
    /// on the board merges. None when no job of the ticket finished with a branch.
    pub async fn mergeable_branch(&self, ticket_id: i64) -> Result<Option<(String, Option<String>)>, StoreError> {
        self.run(move |conn, _| jobs::mergeable_branch(conn, ticket_id)).await
    }

    /// Adds a runner that just connected (`id` is made for the connection; `runner` is the id from its hello), with no
    /// job yet. Tells the open event streams that the runners changed.
    pub async fn register_runner(
        &self,
        id: &str,
        runner: Option<&str>,
        version: &str,
        offer: &RunnerOffer,
    ) -> Result<(), StoreError> {
        let id = id.to_owned();
        let runner = runner.map(str::to_owned);
        let version = version.to_owned();
        let offer = offer.clone();

        self.run(move |conn, hub| {
            runners::register(conn, &id, runner.as_deref(), &version, &offer, now_millis())?;
            hub.publish_runners();

            Ok(())
        })
        .await
    }

    /// Replaces what a connected runner offers and tells the open event streams.
    pub async fn update_runner(&self, id: &str, offer: &RunnerOffer) -> Result<(), StoreError> {
        let id = id.to_owned();
        let offer = offer.clone();

        self.run(move |conn, hub| {
            runners::update(conn, &id, &offer, now_millis())?;
            hub.publish_runners();

            Ok(())
        })
        .await
    }

    /// Records how many jobs a connected runner runs now.
    pub async fn set_runner_busy(&self, id: &str, busy: u32) -> Result<(), StoreError> {
        let id = id.to_owned();

        self.run(move |conn, _| runners::set_busy(conn, &id, busy)).await
    }

    /// Marks a connected runner as seen now: its heartbeat. False when the runner has no row (it was pruned).
    pub async fn touch_runner(&self, id: &str) -> Result<bool, StoreError> {
        let id = id.to_owned();

        self.run(move |conn, _| runners::touch(conn, &id, now_millis())).await
    }

    /// Removes a runner whose connection ended and tells the open event streams.
    pub async fn remove_runner(&self, id: &str) -> Result<(), StoreError> {
        let id = id.to_owned();

        self.run(move |conn, hub| {
            runners::remove(conn, &id)?;
            hub.publish_runners();

            Ok(())
        })
        .await
    }

    /// The runners seen since `stale_before` (unix milliseconds), on this daemon and on any other that shares the
    /// database, oldest connection first.
    pub async fn live_runners(&self, stale_before: i64) -> Result<Vec<RunnerRow>, StoreError> {
        self.run(move |conn, _| runners::live(conn, stale_before)).await
    }

    /// Deletes the runners not seen since `stale_before` (a daemon that crashed left them); how many. Publishes
    /// nothing: the presence task compares what is live and does that.
    pub async fn prune_runners(&self, stale_before: i64) -> Result<u64, StoreError> {
        self.run(move |conn, _| runners::prune(conn, stale_before)).await
    }

    /// Opens (or replaces) the ticket's PR row as `open`.
    pub async fn open_pr(&self, ticket_id: i64, number: i64, url: &str, head: &str) -> Result<(), StoreError> {
        let url = url.to_owned();
        let head = head.to_owned();

        self.run(move |conn, _| prs::open(conn, ticket_id, number, &url, &head, now_millis()))
            .await
    }

    /// Sets the ticket's PR row to `state` (`merged` or `closed`).
    pub async fn set_pr_state(&self, ticket_id: i64, state: &str) -> Result<(), StoreError> {
        let state = state.to_owned();

        self.run(move |conn, _| prs::set_state(conn, ticket_id, &state, now_millis()))
            .await
    }

    /// The ticket's PR row, when it has one.
    pub async fn pr(&self, ticket_id: i64) -> Result<Option<PrRow>, StoreError> {
        self.run(move |conn, _| prs::get(conn, ticket_id)).await
    }

    /// Every open PR whose ticket sits at `station`, oldest first — the poller's worklist.
    pub async fn prs_open_at(&self, station: Station) -> Result<Vec<PrRow>, StoreError> {
        self.run(move |conn, _| prs::open_at_station(conn, station.as_str()))
            .await
    }

    /// Appends a `kind` activity row for the ticket at its current station, logged as the daemon's doing (the
    /// forge's `forge.merged` and `forge.merge_failed`) and publishes it.
    pub async fn log_forge(
        &self,
        ticket_id: i64,
        kind: &'static str,
        summary: String,
        data: Value,
    ) -> Result<(), StoreError> {
        self.log_forge_as(Actor::Daemon, ticket_id, kind, summary, data).await
    }

    pub(crate) async fn log_forge_as(
        &self,
        actor: Actor,
        ticket_id: i64,
        kind: &'static str,
        summary: String,
        data: Value,
    ) -> Result<(), StoreError> {
        self.run(move |conn, hub| {
            let event = tickets::record(conn, actor, ticket_id, kind, summary, data, now_millis())?;
            hub.publish(event);

            Ok(())
        })
        .await
    }

    /// The switch is shared by every daemon serving this board.
    pub async fn autopilot(&self) -> Result<bool, StoreError> {
        self.run(|conn, _| {
            let value: String = conn.query_row("SELECT value FROM settings WHERE key = 'autopilot'", (), |row| {
                row.get(0)
            })?;

            Ok(value == "on")
        })
        .await
    }

    /// Publish the change only once the setting and its activity row are both durable.
    pub async fn set_autopilot(&self, enabled: bool) -> Result<(), StoreError> {
        self.run(move |conn, hub| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let value = if enabled { "on" } else { "off" };
            tx.execute("UPDATE settings SET value = ?1 WHERE key = 'autopilot'", [value])?;

            let activity = activity::insert(
                &tx,
                now_millis(),
                &NewActivity {
                    actor: Actor::User,
                    ticket_id: None,
                    station: None,
                    round: None,
                    kind: "autopilot.updated",
                    summary: format!("Turned the autopilot {value}"),
                    data: json!({ "enabled": enabled }),
                },
            )?;

            tx.commit()?;
            hub.publish(ActivityEvent { activity, ticket: None });

            Ok(())
        })
        .await
    }

    pub async fn ticket(&self, id: i64) -> Result<Ticket, StoreError> {
        self.run(move |conn, _| tickets::get(conn, id)).await
    }

    /// The tickets of one station, or of all, oldest first.
    pub async fn tickets(&self, station: Option<Station>) -> Result<Vec<TicketSummary>, StoreError> {
        self.run(move |conn, _| tickets::list(conn, station)).await
    }

    pub async fn board(&self) -> Result<Board, StoreError> {
        self.run(|conn, _| tickets::board(conn)).await
    }

    /// Queues a job for the ticket at its current station, logged as `actor`'s doing. `role` is the station's
    /// default unless another role that serves the station is named (the frontend for dev, the scout for spec). A
    /// missing ticket is [`StoreError::NotFound`]; a station without a role, a role that does not serve it, or a
    /// ticket that has an open job, is [`StoreError::Conflict`].
    pub async fn dispatch_job(&self, actor: Actor, ticket: i64, role: Option<Role>) -> Result<Job, StoreError> {
        self.run(move |conn, hub| {
            let squad = Squad::load(conn)?;
            let queued = jobs::dispatch(conn, &squad, actor, ticket, role, now_millis())?;

            publish(hub, queued.event);

            Ok(queued.job)
        })
        .await
    }

    pub(crate) async fn fix_ci(&self, pr: PrRow, prompt: String) -> Result<Job, StoreError> {
        self.run(move |conn, hub| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let ticket = pr.ticket_id;
            let stored = prs::get(&tx, ticket)?.ok_or(StoreError::NotFound)?;
            if stored.state != "open" || stored.number != pr.number {
                return Err(StoreError::Conflict("PR changed before repair".into()));
            }
            prs::open(&tx, ticket, pr.number, &pr.url, &pr.head, now_millis())?;
            let mut squad = Squad::load(&tx)?;
            let agent = &mut squad.backend.agent;
            agent.prompt = Some(format!("{}\n{prompt}", agent.prompt.as_deref().unwrap_or_default()));
            agent
                .validate(Role::Backend)
                .map_err(|e| StoreError::Conflict(e.to_string()))?;
            let queued = jobs::enqueue(&tx, &squad, Actor::User, ticket, jobs::Dispatch::FixCi, now_millis())?;
            tx.commit()?;
            publish(hub, queued.event);
            Ok(queued.job)
        })
        .await
    }

    /// Cancels a queued or running job, freeing its seat. A job cancelled already is returned as it is and logs
    /// nothing; one that is done or failed is a [`StoreError::Conflict`].
    pub async fn cancel_job(&self, actor: Actor, id: i64) -> Result<Job, StoreError> {
        self.run(move |conn, hub| {
            let cancelled = jobs::cancel_job(conn, actor, id, now_millis())?;

            publish(hub, cancelled.event);

            Ok(cancelled.job)
        })
        .await
    }

    pub async fn job(&self, id: i64) -> Result<Job, StoreError> {
        self.run(move |conn, _| jobs::get(conn, id)).await
    }

    /// A page of jobs, newest first.
    pub async fn jobs(&self, query: JobQuery) -> Result<JobPage, StoreError> {
        self.run(move |conn, _| jobs::page(conn, query)).await
    }

    /// Every queued job with why it has not started, in the order the queue hands them out. Read in one go from the
    /// squad, the runners seen since `stale_before` (unix milliseconds) and the seats that are busy; nothing is stored.
    pub async fn waiting(&self, stale_before: i64) -> Result<Vec<WaitingJob>, StoreError> {
        self.run(move |conn, _| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
            let squad = Squad::load(&tx)?;

            queue::waiting(&tx, &squad, stale_before)
        })
        .await
    }

    /// The roles in flow order with their harness, model, seats and queue.
    pub async fn squad(&self) -> Result<SquadStatus, StoreError> {
        self.run(|conn, _| jobs::squad_status(conn, &Squad::load(conn)?)).await
    }

    /// Replaces the whole squad, logged as `actor`'s doing (`squad.updated`), in one transaction. Every role is
    /// validated first; an invalid one changes nothing. Applies to jobs queued from now on without a restart.
    pub async fn replace_squad(&self, actor: Actor, squad: Squad) -> Result<SquadStatus, StoreError> {
        squad
            .validate()
            .map_err(|error| StoreError::Conflict(error.to_string()))?;

        self.run(move |conn, hub| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

            Squad::replace(&tx, &squad)?;

            let activity = activity::insert(
                &tx,
                now_millis(),
                &NewActivity {
                    actor,
                    ticket_id: None,
                    kind: "squad.updated",
                    station: None,
                    round: None,
                    summary: "The squad was updated".to_owned(),
                    data: json!({ "roles": squad.roles().into_iter().map(|(role, _)| role.as_str()).collect::<Vec<_>>() }),
                },
            )?;

            tx.commit()?;

            let event = ActivityEvent {
                activity,
                ticket: None,
            };

            hub.publish(event);

            jobs::squad_status(conn, &Squad::load(conn)?)
        })
        .await
    }

    /// The default project as the database holds it: the repository jobs work in, the merge target, the declared
    /// secret references and the forge. The project with the lowest id; the defaults when there is none.
    pub async fn project(&self) -> Result<Project, StoreError> {
        self.default_project().await
    }

    /// The default project: the lowest id, or [`Project::default`] (id 0) when the database has none.
    pub async fn default_project(&self) -> Result<Project, StoreError> {
        self.run(|conn, _| Ok(Project::load(conn)?)).await
    }

    /// Every project, oldest first.
    pub async fn projects(&self) -> Result<Vec<Project>, StoreError> {
        self.run(|conn, _| Ok(Project::load_all(conn)?)).await
    }

    /// The project with this id, or [`StoreError::NotFound`].
    pub async fn project_by_id(&self, id: i64) -> Result<Project, StoreError> {
        self.run(move |conn, _| Project::load_by_id(conn, id)?.ok_or(StoreError::NotFound))
            .await
    }

    /// Adds a project, logged as `actor`'s doing (`project.created`), in one transaction. The payload is resolved
    /// (validated) first — an invalid one, or a name that is taken, is a conflict and changes nothing. A project on
    /// the plain forge needs a `repo`; an API forge may have none (the runner clones it).
    pub async fn create_project(&self, actor: Actor, payload: ProjectPayload) -> Result<Project, StoreError> {
        let project = payload
            .resolve_listed()
            .map_err(|error| StoreError::Conflict(error.to_string()))?;

        self.run(move |conn, hub| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

            projects::require_free_name(&tx, &project.name, None)?;

            let id = Project::insert(&tx, &project)?;

            let activity = activity::insert(
                &tx,
                now_millis(),
                &NewActivity {
                    actor,
                    ticket_id: None,
                    kind: "project.created",
                    station: None,
                    round: None,
                    summary: format!("Created the project `{}`", project.name),
                    data: json!({ "id": id, "name": project.name }),
                },
            )?;

            tx.commit()?;

            hub.publish(ActivityEvent { activity, ticket: None });

            Project::load_by_id(conn, id)?.ok_or(StoreError::NotFound)
        })
        .await
    }

    /// Replaces the default project, logged as `actor`'s doing (`project.updated`). The payload is resolved
    /// (validated) first — an invalid one is a conflict and changes nothing; a name left out keeps the current one.
    /// A database with no project gets it as its first. Applies without a restart: the daemon's running copy is
    /// swapped by the caller when this returns.
    pub async fn replace_project(&self, actor: Actor, payload: ProjectPayload) -> Result<Project, StoreError> {
        let keeps_name = !payload.has_name();
        let project = payload
            .resolve()
            .map_err(|error| StoreError::Conflict(error.to_string()))?;

        self.run(move |conn, hub| projects::replace(conn, hub, actor, None, project, keeps_name))
            .await
    }

    /// Replaces the project `id`, logged as `actor`'s doing (`project.updated` with the fields that changed). As
    /// [`Self::create_project`] it needs a `repo` on the plain forge; a name left out keeps the current one. A
    /// missing project is [`StoreError::NotFound`].
    pub async fn replace_project_by_id(
        &self,
        actor: Actor,
        id: i64,
        payload: ProjectPayload,
    ) -> Result<Project, StoreError> {
        let keeps_name = !payload.has_name();
        let project = payload
            .resolve_listed()
            .map_err(|error| StoreError::Conflict(error.to_string()))?;

        self.run(move |conn, hub| projects::replace(conn, hub, actor, Some(id), project, keeps_name))
            .await
    }

    /// Deletes the project `id`, logged as `actor`'s doing (`project.deleted`). A project that tickets belong to is
    /// a [`StoreError::Conflict`]; a missing one is [`StoreError::NotFound`].
    pub async fn delete_project(&self, actor: Actor, id: i64) -> Result<(), StoreError> {
        self.run(move |conn, hub| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

            let project = Project::load_by_id(&tx, id)?.ok_or(StoreError::NotFound)?;
            let tickets: i64 = tx.query_row("SELECT COUNT(*) FROM tickets WHERE project_id = ?1", [id], |row| {
                row.get(0)
            })?;

            if tickets > 0 {
                return Err(StoreError::Conflict(format!(
                    "the project `{}` has {tickets} ticket(s); move or finish them first",
                    project.name
                )));
            }

            tx.execute("DELETE FROM projects WHERE id = ?1", [id])?;

            let activity = activity::insert(
                &tx,
                now_millis(),
                &NewActivity {
                    actor,
                    ticket_id: None,
                    kind: "project.deleted",
                    station: None,
                    round: None,
                    summary: format!("Deleted the project `{}`", project.name),
                    data: json!({ "id": id, "name": project.name }),
                },
            )?;

            tx.commit()?;

            hub.publish(ActivityEvent { activity, ticket: None });

            Ok(())
        })
        .await
    }

    /// Starts the queued job a runner can run, in queue order (design 5): a ticket already in flight (rework) before
    /// a new ticket, oldest first within each group. `harnesses` and `runtimes` are what the runner offers; a job is
    /// taken when it needs only those and its role has a free seat. It runs on that seat and on the branch
    /// `kanban/<ticket>`, logged as the runner's doing. The claim also mints the job's scoped MCP token (design 6),
    /// returned with the job; only its hash is stored. None when no such job waits.
    pub async fn claim_next(
        &self,
        harnesses: &[Harness],
        runtimes: &[RuntimeKind],
        labels: &[String],
        runner: Option<&str>,
    ) -> Result<Option<Claimed>, StoreError> {
        let harnesses = harnesses.to_vec();
        let runtimes = runtimes.to_vec();
        let labels = labels.to_vec();
        let runner = runner.map(str::to_owned);

        self.run(move |conn, hub| {
            let squad = Squad::load(conn)?;
            let Some(started) = jobs::claim_next(
                conn,
                &squad,
                &harnesses,
                &runtimes,
                &labels,
                runner.as_deref(),
                now_millis(),
            )?
            else {
                return Ok(None);
            };

            publish(hub, started.event);

            Ok(Some(Claimed {
                job: started.job,
                mcp_token: started.mcp_token.expect("a claim always mints a token"),
            }))
        })
        .await
    }

    /// The open job a scoped MCP `token` belongs to, or none when the token is unknown or its job has ended.
    pub async fn job_token_job(&self, token: &str) -> Result<Option<i64>, StoreError> {
        let token = token.to_owned();

        self.run(move |conn, _| job_tokens::job_of(conn, &token)).await
    }

    /// The end of an asking turn releases a runner slot. An answer that raced it needs a fresh
    /// start too, otherwise the old turn's final message would close the resumed job.
    pub(crate) async fn release_turn(&self, id: i64) -> Result<bool, StoreError> {
        self.run(move |conn, hub| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let changed = tx.execute(
                "UPDATE jobs SET turn='released',seat=NULL,
                state=CASE WHEN state='running' THEN 'queued' ELSE state END
                WHERE id=?1 AND turn='asking' AND state IN ('running','parked')",
                [id],
            )?;
            if changed == 0 {
                return Ok(false);
            }
            let job = jobs::get(&tx, id)?;
            let event = if job.state == crate::model::JobState::Queued {
                Some(jobs::record(
                    &tx,
                    Actor::Runner,
                    "job.queued",
                    &job,
                    format!("Queued {} after the answer", job.key),
                    now_millis(),
                )?)
            } else {
                None
            };
            tx.commit()?;
            publish(hub, event);
            Ok(true)
        })
        .await
    }

    pub(crate) async fn resume_answer(&self, id: i64) -> Result<Option<String>, StoreError> {
        self.run(move |conn, _| {
            Ok(conn.query_row("SELECT resume_answer FROM jobs WHERE id=?1", [id], |row| row.get(0))?)
        })
        .await
    }

    /// Ends a running job, logged as the runner's doing, and frees its seat. Any other job is a
    /// [`StoreError::Conflict`].
    pub async fn finish_job(&self, id: i64, outcome: JobOutcome) -> Result<Job, StoreError> {
        self.finish_job_as(Actor::Runner, id, outcome).await
    }

    /// As [`Self::finish_job`], logged as `actor`'s doing (the runner reports through the socket, an agent through
    /// MCP's `task_done`).
    pub async fn finish_job_as(&self, actor: Actor, id: i64, outcome: JobOutcome) -> Result<Job, StoreError> {
        self.finish_with_verdict(actor, id, None, outcome).await
    }

    /// An explicit MCP verdict takes precedence over the closing line.
    pub(crate) async fn finish_with_verdict(
        &self,
        actor: Actor,
        id: i64,
        verdict: Option<&'static str>,
        outcome: JobOutcome,
    ) -> Result<Job, StoreError> {
        self.run(move |conn, hub| {
            let finished = jobs::finish_as(conn, actor, id, verdict, outcome, now_millis())?;

            hub.publish(finished.report);
            hub.publish(finished.event);

            Ok(finished.job)
        })
        .await
    }

    /// Fails the running jobs among `ids` with `message`, logged as the daemon's doing; a job that is not running any
    /// more is left alone. Returns the jobs it failed.
    pub async fn fail_jobs(&self, ids: Vec<i64>, message: String) -> Result<Vec<Job>, StoreError> {
        self.run(move |conn, hub| fail_running(conn, hub, Some(&ids), &message))
            .await
    }

    /// Fails every running job with `message`, logged as the daemon's doing: the daemon starts with no runner
    /// connected, so a job that was running cannot be.
    pub async fn fail_running_jobs(&self, message: String) -> Result<Vec<Job>, StoreError> {
        self.run(move |conn, hub| fail_running(conn, hub, None, &message)).await
    }

    /// Stores an event of a running job and publishes it to the job event stream. None when the job is not running
    /// or its log is full; a missing job is [`StoreError::NotFound`].
    pub async fn append_job_event(&self, job: i64, event: JobEvent) -> Result<Option<JobEventRow>, StoreError> {
        self.run(move |conn, hub| {
            let Some(notice) = job_events::append(conn, job, event, now_millis())? else {
                return Ok(None);
            };

            let row = notice.row.clone();
            hub.publish_job_event(notice);

            Ok(Some(row))
        })
        .await
    }

    /// A page of a job's events, oldest first, after `after`.
    pub async fn job_events(&self, job: i64, after: Option<i64>, limit: usize) -> Result<JobEventPage, StoreError> {
        self.run(move |conn, _| job_events::page(conn, job, after, limit)).await
    }

    /// A page of the activity log, newest first.
    pub async fn activity(&self, query: ActivityQuery) -> Result<ActivityPage, StoreError> {
        self.run(move |conn, _| activity::page(conn, query)).await
    }

    /// Every activity row, oldest first — the export behind Settings → Data.
    pub async fn all_activity(&self) -> Result<Vec<Activity>, StoreError> {
        self.run(|conn, _| activity::all(conn)).await
    }

    /// As [`Self::activity`] for one ticket, or [`StoreError::NotFound`] when it does not exist.
    pub async fn ticket_activity(
        &self,
        id: i64,
        before: Option<i64>,
        limit: usize,
    ) -> Result<ActivityPage, StoreError> {
        self.run(move |conn, _| {
            tickets::get(conn, id)?;

            activity::page(
                conn,
                ActivityQuery {
                    before,
                    limit,
                    ticket: Some(id),
                },
            )
        })
        .await
    }

    /// Adds a comment to the ticket, logged as `actor`'s doing (`comment.created`); `job_id` is the job whose agent
    /// wrote it. A missing ticket is [`StoreError::NotFound`]; a job that is not running, not of the ticket, or at
    /// [`MAX_COMMENTS_PER_JOB`] is [`StoreError::Conflict`].
    pub async fn add_comment(
        &self,
        actor: Actor,
        ticket: i64,
        job_id: Option<i64>,
        body: String,
    ) -> Result<Comment, StoreError> {
        self.comment(actor, ticket, job_id, body, "comment").await
    }

    pub(crate) async fn comment(
        &self,
        actor: Actor,
        ticket: i64,
        job_id: Option<i64>,
        body: String,
        kind: &'static str,
    ) -> Result<Comment, StoreError> {
        self.run(move |conn, hub| {
            let created = comments::create(conn, actor, ticket, job_id, &body, now_millis(), kind)?;
            hub.publish(created.event);

            Ok(created.comment)
        })
        .await
    }

    /// A page of the ticket's comments, oldest first, after `after`, or [`StoreError::NotFound`] when the ticket does
    /// not exist.
    pub async fn comments(&self, ticket: i64, after: Option<i64>, limit: usize) -> Result<CommentPage, StoreError> {
        self.run(move |conn, _| comments::page(conn, ticket, after, limit))
            .await
    }

    /// The rows after `after`, oldest first, each with its ticket as it is now.
    pub async fn replay(&self, after: i64) -> Result<Replay, StoreError> {
        self.run(move |conn, _| activity::replay(conn, after)).await
    }

    pub async fn preferences(&self) -> Result<Preferences, StoreError> {
        self.run(|conn, _| preferences::get(conn)).await
    }

    /// Stores the theme and, when the update has them, the column styles (replacing the whole map); returns what is
    /// stored.
    pub async fn set_preferences(&self, update: PreferencesUpdate) -> Result<Preferences, StoreError> {
        self.run(move |conn, _| preferences::set(conn, update)).await
    }

    /// The activity retention in days (Settings → Data); none when it is not set, which keeps the log forever.
    pub async fn retention_days(&self) -> Result<Option<u32>, StoreError> {
        self.run(|conn, _| preferences::retention_days(conn)).await
    }

    /// Sets the activity retention in days (none keeps the log forever), logged as `actor`'s `retention.updated`,
    /// and prunes at once — the prune is logged as the daemon's `retention.pruned` when rows went. Returns how many
    /// rows the prune deleted.
    pub async fn set_retention(&self, actor: Actor, days: Option<u32>) -> Result<u64, StoreError> {
        if let Some(days) = days
            && (days == 0 || days > MAX_RETENTION_DAYS)
        {
            return Err(StoreError::Conflict(format!(
                "retention_days must be null or 1 to {MAX_RETENTION_DAYS} days, not {days}"
            )));
        }

        self.run(move |conn, hub| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

            preferences::set_retention_days(&tx, days)?;

            let updated = activity::insert(
                &tx,
                now_millis(),
                &NewActivity {
                    actor,
                    ticket_id: None,
                    kind: "retention.updated",
                    station: None,
                    round: None,
                    summary: match days {
                        Some(days) => format!("Set the activity retention to {days} days"),
                        None => "Set the activity retention to keep forever".to_owned(),
                    },
                    data: json!({ "retention_days": days }),
                },
            )?;

            let pruned = activity::prune_retention(&tx, days)?;

            tx.commit()?;

            hub.publish(ActivityEvent {
                activity: updated,
                ticket: None,
            });

            if let Some(event) = pruned.event {
                hub.publish(event);
            }

            Ok(pruned.deleted)
        })
        .await
    }

    /// Prunes the activity rows past the stored retention (nothing when none is set), logged as the daemon's
    /// `retention.pruned` when rows went. Runs at daemon start and then periodically. Returns how many rows went.
    pub async fn prune_activity(&self) -> Result<u64, StoreError> {
        self.run(move |conn, hub| {
            let days = preferences::retention_days(conn)?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

            let pruned = activity::prune_retention(&tx, days)?;

            tx.commit()?;

            if let Some(event) = pruned.event {
                hub.publish(event);
            }

            Ok(pruned.deleted)
        })
        .await
    }

    /// Stores an uploaded image (already checked: an allowed type, its bytes matching it, within the size limit) and
    /// returns where it is served. It belongs to no ticket: the Markdown that links it is the only tie.
    pub async fn add_attachment(&self, content_type: String, data: Vec<u8>) -> Result<AttachmentInfo, StoreError> {
        self.run(move |conn, _| attachments::create(conn, &content_type, data, now_millis()))
            .await
    }

    /// The uploaded image with this id, or [`StoreError::NotFound`].
    pub async fn attachment(&self, id: i64) -> Result<Attachment, StoreError> {
        self.run(move |conn, _| attachments::get(conn, id)).await
    }

    /// Stores a session (by the hash of its id) that lasts until `expires_at`, and prunes the expired ones.
    /// Stores a session made from the daemon token: it belongs to no user.
    pub async fn create_session(&self, id_hash: String, expires_at: i64) -> Result<(), StoreError> {
        self.run(move |conn, _| sessions::create(conn, &id_hash, now_millis(), expires_at, None))
            .await
    }

    /// Stores a session made by a password sign-in, belonging to `user_id`.
    pub async fn create_user_session(&self, user_id: i64, id_hash: String, expires_at: i64) -> Result<(), StoreError> {
        self.run(move |conn, _| sessions::create(conn, &id_hash, now_millis(), expires_at, Some(user_id)))
            .await
    }

    /// True when a session with this id hash exists and has not expired.
    pub async fn session_is_valid(&self, id_hash: String) -> Result<bool, StoreError> {
        self.run(move |conn, _| sessions::is_valid(conn, &id_hash, now_millis()))
            .await
    }

    /// The user a live session belongs to (a password sign-in); none for a token session.
    pub async fn session_user(&self, id_hash: String) -> Result<Option<User>, StoreError> {
        self.run(move |conn, _| sessions::user_of(conn, &id_hash, now_millis()))
            .await
    }

    pub async fn delete_session(&self, id_hash: String) -> Result<(), StoreError> {
        self.run(move |conn, _| sessions::delete(conn, &id_hash)).await
    }

    /// Creates a board user with `password` (stored as an Argon2id hash); an invalid or taken username is a conflict.
    pub async fn create_user(&self, username: &str, password: &str) -> Result<User, StoreError> {
        if !users::is_valid_username(username) {
            return Err(StoreError::Conflict(format!(
                "username must be 1 to {} characters of letters, digits and `- _ .`, not starting with `-`, not `{username}`",
                users::MAX_USERNAME_CHARS
            )));
        }

        let username = username.to_owned();
        let password = password.to_owned();

        self.run(move |conn, _| users::create(conn, &username, &password)).await
    }

    /// The user when `username` and `password` match; none otherwise (the answer never tells which failed).
    pub async fn verify_user(&self, username: &str, password: &str) -> Result<Option<User>, StoreError> {
        let username = username.to_owned();
        let password = password.to_owned();

        self.run(move |conn, _| users::verify(conn, &username, &password)).await
    }

    /// Every board user, oldest first; names only, never hashes.
    pub async fn users(&self) -> Result<Vec<User>, StoreError> {
        self.run(|conn, _| users::list(conn)).await
    }

    /// Runs `work` on a blocking thread with the connection locked.
    async fn run<T, F>(&self, work: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection, &EventHub) -> Result<T, StoreError> + Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        let hub = self.hub.clone();

        tokio::task::spawn_blocking(move || {
            // A panic in an earlier call rolled its transaction back; the connection is still sound.
            let mut conn = conn.lock().unwrap_or_else(PoisonError::into_inner);

            work(&mut conn, &hub)
        })
        .await?
    }
}

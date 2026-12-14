//! The shapes the API sends and receives: tickets, jobs, the squad, activity rows, the board and the preferences.
//!
//! Times are stored as unix milliseconds and sent as RFC 3339 UTC strings.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use harness_useful_kanban_protocol::runner::Limits;
use harness_useful_kanban_protocol::{AgentConfig, Effort, JobKey, Role, RuntimeKind, Station, Usage};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A ticket as the board lists it.
#[derive(Debug, Clone, Serialize)]
pub struct TicketSummary {
    pub id: i64,
    pub title: String,
    pub station: Station,
    pub round: i64,
    pub updated_at: String,
    /// The newest job at the ticket's current station in its current round, in any state; none before the first
    /// dispatch of the round (after a rework bounce, until the ticket is dispatched again).
    pub job: Option<JobBadge>,
    /// The ticket's pull request on a forge, once one is open (design 10); the card links it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<PrBadge>,
    /// The id of the project the ticket belongs to; null when the board had no project when it was made.
    pub project: Option<i64>,
}

/// What a card shows of a ticket's pull request.
#[derive(Debug, Clone, Serialize)]
pub struct PrBadge {
    pub number: i64,
    pub url: String,
}

/// What a card shows of a job.
#[derive(Debug, Clone, Serialize)]
pub struct JobBadge {
    pub id: i64,
    pub key: JobKey,
    pub role: Role,
    pub seat: Option<String>,
    pub state: JobState,
}

/// Where a job is in its life: `queued`, then `running`, then `done` or `failed`; `parked` while it waits for the
/// PM's answer to its question (its seat is freed); `cancelled` from `queued`, `running` or `parked`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Parked,
    Done,
    Failed,
    Cancelled,
}

/// The text is not the name of a job state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownJobState(pub String);

impl fmt::Display for UnknownJobState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unknown job state `{}`; the states are queued, running, parked, done, failed, cancelled",
            self.0
        )
    }
}

impl std::error::Error for UnknownJobState {}

impl JobState {
    pub const ALL: [JobState; 6] = [
        Self::Queued,
        Self::Running,
        Self::Parked,
        Self::Done,
        Self::Failed,
        Self::Cancelled,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Parked => "parked",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// True while the job still holds its ticket: no other job can be dispatched for it.
    pub const fn is_open(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Parked)
    }
}

impl FromStr for JobState {
    type Err = UnknownJobState;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|state| state.as_str() == text)
            .ok_or_else(|| UnknownJobState(text.to_owned()))
    }
}

/// A job: one role's work on one ticket at one station.
#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub id: i64,
    pub key: JobKey,
    pub ticket_id: i64,
    pub station: Station,
    pub role: Role,
    /// The ticket's stored round, from 0; the key shows it from 1.
    pub round: i64,
    pub attempt: i64,
    pub seat: Option<String>,
    pub harness: String,
    pub model: Option<String>,
    /// How hard the model thinks; copied from the role when the job was queued.
    pub effort: Option<Effort>,
    pub runtime: RuntimeKind,
    /// The container image of a `docker` job.
    pub image: Option<String>,
    /// What the job's agent may do and is asked to do, beyond the harness's safe defaults; copied from the role when
    /// the job was queued.
    pub agent: AgentConfig,
    /// What bounds the job; copied from the role when the job was queued.
    pub limits: Limits,
    /// The secret references the job gets, as environment variable name to reference; copied from the role when
    /// the job was queued. References only, never values (design 9). Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    pub state: JobState,
    /// The summary of a job that is `done`, or the message of one that `failed`.
    pub result: Option<String>,
    /// A checking job can request another round of development.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    /// The watcher records the event that caused this turn so a restart never repeats it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<i64>,
    #[serde(skip)]
    pub retry_of: Option<i64>,
    /// The git branch the job works on; set when a runner takes it.
    pub branch: Option<String>,
    /// The commit the branch pointed at when the job finished as `done`.
    pub head: Option<String>,
    /// What the run cost, as the CLI reported it with the done frame (design 12); none when it reported nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// The id of the runner that took the job, from its hello; none when the runner sent no id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    /// Why a queued job is not running yet. Worked out when the job is read and never stored, so it is never in an
    /// activity row; only a queued job read through the jobs API carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Waiting>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub updated_at: String,
}

/// Why a queued job has not started, as the first check that fails says (see `store::queue`). Sent as
/// `{"kind": "no_runtime", "runtime": "docker", "message": "..."}`: the fields of the kind, and a `message` the
/// daemon writes so a client can show it as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(remote = "Self", tag = "kind", rename_all = "snake_case")]
pub enum Waiting {
    /// No runner is connected at all.
    NoRunner,
    /// Runners are connected, but none offers the job's harness.
    NoHarness { harness: String },
    /// Some runner offers the harness, but none of those offers the job's runtime.
    NoRuntime { runtime: RuntimeKind },
    /// Some runner offers the harness and the runtime, but none of those has every label the role requires.
    NoLabels { labels: Vec<String> },
    /// A runner could take the job, but every seat of its role is busy.
    SeatsBusy { role: Role, seats: u32 },
    /// A seat is free, but every runner that fits the job runs as many jobs as it has slots.
    SlotsFull,
    /// Nothing holds the job back but the queue: it is waiting for its turn.
    InQueue,
}

impl Waiting {
    /// The sentence that says it.
    pub fn message(&self) -> String {
        match self {
            Self::NoRunner => "No runner is connected".to_owned(),
            Self::NoHarness { harness } => format!("No connected runner offers {harness}"),
            Self::NoRuntime { runtime } => format!("No connected runner offers {}", runtime.as_str()),
            Self::NoLabels { labels } => format!("No connected runner has the labels {}", labels.join(", ")),
            Self::SeatsBusy { role, seats } => {
                format!("All {seats} {} seat(s) are busy", role.as_str().replace('_', " "))
            }
            Self::SlotsFull => "Every matching runner is busy".to_owned(),
            Self::InQueue => "Waiting its turn in the queue".to_owned(),
        }
    }
}

impl Serialize for Waiting {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WithMessage<'a> {
            #[serde(flatten, with = "Waiting")]
            reason: &'a Waiting,
            message: String,
        }

        WithMessage {
            reason: self,
            message: self.message(),
        }
        .serialize(serializer)
    }
}

/// A queued job and why it waits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WaitingJob {
    pub job_id: i64,
    pub ticket_id: i64,
    pub reason: Waiting,
}

/// The queued jobs that wait, with the reason each does; `GET /api/queue`.
#[derive(Debug, Serialize)]
pub struct Queue {
    pub waiting: Vec<WaitingJob>,
}

/// One page of jobs, newest first.
#[derive(Debug, Serialize)]
pub struct JobPage {
    pub items: Vec<Job>,
    /// Pass it as `before` to get the next page; `None` on the last page.
    pub next_before: Option<i64>,
}

/// The squad as it stands: every role in flow order.
#[derive(Debug, Serialize)]
pub struct SquadStatus {
    pub roles: Vec<RoleStatus>,
}

/// One role: what it runs on, its seats and how many jobs wait for it.
#[derive(Debug, Serialize)]
pub struct RoleStatus {
    pub role: Role,
    /// The stations the role works.
    pub stations: Vec<Station>,
    pub harness: String,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub runtime: RuntimeKind,
    pub image: Option<String>,
    /// What the role's agent may do and is asked to do, beyond the harness's safe defaults.
    pub agent: AgentConfig,
    /// Runner labels this role's jobs need.
    pub requires: Vec<String>,
    /// What bounds the role's jobs.
    pub limits: Limits,
    /// The secret references the role's jobs get, as environment variable name to reference (never values).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    pub seats: Vec<SeatStatus>,
    pub queued: i64,
}

/// A seat and the job running on it, if any.
#[derive(Debug, Serialize)]
pub struct SeatStatus {
    pub id: String,
    pub job: Option<Job>,
}

/// One thing a job's agent did, as stored.
#[derive(Debug, Clone, Serialize)]
pub struct JobEventRow {
    pub id: i64,
    pub job_id: i64,
    pub at: String,
    /// `progress`, `tool`, `message`, `usage` or `ask`.
    pub kind: String,
    /// The event as the runner sent it, with its `type`.
    pub data: Value,
}

/// What the event stream carries for a job event: the row and the ticket the job works on.
#[derive(Debug, Clone, Serialize)]
pub struct JobEventNotice {
    #[serde(flatten)]
    pub row: JobEventRow,
    pub ticket_id: i64,
}

/// One page of a job's events, oldest first.
#[derive(Debug, Serialize)]
pub struct JobEventPage {
    pub items: Vec<JobEventRow>,
    /// Pass it as `after` to get the next page; `None` on the last page.
    pub next_after: Option<i64>,
}

/// A ticket with everything the detail view shows.
#[derive(Debug, Clone, Serialize)]
pub struct Ticket {
    #[serde(flatten)]
    pub summary: TicketSummary,
    pub description: String,
    /// The PM's spec of the ticket, written with `ticket_spec`; empty until then.
    pub spec: String,
    /// The acceptance criteria of the ticket; empty until the PM writes them.
    pub acceptance: String,
    /// The PM's route for the ticket: the stations it will pass through, starting at the current one; empty means
    /// the full train.
    pub route: Vec<Station>,
    pub created_at: String,
}

/// A board user (multi-user sign-in, design 12): the username only, never the password hash.
#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub created_at: String,
}

/// One row of the append-only activity log.
#[derive(Debug, Clone, Serialize)]
pub struct Activity {
    pub id: i64,
    pub at: String,
    pub ticket_id: Option<i64>,
    pub kind: String,
    pub actor: String,
    pub station: Option<String>,
    pub round: Option<i64>,
    pub summary: String,
    pub data: Value,
}

/// What the event stream carries: a new activity row and the summary of its ticket.
#[derive(Debug, Clone, Serialize)]
pub struct ActivityEvent {
    pub activity: Activity,
    pub ticket: Option<TicketSummary>,
}

/// One page of the activity log, newest first.
#[derive(Debug, Serialize)]
pub struct ActivityPage {
    pub items: Vec<Activity>,
    /// Pass it as `before` to get the next page; `None` on the last page.
    pub next_before: Option<i64>,
}

/// One column of the board.
#[derive(Debug, Serialize)]
pub struct BoardStation {
    pub id: Station,
    pub label: &'static str,
    pub tickets: Vec<TicketSummary>,
}

/// Every station in flow order with its tickets, and the id of the newest activity row at the time of reading.
#[derive(Debug, Serialize)]
pub struct Board {
    pub stations: Vec<BoardStation>,
    pub cursor: i64,
}

/// The colour theme the board uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Light,
    Dark,
}

impl Theme {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// The theme stored under that name, if it is one.
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::System, Self::Light, Self::Dark]
            .into_iter()
            .find(|theme| theme.as_str() == name)
    }
}

/// The board layout selected by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BoardView {
    Classic,
    Reactor,
}

impl BoardView {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Reactor => "reactor",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Classic, Self::Reactor]
            .into_iter()
            .find(|view| view.as_str() == name)
    }
}

/// The icons a column may show, by name; the frontend's icon set mirrors this list.
pub const COLUMN_ICONS: [&str; 22] = [
    "circle",
    "circle-dashed",
    "circle-dot",
    "circle-dot-dashed",
    "circle-check",
    "circle-check-big",
    "circle-x",
    "circle-slash",
    "circle-pause",
    "circle-play",
    "circle-stop",
    "circle-ellipsis",
    "circle-question-mark",
    "git-pull-request",
    "git-merge",
    "eye",
    "shield-check",
    "flask-conical",
    "code",
    "pencil-ruler",
    "inbox",
    "archive",
];

/// The colours a column may take, by name; the frontend's palette mirrors this list.
pub const COLUMN_COLORS: [&str; 9] = [
    "gray", "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple",
];

/// How one board column looks: an icon and a colour, each from its allowlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnStyle {
    pub icon: String,
    pub color: String,
}

impl ColumnStyle {
    /// True when the icon and the colour are both on their allowlists.
    pub fn is_valid(&self) -> bool {
        COLUMN_ICONS.contains(&self.icon.as_str()) && COLUMN_COLORS.contains(&self.color.as_str())
    }
}

/// The settings the server keeps for the board. `columns` holds only the overrides of the default column styles,
/// by station id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Preferences {
    pub theme: Theme,
    pub board_view: BoardView,
    pub columns: BTreeMap<String, ColumnStyle>,
}

/// Omitted preferences stay unchanged. Supplying columns replaces the whole map.
#[derive(Debug, Clone, Deserialize)]
pub struct PreferencesUpdate {
    pub theme: Option<Theme>,
    pub board_view: Option<BoardView>,
    #[serde(default)]
    pub columns: Option<BTreeMap<String, ColumnStyle>>,
}

/// A comment on a ticket, from the user (`user`), an agent (`mcp`) or a job's agent (`job#<id>`).
#[derive(Debug, Clone, Serialize)]
pub struct Comment {
    pub kind: String,
    pub id: i64,
    pub ticket_id: i64,
    pub at: String,
    pub actor: String,
    pub job_id: Option<i64>,
    /// Markdown.
    pub body: String,
}

/// One page of a ticket's comments, oldest first.
#[derive(Debug, Serialize)]
pub struct CommentPage {
    pub items: Vec<Comment>,
    /// Pass it as `after` to get the next page; `None` on the last page.
    pub next_after: Option<i64>,
}

/// What the API says about an uploaded image: where to link it and what it is. Never the bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttachmentInfo {
    pub id: i64,
    /// `/api/attachments/<id>`: the URL the ticket's Markdown links to.
    pub url: String,
    pub content_type: String,
    /// The image's size in bytes.
    pub size: i64,
}

/// An uploaded image with its bytes. `Debug` leaves the bytes out so a log line can never carry them.
#[derive(Clone, PartialEq, Eq)]
pub struct Attachment {
    pub id: i64,
    pub content_type: String,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attachment")
            .field("id", &self.id)
            .field("content_type", &self.content_type)
            .field("size", &self.data.len())
            .finish()
    }
}

/// The URL an attachment is served at, and the text a ticket links it with.
pub fn attachment_url(id: i64) -> String {
    format!("/api/attachments/{id}")
}

/// Formats unix milliseconds as an RFC 3339 UTC string with millisecond precision.
pub fn rfc3339(millis: i64) -> String {
    let timestamp = jiff::Timestamp::from_millisecond(millis).unwrap_or(jiff::Timestamp::UNIX_EPOCH);

    timestamp.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// The current time in unix milliseconds.
pub fn now_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

impl Job {
    pub(crate) fn is_ci_fix(&self) -> bool {
        self.station == Station::AwaitingApproval && self.role == Role::Backend
    }
}

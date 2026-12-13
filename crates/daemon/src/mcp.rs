//! The MCP server at `/mcp`: the board's tools for an agent, over Streamable HTTP.
//!
//! The server is stateless (no `Mcp-Session-Id`) and answers every `POST` with one JSON body, so `GET` and `DELETE`
//! are 405. The auth, `Host` and `Origin` checks run before it, in [`crate::auth::guard`], which also decides the
//! request's scope (design 6): PM tools require a running PM job. Board tools require the master token.
//! Each tool returns the JSON the REST route returns as one text block. Bad input and a missing ticket come back as
//! a tool result with `isError`; a store failure is a JSON-RPC internal error whose cause is only logged.

use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header::ALLOW;
use axum::response::{IntoResponse, Response};
use harness_useful_kanban_protocol::{JobEvent, Role, Station};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, ErrorData, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::VERSION;
use crate::api::ApiError;
use crate::auth::McpScope;
use crate::model::{ActivityPage, Attachment, Comment, Job, JobEventRow, JobPage, JobState};
use crate::state::AppState;
use crate::store::{ActivityQuery, Actor, JobOutcome, JobQuery, Store, StoreError};
use crate::validate;

/// Where the MCP server is mounted.
pub const PATH: &str = "/mcp";

/// The name the server reports in `serverInfo`.
const SERVER_NAME: &str = "harness-useful-kanban";

/// True for `/mcp` and anything under it.
pub fn is_mcp_path(path: &str) -> bool {
    path == PATH || path.strip_prefix(PATH).is_some_and(|rest| rest.starts_with('/'))
}

/// The MCP service for `store`, refusing request bodies over `max_body` bytes with 413.
///
/// rmcp checks the `Host` and `Origin` headers itself, but only against its own allowlists. Both are switched off
/// here: [`crate::auth::guard`] has already refused a foreign `Host` or `Origin` by the daemon's own rules.
pub fn service(state: AppState, max_body: usize) -> StreamableHttpService<Kanban, NeverSessionManager> {
    service_with_scope(state, max_body, Scope::Master)
}

/// A scoped token limits job tools to one job and its ticket.
pub fn scoped_service(
    state: AppState,
    max_body: usize,
    job_id: i64,
) -> StreamableHttpService<Kanban, NeverSessionManager> {
    service_with_scope(state, max_body, Scope::Job(job_id))
}

fn service_with_scope(
    state: AppState,
    max_body: usize,
    scope: Scope,
) -> StreamableHttpService<Kanban, NeverSessionManager> {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_max_request_body_bytes(max_body)
        .disable_allowed_hosts()
        .disable_allowed_origins();

    StreamableHttpService::new(
        move || {
            Ok(Kanban {
                store: state.store.clone(),
                state: state.clone(),
                scope,
            })
        },
        NeverSessionManager::default().into(),
        config,
    )
}

/// The `/mcp` route's handler: builds the service for the scope [`crate::auth::guard_mcp`] put in the request and
/// answers the request with it.
///
/// rmcp answers its own rejections — 405, 406, 413, 415 — in plain text; the daemon answers every failure in its
/// JSON error shape instead, so a client always reads one form (MCP security review). The 405 keeps its `Allow`
/// header.
pub async fn entry(state: AppState, scope: McpScope, max_body: usize, request: Request) -> Response {
    use tower::ServiceExt as _;

    let service = match scope {
        McpScope::Master => service(state.clone(), max_body),
        McpScope::Job(job_id) => scoped_service(state.clone(), max_body, job_id),
    };

    match service.oneshot(request).await {
        Ok(response)
            if matches!(
                response.status(),
                StatusCode::METHOD_NOT_ALLOWED
                    | StatusCode::NOT_ACCEPTABLE
                    | StatusCode::PAYLOAD_TOO_LARGE
                    | StatusCode::UNSUPPORTED_MEDIA_TYPE
            ) =>
        {
            let status = response.status();
            let allow = (status == StatusCode::METHOD_NOT_ALLOWED)
                .then(|| response.headers().get(ALLOW).cloned())
                .flatten();

            let error = match status {
                StatusCode::METHOD_NOT_ALLOWED => ApiError::MethodNotAllowed,
                StatusCode::NOT_ACCEPTABLE => ApiError::NotAcceptable,
                StatusCode::PAYLOAD_TOO_LARGE => ApiError::PayloadTooLarge,
                _ => ApiError::UnsupportedMediaType,
            };

            let mut mapped = error.into_response();

            if let Some(allow) = allow {
                mapped.headers_mut().insert(ALLOW, allow);
            }

            mapped
        }
        Ok(response) => response.map(axum::body::Body::new),
        Err(_) => ApiError::Internal.into_response(),
    }
}

/// Board operations and job-scoped operations have separate authorization checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Master,
    Job(i64),
}

/// The tools, over the same store the REST API uses. `scope` is what the caller's token unlocked.
#[derive(Debug, Clone)]
pub struct Kanban {
    store: Store,
    /// The whole state: the projects (a `task_done` without a `head` reads the branch's commit from its ticket's
    /// project) and the forge flow on moves to `awaiting_approval` and `merge` (design 10).
    state: AppState,
    scope: Scope,
}

impl Kanban {
    /// The master scope for the stdio server (the `mcp` command): every tool. The client spawned this process, so
    /// there is no token to check — the caller is a local process of the same user.
    pub fn master(state: AppState) -> Self {
        Self {
            store: state.store.clone(),
            state,
            scope: Scope::Master,
        }
    }
}

/// Serves the board's tools over stdio (the `mcp` command): the client spawns this process and speaks
/// newline-delimited JSON-RPC over stdin/stdout, so no HTTP, token, `Host` or `Origin` check applies. Runs until
/// the client closes stdin.
pub async fn serve_stdio(state: AppState) -> Result<(), String> {
    let server = rmcp::serve_server(Kanban::master(state), rmcp::transport::stdio())
        .await
        .map_err(|error| error.to_string())?;

    server.waiting().await.map_err(|error| error.to_string())?;

    Ok(())
}

#[derive(Deserialize, JsonSchema)]
struct TicketRef {
    /// The ticket's id.
    id: i64,
}

#[derive(Deserialize, JsonSchema)]
struct TicketAttachment {
    /// The ticket's id.
    ticket: i64,
    /// The attachment's id: the number in the ticket's `![…](/api/attachments/<id>)` link.
    attachment: i64,
}

#[derive(Deserialize, JsonSchema)]
struct NewTicket {
    /// A short title, 1 to 200 characters.
    title: String,
    /// The ticket's text, at most 20000 characters. Empty when left out.
    description: Option<String>,
    /// The id of the project the ticket belongs to (see `project_list`). The default project when left out.
    project: Option<i64>,
}

#[derive(Deserialize, JsonSchema)]
struct DispatchJob {
    /// The id of the ticket to run a job for.
    ticket: i64,
    /// The role to run the job as. The station's default when left out; the frontend for dev, the scout for spec.
    role: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct CancelJob {
    /// The job's id.
    job: i64,
}

#[derive(Deserialize, JsonSchema)]
struct JobFilter {
    /// Only the jobs of this ticket. Every job when left out.
    ticket: Option<i64>,
    /// Only the jobs in this state.
    #[schemars(schema_with = "job_state_schema")]
    state: Option<String>,
    /// The id of the last job of the previous page (its `next_before`): only older jobs come back.
    before: Option<i64>,
    /// How many jobs to return, newest first. 50 when left out.
    #[schemars(range(min = 1, max = 200))]
    limit: Option<i64>,
}

#[derive(Deserialize, JsonSchema)]
struct MoveTicket {
    /// The ticket's id.
    id: i64,
    /// The station to move the ticket to.
    #[schemars(schema_with = "station_schema")]
    station: String,
}

#[derive(Deserialize, JsonSchema)]
struct RouteTicket {
    /// The ticket's id.
    id: i64,
    /// The stations the ticket will pass through, starting at the station it is in now — the parts of the train the
    /// task needs; stations left out are bypassed. Empty clears the route: the full train applies.
    #[schemars(schema_with = "station_list_schema")]
    stations: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
struct TicketSpec {
    /// The ticket's id.
    id: i64,
    /// The spec of the ticket, at most 20000 characters. Left out to keep the current one.
    spec: Option<String>,
    /// The acceptance criteria of the ticket, at most 20000 characters. Left out to keep the current one.
    acceptance: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct TaskAnswer {
    /// The ticket the question was asked on.
    ticket: i64,
    /// The answer, at most 20000 characters.
    answer: String,
    /// The question being answered. Left out to answer the newest `ask` of the ticket's jobs.
    question: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PmMove {
    job: i64,
    #[schemars(schema_with = "station_schema")]
    station: String,
    note: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PmSpec {
    job: i64,
    spec: Option<String>,
    acceptance: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PmRoute {
    job: i64,
    #[schemars(schema_with = "station_list_schema")]
    route: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PmDispatch {
    job: i64,
    role: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PmAnswer {
    job: i64,
    answer: String,
    question: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PmNote {
    job: i64,
    note: String,
}

#[derive(Deserialize, JsonSchema)]
struct TaskRef {
    /// The job's id.
    job: i64,
}

#[derive(Deserialize, JsonSchema)]
struct TaskUpdate {
    /// The job's id.
    job: i64,
    /// The progress text, at most 20000 characters.
    text: String,
}

#[derive(Deserialize, JsonSchema)]
struct TaskAsk {
    /// The job's id.
    job: i64,
    /// The question, at most 20000 characters.
    question: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Verdict {
    Pass,
    Changes,
}

#[derive(Deserialize, JsonSchema)]
struct TaskDone {
    /// Whether the check passed or needs another round of development.
    verdict: Option<Verdict>,
    /// The job's id.
    job: i64,
    /// The closing summary, at most 20000 characters.
    summary: String,
    /// The commit the job's branch points at. Left out to read it from the project repository.
    head: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct TicketComment {
    /// The ticket's id.
    id: i64,
    /// The comment, Markdown, 1 to 20000 characters.
    body: String,
}

#[derive(Deserialize, JsonSchema)]
struct TaskComment {
    /// The job's id; the comment goes on its ticket.
    job: i64,
    /// The comment, Markdown, 1 to 20000 characters.
    body: String,
}

#[derive(Deserialize, JsonSchema)]
struct SecretRequest {
    /// The secret's reference, like `op://Dev/app-db/url`. A name only, never a value.
    name: String,
    /// The ticket the request is about, when there is one.
    ticket: Option<i64>,
}

#[derive(Deserialize, JsonSchema)]
struct TicketFilter {
    /// Only the tickets in this station. Every station when left out.
    #[schemars(schema_with = "station_schema")]
    station: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ActivityFilter {
    /// Only the activity of this ticket.
    ticket: Option<i64>,
    /// The id of the last activity row of the previous page (its `next_before`): only older rows come back.
    before: Option<i64>,
    /// How many rows to return, newest first. 50 when left out.
    #[schemars(range(min = 1, max = 200))]
    limit: Option<i64>,
}

/// True when `text` has the link `/api/attachments/<id>` (not a longer id that only starts with these digits).
fn links_attachment(text: &str, id: i64) -> bool {
    let link = crate::model::attachment_url(id);

    text.match_indices(&link)
        .any(|(at, _)| !text[at + link.len()..].starts_with(|next: char| next.is_ascii_digit()))
}

/// `data` as standard base64 with padding, the form MCP image content carries.
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut text = String::with_capacity(data.len().div_ceil(3) * 4);

    for chunk in data.chunks(3) {
        let group = chunk.iter().enumerate().fold(0u32, |group, (index, byte)| {
            group | (u32::from(*byte) << (16 - 8 * index))
        });

        for index in 0..4 {
            if index <= chunk.len() {
                text.push(char::from(ALPHABET[((group >> (18 - 6 * index)) & 0x3F) as usize]));
            } else {
                text.push('=');
            }
        }
    }

    text
}

/// True for a commit id a `task_done` accepts: 1 to 128 characters, no whitespace or control characters.
fn is_commit_id(head: &str) -> bool {
    let length = head.chars().count();

    (1..=128).contains(&length) && !head.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// True when a move from `from` to `to` stays on the PM's `route`: any later station on the route, back to dev with
/// findings, or cancelled. An empty route (or one the ticket left, after a rework) means the full train applies.
fn on_route(route: &[Station], from: Station, to: Station) -> bool {
    if route.is_empty() {
        return true;
    }

    let Some(from_at) = route.iter().position(|station| *station == from) else {
        return true;
    };

    route[from_at + 1..].contains(&to) || to == Station::Cancelled || to == Station::Dev
}

/// The ids a ticket can move to, as the schema of `station`.
fn station_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({
        "type": "string",
        "enum": Station::ALL.map(Station::as_str),
    })
}

/// The states a job can be in, as the schema of `state`.
fn job_state_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({
        "type": "string",
        "enum": JobState::ALL.map(JobState::as_str),
    })
}

/// A list of station ids, as the schema of `stations`.
fn station_list_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({
        "type": "array",
        "items": { "type": "string", "enum": Station::ALL.map(Station::as_str) },
    })
}

/// A station name from a tool argument, with every station listed when it is unknown.
fn parse_station(text: &str) -> Result<Station, Failure> {
    text.parse::<Station>().map_err(|error| {
        let known = Station::ALL.map(Station::as_str).join(", ");

        Failure::Rejected(format!("{error}; the stations are {known}"))
    })
}

/// Why a tool call did not produce a result.
enum Failure {
    /// The caller can fix it: shown to the agent as a tool result with `isError`.
    Rejected(String),
    /// The daemon failed: the cause was logged, and the caller gets a JSON-RPC internal error.
    Broken,
}

impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Conflict(message) => Self::Rejected(message),
            other => {
                tracing::error!("store failure: {other}");

                Self::Broken
            }
        }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::Rejected(message)
    }
}

/// A store failure for a call about ticket `id`: a missing ticket is the caller's to fix, anything else is not.
fn ticket_failure(error: StoreError, id: i64) -> Failure {
    match error {
        StoreError::NotFound => Failure::Rejected(format!("ticket {id} was not found")),
        other => Failure::from(other),
    }
}

/// As [`ticket_failure`] for a job.
fn job_failure(error: StoreError, id: i64) -> Failure {
    match error {
        StoreError::NotFound => Failure::Rejected(format!("job {id} was not found")),
        other => Failure::from(other),
    }
}

/// The reply to a tool call: `value` as one text block of JSON.
fn reply<T: Serialize>(result: Result<T, Failure>) -> Result<CallToolResult, ErrorData> {
    match result {
        Ok(value) => Ok(CallToolResult::success(vec![ContentBlock::json(value)?])),
        Err(Failure::Rejected(message)) => Ok(CallToolResult::error(vec![ContentBlock::text(message)])),
        Err(Failure::Broken) => Err(ErrorData::internal_error("something went wrong in the daemon", None)),
    }
}

#[tool_router]
impl Kanban {
    #[tool(
        description = "List the board: every station in flow order with its tickets (each with the badge of its newest job at that station in the current round, or null), and the id of the newest activity row.",
        annotations(read_only_hint = true)
    )]
    async fn board_list(&self) -> Result<CallToolResult, ErrorData> {
        reply(self.board().await)
    }

    #[tool(
        description = "Read one ticket: its title, description, station, round and `project` (the id of the project it belongs to, or null). Images in the text are Markdown links `![…](/api/attachments/<id>)`: read one with `ticket_attachment`.",
        annotations(read_only_hint = true)
    )]
    async fn ticket_get(&self, Parameters(args): Parameters<TicketRef>) -> Result<CallToolResult, ErrorData> {
        reply(self.ticket(args).await)
    }

    #[tool(
        description = "Read an image attached to a ticket, as an image. `attachment` is the id in a `![…](/api/attachments/<id>)` link of the ticket's description, spec or acceptance criteria; an image the ticket does not link is refused.",
        annotations(read_only_hint = true)
    )]
    async fn ticket_attachment(
        &self,
        Parameters(args): Parameters<TicketAttachment>,
    ) -> Result<CallToolResult, ErrorData> {
        match self.attachment(args).await {
            Ok(attachment) => Ok(CallToolResult::success(vec![
                ContentBlock::image(base64(&attachment.data), attachment.content_type.clone()),
                ContentBlock::text(format!(
                    "attachment {} ({}, {} bytes)",
                    attachment.id,
                    attachment.content_type,
                    attachment.data.len()
                )),
            ])),
            Err(failure) => reply::<Value>(Err(failure)),
        }
    }

    #[tool(
        description = "List tickets, oldest first, optionally only one station. Each item is the card: id, title, station, round, updated_at, `project` (the id of the project it belongs to, or null) and the badge of its newest job at that station in the current round (or null).",
        annotations(read_only_hint = true)
    )]
    async fn ticket_list(&self, Parameters(args): Parameters<TicketFilter>) -> Result<CallToolResult, ErrorData> {
        reply(self.list_tickets(args).await)
    }

    #[tool(
        description = "Create a ticket in the backlog, in the project `project` (an id from `project_list`; the default project when left out).",
        // Not destructive: it only adds a ticket, so clients need not ask for confirmation.
        annotations(destructive_hint = false)
    )]
    async fn ticket_create(&self, Parameters(args): Parameters<NewTicket>) -> Result<CallToolResult, ErrorData> {
        reply(self.create(args).await)
    }

    #[tool(
        description = "Move a ticket along the train: one step forward, or back to dev from test, review, security_review, awaiting_approval or merge — a move back to dev starts a new round and is logged with it; a ticket runs at most 3 rounds, and past the cap the move is refused so the PM re-plans or escalates. Moving it to the station it is in changes nothing.",
        annotations(idempotent_hint = true, destructive_hint = false)
    )]
    async fn ticket_move(&self, Parameters(args): Parameters<MoveTicket>) -> Result<CallToolResult, ErrorData> {
        reply(self.move_to(args).await)
    }

    #[tool(
        description = "Write the spec and/or the acceptance criteria of a ticket (the PM). Only the fields given change; the row lands in the ticket's activity as `ticket.spec`.",
        annotations(idempotent_hint = true)
    )]
    async fn ticket_spec(&self, Parameters(args): Parameters<TicketSpec>) -> Result<CallToolResult, ErrorData> {
        reply(self.spec(args).await)
    }

    #[tool(
        description = "Set the route of a ticket (the PM): the stations it will pass through, starting at the station it is in now. Stations left out are bypassed — e.g. a small fix skips scout, design or security_review. Empty clears the route: the full train applies. Logged as `ticket.routed`; later moves follow the route.",
        annotations(idempotent_hint = true)
    )]
    async fn ticket_route(&self, Parameters(args): Parameters<RouteTicket>) -> Result<CallToolResult, ErrorData> {
        reply(self.route(args).await)
    }

    #[tool(
        description = "Answer a question a worker asked on a ticket (the PM). The answer goes to the ticket's decisions log as `task.answered` and the ticket's parked job resumes (`job.resumed`) when it has one. Without `question`, the newest ask of the ticket's jobs is answered."
    )]
    async fn task_answer(&self, Parameters(args): Parameters<TaskAnswer>) -> Result<CallToolResult, ErrorData> {
        reply(self.answer(args).await)
    }

    #[tool(
        description = "Move along the route or back to Dev with a reason (1 to 2000 characters). Stop at awaiting_approval for human approval."
    )]
    async fn pm_move(&self, Parameters(args): Parameters<PmMove>) -> Result<CallToolResult, ErrorData> {
        reply(
            async {
                let (actor, id) = self.pm(args.job).await?;
                self.move_to_as(
                    actor,
                    MoveTicket {
                        id,
                        station: args.station,
                    },
                    Some(args.note),
                )
                .await
            }
            .await,
        )
    }

    #[tool(description = "Set the spec or acceptance criteria on this ticket.")]
    async fn pm_spec(&self, Parameters(args): Parameters<PmSpec>) -> Result<CallToolResult, ErrorData> {
        reply(
            async {
                let (actor, id) = self.pm(args.job).await?;
                self.spec_as(
                    actor,
                    TicketSpec {
                        id,
                        spec: args.spec,
                        acceptance: args.acceptance,
                    },
                )
                .await
            }
            .await,
        )
    }

    #[tool(description = "Set the route in train order starting at the current station. An empty route clears it.")]
    async fn pm_route(&self, Parameters(args): Parameters<PmRoute>) -> Result<CallToolResult, ErrorData> {
        reply(
            async {
                let (actor, id) = self.pm(args.job).await?;
                self.route_as(
                    actor,
                    RouteTicket {
                        id,
                        stations: args.route,
                    },
                )
                .await
            }
            .await,
        )
    }

    #[tool(description = "Dispatch a squad role at the current station. Omit role for the default.")]
    async fn pm_dispatch(&self, Parameters(args): Parameters<PmDispatch>) -> Result<CallToolResult, ErrorData> {
        reply(
            async {
                let (actor, id) = self.pm(args.job).await?;
                self.dispatch_as(
                    actor,
                    DispatchJob {
                        ticket: id,
                        role: args.role,
                    },
                )
                .await
            }
            .await,
        )
    }

    #[tool(description = "Answer and resume the parked squad job on this ticket.")]
    async fn pm_answer(&self, Parameters(args): Parameters<PmAnswer>) -> Result<CallToolResult, ErrorData> {
        reply(
            async {
                let (actor, id) = self.pm(args.job).await?;
                self.answer_as(
                    actor,
                    TaskAnswer {
                        ticket: id,
                        answer: args.answer,
                        question: args.question,
                    },
                )
                .await
            }
            .await,
        )
    }

    #[tool(
        description = "Record a PM decision, rationale, risks and next steps on this ticket in at most 4096 UTF-8 bytes."
    )]
    async fn pm_note(&self, Parameters(args): Parameters<PmNote>) -> Result<CallToolResult, ErrorData> {
        reply(
            async {
                let (actor, id) = self.pm(args.job).await?;
                let note = validate::comment_body(&args.note)?;
                if note.len() > 4096 {
                    return Err(Failure::Rejected("keep a PM note within 4096 UTF-8 bytes".into()));
                }
                self.store
                    .comment(actor, id, Some(args.job), note.to_owned(), "pm_note")
                    .await
                    .map_err(Failure::from)
            }
            .await,
        )
    }

    #[tool(
        description = "Read a job and its ticket — the handoff packet: title, description, spec, acceptance criteria, branch and head, round, state. A PM turn also receives the briefing with its trigger and ticket history.",
        annotations(read_only_hint = true)
    )]
    async fn task_get(&self, Parameters(args): Parameters<TaskRef>) -> Result<CallToolResult, ErrorData> {
        reply(self.task(args).await)
    }

    #[tool(
        description = "Report progress on a running job: a progress event in the job's log, which the board shows live."
    )]
    async fn task_update(&self, Parameters(args): Parameters<TaskUpdate>) -> Result<CallToolResult, ErrorData> {
        reply(self.update(args.job, JobEvent::Progress { text: args.text }).await)
    }

    #[tool(
        description = "Ask a question on a running job, then end the turn: the question lands in the job's log, the job is parked (its seat is freed, `job.parked`), and the PM or user can resume it by answering."
    )]
    async fn task_ask(&self, Parameters(args): Parameters<TaskAsk>) -> Result<CallToolResult, ErrorData> {
        reply(self.ask(args).await)
    }

    #[tool(
        description = "Finish a running job as done with a closing summary. `head` is the commit the job's branch points at; left out, it is read from the project repository (a cloned project has none here, so give `head`)."
    )]
    async fn task_done(&self, Parameters(args): Parameters<TaskDone>) -> Result<CallToolResult, ErrorData> {
        reply(self.done(args).await)
    }

    #[tool(
        description = "Comment on a ticket (any ticket; the board token only). The comment is Markdown, 1 to 20000 characters; it shows in the ticket's timeline on the board and lands in the activity log as `comment.created`."
    )]
    async fn ticket_comment(&self, Parameters(args): Parameters<TicketComment>) -> Result<CallToolResult, ErrorData> {
        reply(self.comment_on_ticket(args).await)
    }

    #[tool(
        description = "Comment on the ticket of a running job, as that job: a note for the people and agents following the ticket (a finding, a decision, a hand-off). The comment is Markdown, 1 to 20000 characters; it shows in the ticket's timeline and lands in the activity log as `comment.created`."
    )]
    async fn task_comment(&self, Parameters(args): Parameters<TaskComment>) -> Result<CallToolResult, ErrorData> {
        reply(self.comment_on_task(args).await)
    }

    #[tool(
        description = "List the board's projects, oldest first (the first is the default): id, name, forge (`plain`, `github`, `gitea` or `gitlab`), slug (an API forge's `owner/repo`), repo (the repository on the daemon's machine), base_branch, and `clone` — true when the project has no local repository and the runner clones it from the forge.",
        annotations(read_only_hint = true)
    )]
    async fn project_list(&self) -> Result<CallToolResult, ErrorData> {
        reply(self.projects().await)
    }

    #[tool(
        description = "List the secret references the projects declare and which role's jobs get which environment variable from which reference — names and references only, never values.",
        annotations(read_only_hint = true)
    )]
    async fn secret_list(&self) -> Result<CallToolResult, ErrorData> {
        reply(self.secrets().await)
    }

    #[tool(
        description = "Request a secret the job needs but does not have. Only the name travels (never a value); the request lands in the activity log as `secret.requested` for the user to provide out of band."
    )]
    async fn secret_request(&self, Parameters(args): Parameters<SecretRequest>) -> Result<CallToolResult, ErrorData> {
        reply(self.request_secret(args).await)
    }

    #[tool(
        description = "Queue a job for a ticket at its current station: the role that works the station runs it (spec, design, dev, test, review and security_review). `role` picks another role that serves the station (the frontend for dev, the scout for spec). A ticket can have one open job at a time. A job waits in the queue until a runner takes it."
    )]
    async fn job_dispatch(&self, Parameters(args): Parameters<DispatchJob>) -> Result<CallToolResult, ErrorData> {
        reply(self.dispatch(args).await)
    }

    #[tool(
        description = "List jobs, newest first, optionally only one ticket's or one state's — the same page the REST `GET /api/jobs` returns. A page that has more after it carries `next_before`; pass it as `before` for the next page.",
        annotations(read_only_hint = true)
    )]
    async fn job_list(&self, Parameters(args): Parameters<JobFilter>) -> Result<CallToolResult, ErrorData> {
        reply(self.list_jobs(args).await)
    }

    #[tool(
        description = "Cancel a queued, running or parked job, freeing its seat. A job cancelled already is returned as it is and logs nothing; one that is done or failed is refused."
    )]
    async fn job_cancel(&self, Parameters(args): Parameters<CancelJob>) -> Result<CallToolResult, ErrorData> {
        reply(self.cancel_job(args).await)
    }

    #[tool(
        description = "List the activity log, newest first, optionally for one ticket. A page that has more after it carries `next_before`; pass it as `before` for the next page.",
        annotations(read_only_hint = true)
    )]
    async fn activity_list(&self, Parameters(args): Parameters<ActivityFilter>) -> Result<CallToolResult, ErrorData> {
        reply(self.activity(args).await)
    }
}

impl Kanban {
    /// Refuses a job-scoped caller on a board-wide tool: only the board token may call `tool`.
    /// Derive the ticket from the authenticated running job. No PM tool accepts a ticket id.
    async fn pm(&self, id: i64) -> Result<(Actor, i64), Failure> {
        if !matches!(self.scope, Scope::Job(job) if job==id) {
            return Err(Failure::Rejected("use the PM job's own scoped token".into()));
        }
        let job = self.store.job(id).await?;
        if job.role != Role::Pm || job.state != JobState::Running {
            return Err(Failure::Rejected(
                "only a running PM job may orchestrate its ticket".into(),
            ));
        }
        Ok((Actor::Job(id), job.ticket_id))
    }

    fn require_master(&self, tool: &str) -> Result<(), Failure> {
        match self.scope {
            Scope::Master => Ok(()),
            Scope::Job(id) => Err(Failure::Rejected(format!(
                "this token is scoped to job #{id}: only its task_get, task_update, task_ask, task_comment and task_done (with job = {id}), and `ticket_attachment` on its own ticket, may be called, not `{tool}`"
            ))),
        }
    }

    /// Checks a `task_*` tool for job `requested` and says who to log the change as: a job-scoped caller may touch
    /// only its own job and is logged as `job#<id>`; the board token is logged as `mcp`.
    fn require_job(&self, tool: &str, requested: i64) -> Result<Actor, Failure> {
        match self.scope {
            Scope::Master => Ok(Actor::Mcp),
            Scope::Job(id) if id == requested => Ok(Actor::Job(id)),
            Scope::Job(id) => Err(Failure::Rejected(format!(
                "this token is scoped to job #{id} and cannot call `{tool}` on job #{requested}"
            ))),
        }
    }

    async fn board(&self) -> Result<crate::model::Board, Failure> {
        self.require_master("board_list")?;

        Ok(self.store.board().await?)
    }

    async fn ticket(&self, args: TicketRef) -> Result<crate::model::Ticket, Failure> {
        self.require_master("ticket_get")?;

        self.store
            .ticket(args.id)
            .await
            .map_err(|error| ticket_failure(error, args.id))
    }

    /// An image the ticket links, with its bytes. A job's token reads only its own ticket's images; the ticket's
    /// description, spec or acceptance criteria must contain the link `/api/attachments/<id>`, so an agent reads
    /// only images somebody put on the ticket.
    async fn attachment(&self, args: TicketAttachment) -> Result<Attachment, Failure> {
        if let Scope::Job(job_id) = self.scope {
            let job = self
                .store
                .job(job_id)
                .await
                .map_err(|error| job_failure(error, job_id))?;

            if job.ticket_id != args.ticket {
                return Err(Failure::Rejected(format!(
                    "this token is scoped to job #{job_id} and cannot call `ticket_attachment` on ticket {}",
                    args.ticket
                )));
            }
        }

        let ticket = self
            .store
            .ticket(args.ticket)
            .await
            .map_err(|error| ticket_failure(error, args.ticket))?;

        let linked = [&ticket.description, &ticket.spec, &ticket.acceptance]
            .into_iter()
            .any(|text| links_attachment(text, args.attachment));

        if !linked {
            return Err(Failure::Rejected(format!(
                "ticket {} does not link attachment {}",
                args.ticket, args.attachment
            )));
        }

        self.store
            .attachment(args.attachment)
            .await
            .map_err(|error| match error {
                StoreError::NotFound => Failure::Rejected(format!("attachment {} was not found", args.attachment)),
                other => Failure::from(other),
            })
    }

    /// The declared references, and which role's jobs get which environment variable from which reference
    /// (design 9): names and references only, never values.
    async fn secrets(&self) -> Result<Value, Failure> {
        self.require_master("secret_list")?;

        let mut names: Vec<String> = Vec::new();

        for project in self.state.projects() {
            for name in project.secrets {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }

        let squad = self.store.squad().await?;
        let roles: serde_json::Map<String, Value> = squad
            .roles
            .iter()
            .filter(|role| !role.env.is_empty())
            .map(|role| {
                (
                    role.role.as_str().to_owned(),
                    serde_json::to_value(&role.env).expect("an env map serializes"),
                )
            })
            .collect();

        Ok(json!({ "names": names, "roles": Value::Object(roles) }))
    }

    /// The board's projects: what `ticket_create`'s `project` takes.
    async fn projects(&self) -> Result<Vec<Value>, Failure> {
        self.require_master("project_list")?;

        Ok(self
            .state
            .projects()
            .iter()
            .map(|project| {
                let api = project.forge.api();
                let mut entry = json!({
                    "id": project.id,
                    "name": project.name,
                    "forge": project.forge.name(),
                    "base_branch": project.base_branch,
                    "clone": project.clone_spec().is_some(),
                });

                if let Some(api) = api {
                    entry["slug"] = json!(api.slug);
                }

                if let Some(repo) = &project.repo {
                    entry["repo"] = json!(repo.display().to_string());
                }

                entry
            })
            .collect())
    }

    async fn create(&self, args: NewTicket) -> Result<crate::model::Ticket, Failure> {
        self.require_master("ticket_create")?;

        let title = validate::ticket_title(&args.title)?;
        let description = args.description.unwrap_or_default();

        validate::ticket_description(&description)?;

        if let Some(id) = args.project {
            self.store.project_by_id(id).await.map_err(|error| match error {
                StoreError::NotFound => Failure::Rejected(format!("project {id} does not exist; see project_list")),
                other => Failure::from(other),
            })?;
        }

        Ok(self
            .store
            .create_ticket_in(Actor::Mcp, title.to_owned(), description, args.project)
            .await?)
    }

    async fn move_to(&self, args: MoveTicket) -> Result<crate::model::Ticket, Failure> {
        self.require_master("ticket_move")?;
        self.move_to_as(Actor::Mcp, args, None).await
    }

    async fn move_to_as(
        &self,
        actor: Actor,
        args: MoveTicket,
        note: Option<String>,
    ) -> Result<crate::model::Ticket, Failure> {
        let station = parse_station(&args.station)?;
        let ticket = self
            .store
            .ticket(args.id)
            .await
            .map_err(|error| ticket_failure(error, args.id))?;

        if let Some(reason) = &note {
            if reason.trim().is_empty() || reason.chars().count() > 2000 {
                return Err(Failure::Rejected("give a move note of 1 to 2000 characters".into()));
            }
            if matches!(station, Station::Merge | Station::Done) {
                return Err(Failure::Rejected("approval stays human".into()));
            }
        }

        // PM-driven moves follow the train (design 5): forward, or back to dev with findings. When the PM set a
        // route, forward moves must stay on it. Moving to the station the ticket is in stays a no-op; manual moves
        // on the board are not checked.
        if ticket.summary.station != station
            && (!ticket.summary.station.allows_flow_to(station)
                || !on_route(&ticket.route, ticket.summary.station, station))
        {
            return Err(Failure::Rejected(format!(
                "the flow does not allow #{} from {} to {}: forward along the train (on the route, when one is set), or back to dev from test, review, security_review, awaiting_approval or merge",
                args.id,
                ticket.summary.station.label(),
                station.label()
            )));
        }

        // The forge runs on `awaiting_approval` and `merge` too (design 10): an API forge opens the PR, the plain
        // forge merges and pushes — the same as a move by hand on the board.
        crate::forge::flow::move_with_expected(&self.state, actor, args.id, station, note.map(|note| (ticket, note)))
            .await
            .map_err(|error| match error {
                crate::forge::flow::FlowError::Conflict(message) => Failure::Rejected(message),
                crate::forge::flow::FlowError::Store(store) => ticket_failure(store, args.id),
            })
    }

    /// Sets the ticket's route after validating it: the stations must be in train order, starting at the station
    /// the ticket is in.
    async fn route(&self, args: RouteTicket) -> Result<crate::model::Ticket, Failure> {
        self.require_master("ticket_route")?;
        self.route_as(Actor::Mcp, args).await
    }

    async fn route_as(&self, actor: Actor, args: RouteTicket) -> Result<crate::model::Ticket, Failure> {
        let ticket = self
            .store
            .ticket(args.id)
            .await
            .map_err(|error| ticket_failure(error, args.id))?;

        let stations = args
            .stations
            .iter()
            .map(|name| parse_station(name))
            .collect::<Result<Vec<_>, _>>()?;

        if !stations.is_empty() {
            let position = |station: Station| Station::ALL.iter().position(|known| *known == station).unwrap();

            if stations[0] != ticket.summary.station
                || stations.windows(2).any(|pair| position(pair[0]) >= position(pair[1]))
            {
                return Err(Failure::Rejected(format!(
                    "the route of #{} must start at {} and follow the train order",
                    args.id,
                    ticket.summary.station.label()
                )));
            }
        }

        self.store
            .set_route(actor, args.id, stations)
            .await
            .map_err(|error| ticket_failure(error, args.id))
    }

    /// The tickets, oldest first, of one station or of all — the same list the REST `GET /api/tickets` returns.
    async fn list_tickets(&self, args: TicketFilter) -> Result<Value, Failure> {
        self.require_master("ticket_list")?;

        let station = args.station.as_deref().map(parse_station).transpose()?;
        let items = self.store.tickets(station).await.map_err(Failure::from)?;

        Ok(json!({ "items": items }))
    }

    async fn spec(&self, args: TicketSpec) -> Result<crate::model::Ticket, Failure> {
        self.require_master("ticket_spec")?;
        self.spec_as(Actor::Mcp, args).await
    }

    async fn spec_as(&self, actor: Actor, args: TicketSpec) -> Result<crate::model::Ticket, Failure> {
        if args.spec.is_none() && args.acceptance.is_none() {
            return Err(Failure::Rejected(
                "nothing to write: give `spec` and/or `acceptance`".to_owned(),
            ));
        }

        if let Some(spec) = &args.spec {
            validate::ticket_text("spec", spec)?;
        }

        if let Some(acceptance) = &args.acceptance {
            validate::ticket_text("acceptance", acceptance)?;
        }

        self.store
            .set_spec(actor, args.id, args.spec, args.acceptance)
            .await
            .map_err(|error| ticket_failure(error, args.id))
    }

    async fn answer(&self, args: TaskAnswer) -> Result<crate::model::Ticket, Failure> {
        self.require_master("task_answer")?;
        self.answer_as(Actor::Mcp, args).await
    }

    async fn answer_as(&self, actor: Actor, args: TaskAnswer) -> Result<crate::model::Ticket, Failure> {
        validate::ticket_text("answer", &args.answer)?;

        self.store
            .answer_question(actor, args.ticket, args.answer, args.question)
            .await
            .map_err(|error| ticket_failure(error, args.ticket))
    }

    /// A job and its ticket: the handoff packet.
    async fn task(&self, args: TaskRef) -> Result<Value, Failure> {
        self.require_job("task_get", args.job)?;

        let job = self
            .store
            .job(args.job)
            .await
            .map_err(|error| job_failure(error, args.job))?;
        let ticket = self
            .store
            .ticket(job.ticket_id)
            .await
            .map_err(|error| ticket_failure(error, job.ticket_id))?;

        if job.role == Role::Pm {
            let briefing = self.store.briefing(&job).await?;
            return Ok(json!({"job":job,"ticket":ticket,"briefing":briefing}));
        }

        Ok(json!({ "job": job, "ticket": ticket }))
    }

    /// Appends the `ask` event to a running job's log and parks the job. The worker gets "asked, end your turn"
    /// back (design 5) with the event row and the parked job.
    async fn ask(&self, args: TaskAsk) -> Result<Value, Failure> {
        let actor = self.require_job("task_ask", args.job)?;

        validate::ticket_text("question", &args.question)?;

        let (event, job) = self
            .store
            .ask_job(actor, args.job, args.question)
            .await
            .map_err(|error| job_failure(error, args.job))?;

        Ok(json!({
            "event": event,
            "job": job,
            "note": "asked, end your turn — the job is parked until its question is answered",
        }))
    }

    /// Appends `event` to a running job's log; the job must exist and be running.
    async fn update(&self, job_id: i64, event: JobEvent) -> Result<JobEventRow, Failure> {
        self.require_job("task_update", job_id)?;

        let text = match &event {
            JobEvent::Progress { text } | JobEvent::Ask { question: text } => text,
            _ => unreachable!("task_update and task_ask only send progress or ask"),
        };

        validate::ticket_text("text", text)?;

        let job = self
            .store
            .job(job_id)
            .await
            .map_err(|error| job_failure(error, job_id))?;

        if job.state != JobState::Running {
            return Err(Failure::Rejected(format!(
                "{} is {}, not running",
                job.key,
                job.state.as_str()
            )));
        }

        self.store
            .append_job_event(job_id, event)
            .await
            .map_err(Failure::from)?
            .ok_or_else(|| Failure::Rejected(format!("{}'s log is full", job.key)))
    }

    /// Comments on any ticket as `mcp`; a missing ticket is the caller's to fix.
    async fn comment_on_ticket(&self, args: TicketComment) -> Result<Comment, Failure> {
        self.require_master("ticket_comment")?;

        let body = validate::comment_body(&args.body)?;

        self.store
            .add_comment(Actor::Mcp, args.id, None, body.to_owned())
            .await
            .map_err(|error| ticket_failure(error, args.id))
    }

    /// Comments on the ticket of a running job, as that job. The store checks again, inside its transaction, that the
    /// job still runs and may comment, so a job that finishes after the read here cannot post.
    async fn comment_on_task(&self, args: TaskComment) -> Result<Comment, Failure> {
        let actor = self.require_job("task_comment", args.job)?;

        let body = validate::comment_body(&args.body)?;

        let job = self
            .store
            .job(args.job)
            .await
            .map_err(|error| job_failure(error, args.job))?;

        self.store
            .add_comment(actor, job.ticket_id, Some(job.id), body.to_owned())
            .await
            .map_err(|error| ticket_failure(error, job.ticket_id))
    }

    /// Finishes a running job as done, with the head given or read from the branch of its ticket's project
    /// repository. A clone project has no repository here: the head the job reported, else the caller must give it.
    async fn done(&self, args: TaskDone) -> Result<Job, Failure> {
        let actor = self.require_job("task_done", args.job)?;

        validate::ticket_text("summary", &args.summary)?;

        let job = self
            .store
            .job(args.job)
            .await
            .map_err(|error| job_failure(error, args.job))?;

        if job.state != JobState::Running {
            return Err(Failure::Rejected(format!(
                "{} is {}, not running",
                job.key,
                job.state.as_str()
            )));
        }

        let head = match args.head {
            Some(head) if is_commit_id(&head) => head,
            Some(_) => {
                return Err(Failure::Rejected(
                    "the head must be a commit id, 1 to 128 characters".to_owned(),
                ));
            }
            None => {
                let branch = job
                    .branch
                    .clone()
                    .ok_or_else(|| Failure::Rejected(format!("{} has no branch to read the head from", job.key)))?;

                let (project, _) = self
                    .state
                    .project_of_ticket(job.ticket_id)
                    .await
                    .map_err(|error| ticket_failure(error, job.ticket_id))?;

                if project.clone_spec().is_some() {
                    job.head.clone().ok_or_else(|| {
                        Failure::Rejected(format!(
                            "{} works in a cloned project with no repository on the daemon's machine: give `head`, the commit its branch points at",
                            job.key
                        ))
                    })?
                } else {
                    crate::forge::branch_head(&project, &branch)
                        .await
                        .map_err(Failure::Rejected)?
                }
            }
        };

        self.store
            .finish_with_verdict(
                actor,
                args.job,
                args.verdict.map(|verdict| match verdict {
                    Verdict::Pass => "pass",
                    Verdict::Changes => "changes",
                }),
                JobOutcome::Done {
                    summary: args.summary,
                    head,
                    usage: None,
                },
            )
            .await
            .map_err(|error| job_failure(error, args.job))
    }

    /// The jobs, newest first, of one ticket or one state or all — the same page the REST `GET /api/jobs` returns.
    async fn list_jobs(&self, args: JobFilter) -> Result<JobPage, Failure> {
        self.require_master("job_list")?;

        let state = args
            .state
            .as_deref()
            .map(|name| {
                name.parse::<JobState>()
                    .map_err(|error| Failure::Rejected(error.to_string()))
            })
            .transpose()?;

        let query = JobQuery {
            before: args.before,
            limit: validate::page_size(args.limit)?,
            ticket: args.ticket,
            state,
        };

        Ok(self.store.jobs(query).await?)
    }

    /// Cancels a queued, running or parked job as `mcp`; a missing job is the caller's to fix.
    async fn cancel_job(&self, args: CancelJob) -> Result<Job, Failure> {
        self.require_master("job_cancel")?;

        self.store
            .cancel_job(Actor::Mcp, args.job)
            .await
            .map_err(|error| job_failure(error, args.job))
    }

    /// Queues a job, with the role picked when the station has more than one.
    async fn dispatch(&self, args: DispatchJob) -> Result<Job, Failure> {
        self.require_master("job_dispatch")?;
        self.dispatch_as(Actor::Mcp, args).await
    }

    async fn dispatch_as(&self, actor: Actor, args: DispatchJob) -> Result<Job, Failure> {
        let role = args
            .role
            .map(|name| {
                name.parse::<Role>().map_err(|error| {
                    let known = Role::ALL.map(Role::as_str).join(", ");

                    Failure::Rejected(format!("{error}; the roles are {known}"))
                })
            })
            .transpose()?;

        if matches!(actor, Actor::Job(_)) && role == Some(Role::Pm) {
            return Err(Failure::Rejected("choose a squad role".into()));
        }

        self.store
            .dispatch_job(actor, args.ticket, role)
            .await
            .map_err(|error| ticket_failure(error, args.ticket))
    }

    /// Logs the secret request; a missing ticket is the caller's to fix.
    async fn request_secret(&self, args: SecretRequest) -> Result<crate::model::Activity, Failure> {
        self.require_master("secret_request")?;

        validate::secret_name(&args.name)?;

        self.store
            .request_secret(Actor::Mcp, args.ticket, args.name)
            .await
            .map_err(|error| match (error, args.ticket) {
                (StoreError::NotFound, Some(id)) => Failure::Rejected(format!("ticket {id} was not found")),
                (other, _) => Failure::from(other),
            })
    }

    async fn activity(&self, args: ActivityFilter) -> Result<ActivityPage, Failure> {
        self.require_master("activity_list")?;

        let limit = validate::page_size(args.limit)?;

        match args.ticket {
            Some(id) => self
                .store
                .ticket_activity(id, args.before, limit)
                .await
                .map_err(|error| ticket_failure(error, id)),
            None => Ok(self
                .store
                .activity(ActivityQuery {
                    before: args.before,
                    limit,
                    ticket: None,
                })
                .await?),
        }
    }
}

#[tool_handler]
impl ServerHandler for Kanban {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, VERSION))
    }
}

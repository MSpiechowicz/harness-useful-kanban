//! The MCP server at `/mcp`: the board's tools for an agent, over Streamable HTTP.
//!
//! The server is stateless (no `Mcp-Session-Id`) and answers every `POST` with one JSON body, so `GET` and `DELETE`
//! are 405. The auth, `Host` and `Origin` checks run before it, in [`crate::auth::guard`]. Each tool returns the JSON
//! the REST route returns as one text block. Bad input and a missing ticket come back as a tool result with
//! `isError`; a store failure is a JSON-RPC internal error whose cause is only logged.

use harness_useful_kanban_protocol::Station;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, ErrorData, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Serialize};

use crate::VERSION;
use crate::model::ActivityPage;
use crate::store::{ActivityQuery, Actor, Store, StoreError};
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
pub fn service(store: Store, max_body: usize) -> StreamableHttpService<Kanban, NeverSessionManager> {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_max_request_body_bytes(max_body)
        .disable_allowed_hosts()
        .disable_allowed_origins();

    StreamableHttpService::new(
        move || Ok(Kanban { store: store.clone() }),
        NeverSessionManager::default().into(),
        config,
    )
}

/// The tools, over the same store the REST API uses.
#[derive(Debug, Clone)]
pub struct Kanban {
    store: Store,
}

#[derive(Deserialize, JsonSchema)]
struct TicketRef {
    /// The ticket's id.
    id: i64,
}

#[derive(Deserialize, JsonSchema)]
struct NewTicket {
    /// A short title, 1 to 200 characters.
    title: String,
    /// The ticket's text, at most 20000 characters. Empty when left out.
    description: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct DispatchJob {
    /// The id of the ticket to run a job for.
    ticket: i64,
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
struct ActivityFilter {
    /// Only the activity of this ticket.
    ticket: Option<i64>,
    /// The id of the last activity row of the previous page (its `next_before`): only older rows come back.
    before: Option<i64>,
    /// How many rows to return, newest first. 50 when left out.
    #[schemars(range(min = 1, max = 200))]
    limit: Option<i64>,
}

/// The ids a ticket can move to, as the schema of `station`.
fn station_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({
        "type": "string",
        "enum": Station::ALL.map(Station::as_str),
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
        description = "List the board: every station in flow order with its tickets (each with the badge of its newest job at that station, or null), and the id of the newest activity row.",
        annotations(read_only_hint = true)
    )]
    async fn board_list(&self) -> Result<CallToolResult, ErrorData> {
        reply(self.store.board().await.map_err(Failure::from))
    }

    #[tool(
        description = "Read one ticket: its title, description, station and round.",
        annotations(read_only_hint = true)
    )]
    async fn ticket_get(&self, Parameters(args): Parameters<TicketRef>) -> Result<CallToolResult, ErrorData> {
        reply(
            self.store
                .ticket(args.id)
                .await
                .map_err(|error| ticket_failure(error, args.id)),
        )
    }

    #[tool(description = "Create a ticket in the backlog.")]
    async fn ticket_create(&self, Parameters(args): Parameters<NewTicket>) -> Result<CallToolResult, ErrorData> {
        reply(self.create(args).await)
    }

    #[tool(
        description = "Move a ticket to any station. Moving it to the station it is in changes nothing.",
        annotations(idempotent_hint = true)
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
        description = "Route a ticket to its next station (the PM): spec, design, dev, test, review, awaiting_approval, merge or done.",
        annotations(idempotent_hint = true)
    )]
    async fn ticket_route(&self, Parameters(args): Parameters<MoveTicket>) -> Result<CallToolResult, ErrorData> {
        reply(self.move_to(args).await)
    }

    #[tool(
        description = "Answer a question a worker asked on a ticket (the PM). The answer goes to the ticket's decisions log as `task.answered`. Without `question`, the newest ask of the ticket's jobs is answered."
    )]
    async fn task_answer(&self, Parameters(args): Parameters<TaskAnswer>) -> Result<CallToolResult, ErrorData> {
        reply(self.answer(args).await)
    }

    #[tool(
        description = "Queue a job for a ticket at its current station: the role that works the station runs it. Only the spec, design, dev, test and review stations have a role, and a ticket can have one open job at a time. A job waits in the queue until a runner takes it."
    )]
    async fn job_dispatch(&self, Parameters(args): Parameters<DispatchJob>) -> Result<CallToolResult, ErrorData> {
        reply(
            self.store
                .dispatch_job(Actor::Mcp, args.ticket)
                .await
                .map_err(|error| ticket_failure(error, args.ticket)),
        )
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
    async fn create(&self, args: NewTicket) -> Result<crate::model::Ticket, Failure> {
        let title = validate::ticket_title(&args.title)?;
        let description = args.description.unwrap_or_default();

        validate::ticket_description(&description)?;

        Ok(self
            .store
            .create_ticket(Actor::Mcp, title.to_owned(), description)
            .await?)
    }

    async fn move_to(&self, args: MoveTicket) -> Result<crate::model::Ticket, Failure> {
        let station = args.station.parse::<Station>().map_err(|error| {
            let known = Station::ALL.map(Station::as_str).join(", ");

            Failure::Rejected(format!("{error}; the stations are {known}"))
        })?;

        self.store
            .move_ticket(Actor::Mcp, args.id, station)
            .await
            .map_err(|error| ticket_failure(error, args.id))
    }

    async fn spec(&self, args: TicketSpec) -> Result<crate::model::Ticket, Failure> {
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
            .set_spec(Actor::Mcp, args.id, args.spec, args.acceptance)
            .await
            .map_err(|error| ticket_failure(error, args.id))
    }

    async fn answer(&self, args: TaskAnswer) -> Result<crate::model::Ticket, Failure> {
        validate::ticket_text("answer", &args.answer)?;

        self.store
            .answer_question(Actor::Mcp, args.ticket, args.answer, args.question)
            .await
            .map_err(|error| ticket_failure(error, args.ticket))
    }

    async fn activity(&self, args: ActivityFilter) -> Result<ActivityPage, Failure> {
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

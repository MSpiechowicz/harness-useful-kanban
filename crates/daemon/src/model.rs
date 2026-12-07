//! The shapes the API sends and receives: tickets, activity rows, the board and the preferences.
//!
//! Times are stored as unix milliseconds and sent as RFC 3339 UTC strings.

use harness_useful_kanban_protocol::Station;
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
}

/// A ticket with everything the detail view shows.
#[derive(Debug, Clone, Serialize)]
pub struct Ticket {
    #[serde(flatten)]
    pub summary: TicketSummary,
    pub description: String,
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

/// The settings the server keeps for the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preferences {
    pub theme: Theme,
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

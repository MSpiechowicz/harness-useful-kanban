//! The append-only activity log: writing a row, paging it, and replaying what a stream missed.

use crate::db::{Connection, Row};
use crate::params;
use harness_useful_kanban_protocol::Station;
use rusqlite::types::Type;
use serde_json::{Value, json};

use super::tickets::{SUMMARY_COLUMNS, SUMMARY_JOIN, summary_from_row};
use super::{ActivityQuery, REPLAY_CAP, Replay, StoreError};
use crate::model::{Activity, ActivityEvent, ActivityPage, TicketSummary, now_millis, rfc3339};

/// Milliseconds in a day, for the retention cutoff.
const MILLIS_PER_DAY: i64 = 86_400_000;

/// Who made a change; the activity log stores it as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    /// The person at the board, through the REST API.
    User,
    /// The watcher queuing a PM turn or reporting a stop.
    Autopilot,
    /// An agent, through the MCP server.
    Mcp,
    /// A runner, as it takes a job and reports it finished.
    Runner,
    /// The daemon itself, when it fails a job its runner can no longer run.
    Daemon,
    /// The agent of one job, through the MCP server with that job's scoped token.
    Job(i64),
}

impl Actor {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Autopilot => "autopilot",
            Self::Mcp => "mcp",
            Self::Runner => "runner",
            Self::Daemon => "daemon",
            Self::Job(_) => "job",
        }
    }

    /// The text stored in the activity row: `job#<id>` for a job's agent, so callers can be told apart (design 6).
    pub fn label(self) -> String {
        match self {
            Self::Job(id) => format!("job#{id}"),
            other => other.as_str().to_owned(),
        }
    }
}

const ACTIVITY_COLUMNS: &str = "id, at, ticket_id, kind, actor, station, round, summary, data";

/// A row to append. `ticket_id`, `station` and `round` are none for rows about no ticket (a secret request, say).
pub(super) struct NewActivity {
    pub actor: Actor,
    pub ticket_id: Option<i64>,
    pub kind: &'static str,
    pub station: Option<Station>,
    pub round: Option<i64>,
    pub summary: String,
    pub data: Value,
}

/// Appends a row and returns it as it was stored.
pub(super) fn insert(conn: &Connection, at: i64, row: &NewActivity) -> Result<Activity, StoreError> {
    // Keep the human intervention boundary even after activity retention removes this row.
    if matches!(row.actor, Actor::User | Actor::Mcp)
        && matches!(
            row.kind,
            "ticket.moved" | "task.answered" | "comment.created" | "job.queued"
        )
        && let Some(id) = row.ticket_id
    {
        conn.execute(
            "UPDATE tickets SET pm_stopped=NULL, pm_reset=COALESCE(
                (SELECT MAX(id) FROM jobs WHERE ticket_id=?1 AND role='pm' AND state='failed'),0)
             WHERE id=?1",
            [id],
        )?;
    }

    conn.execute(
        "INSERT INTO activity (at, ticket_id, kind, actor, station, round, summary, data)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            at,
            row.ticket_id,
            row.kind,
            row.actor.label(),
            row.station.map(|station| station.as_str()),
            row.round,
            row.summary,
            row.data.to_string()
        ],
    )?;

    Ok(Activity {
        id: conn.last_insert_rowid(),
        at: rfc3339(at),
        ticket_id: row.ticket_id,
        kind: row.kind.to_owned(),
        actor: row.actor.label(),
        station: row.station.map(|station| station.as_str().to_owned()),
        round: row.round,
        summary: row.summary.clone(),
        data: row.data.clone(),
    })
}

/// Deletes the rows older than `cutoff` (unix millis) and returns how many went. The only delete on the log:
/// migration 020 dropped the append-only delete trigger for this prune (Settings → Data retention).
pub(super) fn prune(conn: &Connection, cutoff: i64) -> Result<u64, StoreError> {
    Ok(conn.execute("DELETE FROM activity WHERE at < ?1", params![cutoff])?)
}

/// What a retention prune did: how many rows went, and the `retention.pruned` row when any did.
pub(super) struct Pruned {
    pub deleted: u64,
    pub event: Option<ActivityEvent>,
}

/// Prunes the rows older than `days` days; none prunes nothing (the log is kept forever). When rows went, the
/// `retention.pruned` row is appended in the same transaction, as the daemon.
pub(super) fn prune_retention(conn: &Connection, days: Option<u32>) -> Result<Pruned, StoreError> {
    let Some(days) = days else {
        return Ok(Pruned {
            deleted: 0,
            event: None,
        });
    };

    let cutoff = now_millis() - i64::from(days) * MILLIS_PER_DAY;
    let deleted = prune(conn, cutoff)?;

    if deleted == 0 {
        return Ok(Pruned { deleted, event: None });
    }

    let row = insert(
        conn,
        now_millis(),
        &NewActivity {
            actor: Actor::Daemon,
            ticket_id: None,
            kind: "retention.pruned",
            station: None,
            round: None,
            summary: format!("Pruned {deleted} activity rows older than {days} days"),
            data: json!({ "deleted": deleted, "retention_days": days, "cutoff": rfc3339(cutoff) }),
        },
    )?;

    Ok(Pruned {
        deleted,
        event: Some(ActivityEvent {
            activity: row,
            ticket: None,
        }),
    })
}

/// Every row, oldest first — the export behind Settings → Data.
pub(super) fn all(conn: &Connection) -> Result<Vec<Activity>, StoreError> {
    let mut statement = conn.prepare(&format!("SELECT {ACTIVITY_COLUMNS} FROM activity ORDER BY id ASC"))?;

    Ok(statement
        .query_map((), |row| activity_from_row(row, 0))?
        .collect::<Result<_, _>>()?)
}

/// A page of rows newest first, from below `before`, for one ticket or all.
pub(super) fn page(conn: &Connection, query: ActivityQuery) -> Result<ActivityPage, StoreError> {
    let mut statement = conn.prepare(&format!(
        "SELECT {ACTIVITY_COLUMNS} FROM activity
         WHERE (id < ?1 OR ?1 IS NULL) AND (ticket_id = ?2 OR ?2 IS NULL)
         ORDER BY id DESC LIMIT ?3"
    ))?;

    // One row more than the page tells whether there is a next page.
    let mut items: Vec<Activity> = statement
        .query_map(params![query.before, query.ticket, (query.limit + 1) as i64], |row| {
            activity_from_row(row, 0)
        })?
        .collect::<Result<_, _>>()?;

    let next_before = if items.len() > query.limit {
        items.truncate(query.limit);
        items.last().map(|last| last.id)
    } else {
        None
    };

    Ok(ActivityPage { items, next_before })
}

/// The rows after `after`, oldest first, each with its ticket as it is now.
pub(super) fn replay(conn: &Connection, after: i64) -> Result<Replay, StoreError> {
    // The ticket columns start at 9, after the nine of the activity row.
    let mut statement = conn.prepare(&format!(
        "SELECT a.id, a.at, a.ticket_id, a.kind, a.actor, a.station, a.round, a.summary, a.data, {SUMMARY_COLUMNS}
         FROM activity a LEFT JOIN tickets t ON t.id = a.ticket_id {SUMMARY_JOIN}
         WHERE a.id > ?1 ORDER BY a.id LIMIT ?2"
    ))?;

    let events: Vec<ActivityEvent> = statement
        .query_map(params![after, (REPLAY_CAP + 1) as i64], |row| {
            Ok(ActivityEvent {
                activity: activity_from_row(row, 0)?,
                ticket: optional_summary(row, 9)?,
            })
        })?
        .collect::<Result<_, _>>()?;

    if events.len() > REPLAY_CAP {
        return Ok(Replay::TooMany);
    }

    Ok(Replay::Events(events))
}

/// Reads the [`ACTIVITY_COLUMNS`] that start at column `offset`.
fn activity_from_row(row: &Row<'_>, offset: usize) -> crate::db::Result<Activity> {
    let data: String = row.get(offset + 8)?;

    Ok(Activity {
        id: row.get(offset)?,
        at: rfc3339(row.get(offset + 1)?),
        ticket_id: row.get(offset + 2)?,
        kind: row.get(offset + 3)?,
        actor: row.get(offset + 4)?,
        station: row.get(offset + 5)?,
        round: row.get(offset + 6)?,
        summary: row.get(offset + 7)?,
        data: serde_json::from_str(&data).map_err(|error| {
            crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                offset + 8,
                Type::Text,
                Box::new(error),
            ))
        })?,
    })
}

/// A ticket summary from a left join: none when the row has no ticket.
fn optional_summary(row: &Row<'_>, offset: usize) -> crate::db::Result<Option<TicketSummary>> {
    let id: Option<i64> = row.get(offset)?;

    match id {
        Some(_) => summary_from_row(row, offset).map(Some),
        None => Ok(None),
    }
}

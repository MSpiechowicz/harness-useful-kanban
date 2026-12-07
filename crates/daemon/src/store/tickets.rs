//! Ticket queries and the two mutations, each of which writes its activity row in the same transaction.

use harness_useful_kanban_protocol::Station;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde_json::json;

use super::StoreError;
use super::activity::{self, Actor, NewActivity};
use crate::model::{ActivityEvent, Board, BoardStation, Ticket, TicketSummary, rfc3339};

/// The columns [`summary_from_row`] reads.
pub(super) const SUMMARY_COLUMNS: &str = "id, title, station, round, updated_at";

/// What a mutation changed: the ticket afterwards, and the row it logged (none when nothing changed).
pub(super) struct Created {
    pub ticket: Ticket,
    pub event: ActivityEvent,
}

pub(super) struct Moved {
    pub ticket: Ticket,
    pub event: Option<ActivityEvent>,
}

/// Inserts a ticket in the backlog and logs `ticket.created`.
pub(super) fn create(
    conn: &mut Connection,
    actor: Actor,
    title: &str,
    description: &str,
    now: i64,
) -> Result<Created, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    tx.execute(
        "INSERT INTO tickets (title, description, station, round, created_at, updated_at)
         VALUES (?1, ?2, 'backlog', 0, ?3, ?3)",
        params![title, description, now],
    )?;
    let id = tx.last_insert_rowid();

    let activity = activity::insert(
        &tx,
        now,
        &NewActivity {
            actor,
            ticket_id: id,
            kind: "ticket.created",
            station: Station::Backlog,
            round: 0,
            summary: format!("Created #{id} \"{title}\""),
            data: json!({}),
        },
    )?;
    let ticket = get(&tx, id)?;

    tx.commit()?;

    Ok(Created {
        event: ActivityEvent {
            activity,
            ticket: Some(ticket.summary.clone()),
        },
        ticket,
    })
}

/// Moves a ticket and logs `ticket.moved`; to the station it is in already, it does neither.
pub(super) fn move_to(
    conn: &mut Connection,
    actor: Actor,
    id: i64,
    to: Station,
    now: i64,
) -> Result<Moved, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let before = get(&tx, id)?;
    let from = before.summary.station;

    if from == to {
        return Ok(Moved {
            ticket: before,
            event: None,
        });
    }

    tx.execute(
        "UPDATE tickets SET station = ?1, updated_at = ?2 WHERE id = ?3",
        params![to.as_str(), now, id],
    )?;

    let activity = activity::insert(
        &tx,
        now,
        &NewActivity {
            actor,
            ticket_id: id,
            kind: "ticket.moved",
            station: to,
            round: before.summary.round,
            summary: format!("Moved #{id} from {} to {}", from.label(), to.label()),
            data: json!({ "from": from.as_str(), "to": to.as_str() }),
        },
    )?;
    let ticket = get(&tx, id)?;

    tx.commit()?;

    Ok(Moved {
        event: Some(ActivityEvent {
            activity,
            ticket: Some(ticket.summary.clone()),
        }),
        ticket,
    })
}

pub(super) fn get(conn: &Connection, id: i64) -> Result<Ticket, StoreError> {
    conn.query_row(
        "SELECT id, title, station, round, updated_at, description, created_at FROM tickets WHERE id = ?1",
        [id],
        |row| {
            Ok(Ticket {
                summary: summary_from_row(row, 0)?,
                description: row.get(5)?,
                created_at: rfc3339(row.get(6)?),
            })
        },
    )
    .optional()?
    .ok_or(StoreError::NotFound)
}

/// The tickets of `station`, or of every station, oldest first.
pub(super) fn list(conn: &Connection, station: Option<Station>) -> Result<Vec<TicketSummary>, StoreError> {
    let mut statement = conn.prepare(&format!(
        "SELECT {SUMMARY_COLUMNS} FROM tickets WHERE (?1 IS NULL OR station = ?1) ORDER BY id"
    ))?;

    let tickets = statement
        .query_map([station.map(Station::as_str)], |row| summary_from_row(row, 0))?
        .collect::<Result<_, _>>()?;

    Ok(tickets)
}

/// Every station in flow order with its tickets, and the newest activity id.
pub(super) fn board(conn: &Connection) -> Result<Board, StoreError> {
    let mut stations: Vec<BoardStation> = Station::ALL
        .into_iter()
        .map(|station| BoardStation {
            id: station,
            label: station.label(),
            tickets: Vec::new(),
        })
        .collect();

    for ticket in list(conn, None)? {
        // The columns were built from `Station::ALL`, so every station has one.
        if let Some(column) = stations.iter_mut().find(|column| column.id == ticket.station) {
            column.tickets.push(ticket);
        }
    }

    let cursor = conn.query_row("SELECT COALESCE(MAX(id), 0) FROM activity", [], |row| row.get(0))?;

    Ok(Board { stations, cursor })
}

/// Reads the [`SUMMARY_COLUMNS`] that start at column `offset`.
pub(super) fn summary_from_row(row: &Row<'_>, offset: usize) -> rusqlite::Result<TicketSummary> {
    let station: String = row.get(offset + 2)?;

    Ok(TicketSummary {
        id: row.get(offset)?,
        title: row.get(offset + 1)?,
        station: station
            .parse()
            .map_err(|error| rusqlite::Error::FromSqlConversionFailure(offset + 2, Type::Text, Box::new(error)))?,
        round: row.get(offset + 3)?,
        updated_at: rfc3339(row.get(offset + 4)?),
    })
}

//! The `prs` table: one pull request per ticket on a forge adapter (design 10), opened at `awaiting_approval` and
//! watched by the poller until the forge merges or closes it.

use crate::db::{Connection, OptionalExtension};
use crate::params;

use super::StoreError;

/// A PR row as the flow needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrRow {
    pub ticket_id: i64,
    pub number: i64,
    pub url: String,
    pub head: String,
    pub state: String,
}

/// Opens (or replaces) the ticket's PR row. Inside the caller's transaction.
pub(super) fn open(
    conn: &Connection,
    ticket_id: i64,
    number: i64,
    url: &str,
    head: &str,
    now: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO prs (ticket_id, number, url, head, state, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'open', ?5, ?5)
         ON CONFLICT(ticket_id) DO UPDATE SET number = ?2, url = ?3, head = ?4, state = 'open', updated_at = ?5",
        params![ticket_id, number, url, head, now],
    )?;

    Ok(())
}

/// Sets the PR's state (`merged` or `closed`). Inside the caller's transaction.
pub(super) fn set_state(conn: &Connection, ticket_id: i64, state: &str, now: i64) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE prs SET state = ?2, updated_at = ?3 WHERE ticket_id = ?1",
        params![ticket_id, state, now],
    )?;

    Ok(())
}

/// The ticket's PR row, when it has one.
pub(super) fn get(conn: &Connection, ticket_id: i64) -> Result<Option<PrRow>, StoreError> {
    conn.query_row(
        "SELECT ticket_id, number, url, head, state FROM prs WHERE ticket_id = ?1",
        [ticket_id],
        |row| {
            Ok(PrRow {
                ticket_id: row.get(0)?,
                number: row.get(1)?,
                url: row.get(2)?,
                head: row.get(3)?,
                state: row.get(4)?,
            })
        },
    )
    .optional()
    .map_err(StoreError::from)
}

/// Every open PR whose ticket sits at `station`, oldest first.
pub(super) fn open_at_station(conn: &Connection, station: &str) -> Result<Vec<PrRow>, StoreError> {
    let mut statement = conn.prepare(
        "SELECT p.ticket_id, p.number, p.url, p.head, p.state FROM prs p
         JOIN tickets t ON t.id = p.ticket_id
         WHERE p.state = 'open' AND t.station = ?1 ORDER BY p.ticket_id",
    )?;

    let rows = statement
        .query_map([station], |row| {
            Ok(PrRow {
                ticket_id: row.get(0)?,
                number: row.get(1)?,
                url: row.get(2)?,
                head: row.get(3)?,
                state: row.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;

    Ok(rows)
}

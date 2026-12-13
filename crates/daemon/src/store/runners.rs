//! The runners that are connected (migration 024): one row per runner connection, written by the daemon the runner is
//! connected to and read by every daemon on the database, so a team board sees all of them.
//!
//! A daemon deletes its row when the connection ends and touches `last_seen` on a heartbeat. A row a crashed daemon
//! left behind stops being touched: readers ignore the rows older than their `stale_before` and the presence task
//! prunes them.

use harness_useful_kanban_protocol::{Harness, RuntimeKind};

use crate::db::{Connection, Row};
use crate::params;

use super::StoreError;

/// What a runner offers to run jobs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerOffer {
    pub harnesses: Vec<Harness>,
    pub runtimes: Vec<RuntimeKind>,
    pub labels: Vec<String>,
    /// How many jobs it runs at once.
    pub slots: u32,
}

/// A connected runner as the database holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerRow {
    /// Made by the daemon for this connection; the runner's own id is not unique.
    pub id: String,
    /// The id the runner gave in its hello, when it gave one.
    pub runner: Option<String>,
    /// The runner's own version.
    pub version: String,
    pub offer: RunnerOffer,
    /// How many jobs it runs now.
    pub busy: u32,
    /// Unix milliseconds.
    pub connected_at: i64,
    /// Unix milliseconds of the last heartbeat.
    pub last_seen: i64,
}

const COLUMNS: &str = "id, runner, version, harnesses, runtimes, labels, slots, busy, connected_at, last_seen";

/// Adds a runner that just connected, with no job yet.
pub(super) fn register(
    conn: &Connection,
    id: &str,
    runner: Option<&str>,
    version: &str,
    offer: &RunnerOffer,
    now: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO runners (id, runner, version, harnesses, runtimes, labels, slots, busy, connected_at, last_seen)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?8)",
        params![
            id,
            runner,
            version,
            names(&offer.harnesses),
            names(&offer.runtimes),
            names(&offer.labels),
            offer.slots,
            now
        ],
    )?;

    Ok(())
}

/// Replaces what a runner offers.
pub(super) fn update(conn: &Connection, id: &str, offer: &RunnerOffer, now: i64) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE runners SET harnesses = ?1, runtimes = ?2, labels = ?3, slots = ?4, last_seen = ?5 WHERE id = ?6",
        params![
            names(&offer.harnesses),
            names(&offer.runtimes),
            names(&offer.labels),
            offer.slots,
            now,
            id
        ],
    )?;

    Ok(())
}

pub(super) fn set_busy(conn: &Connection, id: &str, busy: u32) -> Result<(), StoreError> {
    conn.execute("UPDATE runners SET busy = ?1 WHERE id = ?2", params![busy, id])?;

    Ok(())
}

/// Whether the row was there to touch: the presence task may have pruned it after a long stall.
pub(super) fn touch(conn: &Connection, id: &str, now: i64) -> Result<bool, StoreError> {
    let touched = conn.execute("UPDATE runners SET last_seen = ?1 WHERE id = ?2", params![now, id])?;

    Ok(touched > 0)
}

pub(super) fn remove(conn: &Connection, id: &str) -> Result<(), StoreError> {
    conn.execute("DELETE FROM runners WHERE id = ?1", params![id])?;

    Ok(())
}

/// The runners seen at or after `stale_before`, oldest connection first.
pub(super) fn live(conn: &Connection, stale_before: i64) -> Result<Vec<RunnerRow>, StoreError> {
    let rows = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM runners WHERE last_seen >= ?1 ORDER BY connected_at, id"
        ))?
        .query_map(params![stale_before], from_row)?
        .collect::<Result<_, _>>()?;

    Ok(rows)
}

/// Deletes the runners last seen before `stale_before`; how many.
pub(super) fn prune(conn: &Connection, stale_before: i64) -> Result<u64, StoreError> {
    Ok(conn.execute("DELETE FROM runners WHERE last_seen < ?1", params![stale_before])?)
}

/// The names as a JSON array of text.
fn names<T: ToString>(items: &[T]) -> String {
    let names: Vec<String> = items.iter().map(ToString::to_string).collect();

    serde_json::to_string(&names).expect("names serialize")
}

fn from_row(row: &Row<'_>) -> crate::db::Result<RunnerRow> {
    let harnesses: String = row.get(3)?;
    let runtimes: String = row.get(4)?;
    let labels: String = row.get(5)?;

    Ok(RunnerRow {
        id: row.get(0)?,
        runner: row.get(1)?,
        version: row.get(2)?,
        offer: RunnerOffer {
            // A name this build does not know (a newer daemon wrote it to a shared database) offers nothing here.
            harnesses: parse_names(&harnesses),
            runtimes: parse_names(&runtimes),
            labels: serde_json::from_str(&labels).unwrap_or_default(),
            slots: row.get(6)?,
        },
        busy: row.get(7)?,
        connected_at: row.get(8)?,
        last_seen: row.get(9)?,
    })
}

/// The names in a JSON array that parse as `T`.
fn parse_names<T: std::str::FromStr>(text: &str) -> Vec<T> {
    let names: Vec<String> = serde_json::from_str(text).unwrap_or_default();

    names.iter().filter_map(|name| name.parse().ok()).collect()
}

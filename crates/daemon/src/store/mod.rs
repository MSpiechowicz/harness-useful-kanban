//! The ticket store over one SQLite connection.
//!
//! The connection sits behind a mutex and every call runs on a blocking thread. A mutation commits the ticket and its
//! activity row in one transaction, then publishes the new row to the hub while it still holds the connection, so the
//! stream sees rows in id order and never sees one that is not committed.

mod activity;
mod preferences;
mod sessions;
mod tickets;

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use harness_useful_kanban_protocol::Station;
use rusqlite::Connection;
use tokio::sync::broadcast;

pub use activity::Actor;

use crate::db::{self, DbError};
use crate::events::EventHub;
use crate::model::{ActivityEvent, ActivityPage, Board, Preferences, Theme, Ticket, TicketSummary, now_millis};

/// How many missed rows an event stream replays before it asks the board to reload instead.
pub const REPLAY_CAP: usize = 500;

/// Why a store call failed.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found")]
    NotFound,

    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),

    #[error("a store task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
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

/// The tickets, the activity log and the preferences. Cheap to clone; clones share the connection.
#[derive(Debug, Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    hub: EventHub,
}

impl Store {
    pub fn new(conn: Connection, hub: EventHub) -> Self {
        Self {
            conn: Arc::new(Mutex::new(conn)),
            hub,
        }
    }

    /// Opens the database at `path` (creating and migrating it) and publishes changes to `hub`.
    pub fn open(path: &Path, hub: EventHub) -> Result<Self, DbError> {
        Ok(Self::new(db::open(path)?, hub))
    }

    /// Receives every activity row committed from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<ActivityEvent>> {
        self.hub.subscribe()
    }

    /// Creates a ticket in the backlog, logged as `actor`'s doing.
    pub async fn create_ticket(&self, actor: Actor, title: String, description: String) -> Result<Ticket, StoreError> {
        self.run(move |conn, hub| {
            let created = tickets::create(conn, actor, &title, &description, now_millis())?;
            hub.publish(created.event);

            Ok(created.ticket)
        })
        .await
    }

    /// Moves a ticket to `station`, logged as `actor`'s doing. Moving it to the station it is in changes nothing and
    /// writes no row.
    pub async fn move_ticket(&self, actor: Actor, id: i64, station: Station) -> Result<Ticket, StoreError> {
        self.run(move |conn, hub| {
            let moved = tickets::move_to(conn, actor, id, station, now_millis())?;

            if let Some(event) = moved.event {
                hub.publish(event);
            }

            Ok(moved.ticket)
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

    /// A page of the activity log, newest first.
    pub async fn activity(&self, query: ActivityQuery) -> Result<ActivityPage, StoreError> {
        self.run(move |conn, _| activity::page(conn, query)).await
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

    /// The rows after `after`, oldest first, each with its ticket as it is now.
    pub async fn replay(&self, after: i64) -> Result<Replay, StoreError> {
        self.run(move |conn, _| activity::replay(conn, after)).await
    }

    pub async fn preferences(&self) -> Result<Preferences, StoreError> {
        self.run(|conn, _| preferences::get(conn)).await
    }

    pub async fn set_theme(&self, theme: Theme) -> Result<Preferences, StoreError> {
        self.run(move |conn, _| preferences::set_theme(conn, theme)).await
    }

    /// Stores a session (by the hash of its id) that lasts until `expires_at`, and prunes the expired ones.
    pub async fn create_session(&self, id_hash: String, expires_at: i64) -> Result<(), StoreError> {
        self.run(move |conn, _| sessions::create(conn, &id_hash, now_millis(), expires_at))
            .await
    }

    /// True when a session with this id hash exists and has not expired.
    pub async fn session_is_valid(&self, id_hash: String) -> Result<bool, StoreError> {
        self.run(move |conn, _| sessions::is_valid(conn, &id_hash, now_millis()))
            .await
    }

    pub async fn delete_session(&self, id_hash: String) -> Result<(), StoreError> {
        self.run(move |conn, _| sessions::delete(conn, &id_hash)).await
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

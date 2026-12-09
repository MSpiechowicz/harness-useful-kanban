//! Browser sessions: the SHA-256 hash of each session id, with its lifetime — and the user it belongs to, when it
//! was made by a password sign-in (a session made from the daemon token has none).

use crate::db::{Connection, OptionalExtension};
use crate::params;

use super::StoreError;
use crate::model::{User, rfc3339};

/// Stores a session and drops the ones that have expired.
pub(super) fn create(
    conn: &Connection,
    id_hash: &str,
    now: i64,
    expires_at: i64,
    user_id: Option<i64>,
) -> Result<(), StoreError> {
    conn.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
    conn.execute(
        "INSERT INTO sessions (id_hash, created_at, expires_at, user_id) VALUES (?1, ?2, ?3, ?4)",
        params![id_hash, now, expires_at, user_id],
    )?;

    Ok(())
}

/// The user a live session belongs to, when it was made by a password sign-in.
pub(super) fn user_of(conn: &Connection, id_hash: &str, now: i64) -> Result<Option<User>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT u.id, u.username, u.created_at FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.id_hash = ?1 AND s.expires_at > ?2",
            params![id_hash, now],
            |row| {
                Ok(User {
                    id: row.get(0)?,
                    username: row.get(1)?,
                    created_at: rfc3339(row.get(2)?),
                })
            },
        )
        .optional()?)
}

/// True when the session exists and has not expired.
pub(super) fn is_valid(conn: &Connection, id_hash: &str, now: i64) -> Result<bool, StoreError> {
    let found: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sessions WHERE id_hash = ?1 AND expires_at > ?2",
        (id_hash, now),
        |row| row.get(0),
    )?;

    Ok(found > 0)
}

pub(super) fn delete(conn: &Connection, id_hash: &str) -> Result<(), StoreError> {
    conn.execute("DELETE FROM sessions WHERE id_hash = ?1", [id_hash])?;

    Ok(())
}

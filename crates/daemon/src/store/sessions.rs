//! Browser sessions: the SHA-256 hash of each session id, with its lifetime.

use rusqlite::Connection;

use super::StoreError;

/// Stores a session and drops the ones that have expired.
pub(super) fn create(conn: &Connection, id_hash: &str, now: i64, expires_at: i64) -> Result<(), StoreError> {
    conn.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
    conn.execute(
        "INSERT INTO sessions (id_hash, created_at, expires_at) VALUES (?1, ?2, ?3)",
        (id_hash, now, expires_at),
    )?;

    Ok(())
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

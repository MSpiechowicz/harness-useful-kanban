//! The scoped token of a job: minted when a runner claims the job, stored as its SHA-256 hash only, and valid
//! while the job is open (queued, running or parked). The lookup's join on the job's state enforces that, so a
//! token dies with its job without any cleanup.

use crate::db::{Connection, OptionalExtension};
use crate::params;

use crate::auth;
use crate::store::StoreError;

/// A new token for `job_id`: 32 random bytes as 64 hex characters. Only the hash goes into the database; the raw
/// token is returned once, to the runner that claimed the job.
pub(super) fn mint(conn: &Connection, job_id: i64, now: i64) -> Result<String, StoreError> {
    let token =
        auth::new_session_id().map_err(|error| StoreError::Conflict(format!("cannot mint a job token: {error}")))?;
    let hash = auth::hash_session_id(&token);

    conn.execute(
        "INSERT INTO job_tokens (token_hash, job_id, created_at) VALUES (?1, ?2, ?3)",
        params![hash, job_id, now],
    )?;

    Ok(token)
}

/// The open job `token` was minted for, or none when the token is unknown or its job has ended.
pub(super) fn job_of(conn: &Connection, token: &str) -> Result<Option<i64>, StoreError> {
    let hash = auth::hash_session_id(token);

    conn.query_row(
        "SELECT job_tokens.job_id FROM job_tokens
         JOIN jobs ON jobs.id = job_tokens.job_id
         WHERE job_tokens.token_hash = ?1 AND jobs.state IN ('queued','running','parked')",
        [hash],
        |row| row.get(0),
    )
    .optional()
    .map_err(StoreError::from)
}

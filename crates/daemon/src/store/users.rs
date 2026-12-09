//! The board users (multi-user sign-in, design 12): created with an Argon2id hash of the password, listed and
//! verified by username. The hash never leaves the store.

use rusqlite::{Connection, OptionalExtension};

use super::StoreError;
use crate::model::{User, now_millis, rfc3339};
use crate::password;

/// The longest username, in characters (same rule as a runner label).
pub const MAX_USERNAME_CHARS: usize = 64;

/// True when `username` is a valid one: 1 to 64 characters of letters, digits and `- _ .`, not starting with `-`.
pub fn is_valid_username(username: &str) -> bool {
    (1..=MAX_USERNAME_CHARS).contains(&username.chars().count())
        && !username.starts_with('-')
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Creates the user with `password`, stored as an Argon2id hash. A taken username is a conflict.
pub(super) fn create(conn: &Connection, username: &str, password: &str) -> Result<User, StoreError> {
    let hash = password::hash(password).map_err(|error| StoreError::Conflict(error.to_string()))?;
    let now = now_millis();

    let inserted = conn.execute(
        "INSERT INTO users (username, password_hash, created_at) VALUES (?1, ?2, ?3)",
        (username, hash, now),
    );

    match inserted {
        Ok(_) => {}
        // A UNIQUE violation on the username.
        Err(rusqlite::Error::SqliteFailure(code, _)) if code.code == rusqlite::ErrorCode::ConstraintViolation => {
            return Err(StoreError::Conflict(format!("the username `{username}` is taken")));
        }
        Err(error) => return Err(error.into()),
    }

    Ok(User {
        id: conn.last_insert_rowid(),
        username: username.to_owned(),
        created_at: rfc3339(now),
    })
}

/// The user with `username` when the `password` matches its stored hash; none for an unknown username or a wrong
/// password alike, so the answer does not tell which.
pub(super) fn verify(conn: &Connection, username: &str, password: &str) -> Result<Option<User>, StoreError> {
    let stored: Option<(i64, String, i64)> = conn
        .query_row(
            "SELECT id, password_hash, created_at FROM users WHERE username = ?1",
            [username],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;

    let Some((id, hash, created_at)) = stored else {
        return Ok(None);
    };

    if !password::verify(&hash, password) {
        return Ok(None);
    }

    Ok(Some(User {
        id,
        username: username.to_owned(),
        created_at: rfc3339(created_at),
    }))
}

/// Every user, oldest first. Names only, never hashes.
pub(super) fn list(conn: &Connection) -> Result<Vec<User>, StoreError> {
    let mut statement = conn.prepare("SELECT id, username, created_at FROM users ORDER BY id ASC")?;

    Ok(statement
        .query_map([], |row| {
            Ok(User {
                id: row.get(0)?,
                username: row.get(1)?,
                created_at: rfc3339(row.get(2)?),
            })
        })?
        .collect::<Result<_, _>>()?)
}

//! The board's preferences, kept as key and value rows.

use rusqlite::{Connection, OptionalExtension};

use super::StoreError;
use crate::model::{Preferences, Theme};

const THEME_KEY: &str = "theme";

/// The stored preferences; the theme is `system` until one is set.
pub(super) fn get(conn: &Connection) -> Result<Preferences, StoreError> {
    let stored: Option<String> = conn
        .query_row("SELECT value FROM preferences WHERE key = ?1", [THEME_KEY], |row| {
            row.get(0)
        })
        .optional()?;

    let theme = stored.as_deref().and_then(Theme::from_name).unwrap_or(Theme::System);

    Ok(Preferences { theme })
}

pub(super) fn set_theme(conn: &Connection, theme: Theme) -> Result<Preferences, StoreError> {
    conn.execute(
        "INSERT INTO preferences (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [THEME_KEY, theme.as_str()],
    )?;

    Ok(Preferences { theme })
}

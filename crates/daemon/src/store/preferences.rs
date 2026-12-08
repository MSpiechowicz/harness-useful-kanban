//! The board's preferences, kept as key and value rows.

use std::collections::BTreeMap;

use harness_useful_kanban_protocol::Station;
use rusqlite::{Connection, OptionalExtension};

use super::StoreError;
use crate::model::{ColumnStyle, Preferences, PreferencesUpdate, Theme};

const THEME_KEY: &str = "theme";
const COLUMNS_KEY: &str = "columns";

/// The stored preferences; the theme is `system` and no column has a style until they are set. A stored column style
/// that is not valid any more is left out.
pub(super) fn get(conn: &Connection) -> Result<Preferences, StoreError> {
    let theme = read(conn, THEME_KEY)?
        .as_deref()
        .and_then(Theme::from_name)
        .unwrap_or(Theme::System);

    let columns = read(conn, COLUMNS_KEY)?
        .and_then(|stored| serde_json::from_str::<BTreeMap<String, ColumnStyle>>(&stored).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|(station, style)| station.parse::<Station>().is_ok() && style.is_valid())
        .collect();

    Ok(Preferences { theme, columns })
}

/// Stores the theme, and the column styles when the update has them, in one transaction; returns what is stored.
pub(super) fn set(conn: &mut Connection, update: PreferencesUpdate) -> Result<Preferences, StoreError> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

    write(&tx, THEME_KEY, update.theme.as_str())?;

    if let Some(columns) = &update.columns {
        let columns =
            serde_json::to_string(columns).map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;

        write(&tx, COLUMNS_KEY, &columns)?;
    }

    let stored = get(&tx)?;

    tx.commit()?;

    Ok(stored)
}

fn read(conn: &Connection, key: &str) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row("SELECT value FROM preferences WHERE key = ?1", [key], |row| row.get(0))
        .optional()?)
}

fn write(conn: &Connection, key: &str, value: &str) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO preferences (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;

    Ok(())
}

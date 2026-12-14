//! The board's preferences, kept as key and value rows.

use std::collections::BTreeMap;

use crate::db::{Connection, OptionalExtension, TransactionBehavior};
use harness_useful_kanban_protocol::Station;

use super::StoreError;
use crate::model::{BoardView, ColumnStyle, Preferences, PreferencesUpdate, Theme};

const THEME_KEY: &str = "theme";
const BOARD_VIEW_KEY: &str = "board_view";
const COLUMNS_KEY: &str = "columns";
/// The activity retention in days, stored as text; absent means keep forever (Settings → Data).
const RETENTION_DAYS_KEY: &str = "retention_days";

/// The stored preferences; the theme is `system` and no column has a style until they are set. A stored column style
/// that is not valid any more is left out.
pub(super) fn get(conn: &Connection) -> Result<Preferences, StoreError> {
    let theme = read(conn, THEME_KEY)?
        .as_deref()
        .and_then(Theme::from_name)
        .unwrap_or(Theme::System);

    let board_view = read(conn, BOARD_VIEW_KEY)?
        .as_deref()
        .and_then(BoardView::from_name)
        .unwrap_or(BoardView::Classic);

    let columns = read(conn, COLUMNS_KEY)?
        .and_then(|stored| serde_json::from_str::<BTreeMap<String, ColumnStyle>>(&stored).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|(station, style)| station.parse::<Station>().is_ok() && style.is_valid())
        .collect();

    Ok(Preferences {
        theme,
        board_view,
        columns,
    })
}

/// Store only the supplied preferences and return the full snapshot in one transaction.
pub(super) fn set(conn: &mut Connection, update: PreferencesUpdate) -> Result<Preferences, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    if let Some(theme) = update.theme {
        write(&tx, THEME_KEY, theme.as_str())?;
    }

    if let Some(view) = update.board_view {
        write(&tx, BOARD_VIEW_KEY, view.as_str())?;
    }

    if let Some(columns) = &update.columns {
        let columns =
            serde_json::to_string(columns).map_err(|error| crate::db::Error::Conversion(error.to_string()))?;

        write(&tx, COLUMNS_KEY, &columns)?;
    }

    let stored = get(&tx)?;

    tx.commit()?;

    Ok(stored)
}

/// The activity retention in days; none when it is not set, which keeps the log forever.
pub(super) fn retention_days(conn: &Connection) -> Result<Option<u32>, StoreError> {
    Ok(read(conn, RETENTION_DAYS_KEY)?
        .and_then(|stored| stored.parse::<u32>().ok())
        .filter(|days| *days >= 1))
}

/// Stores the activity retention in days; none removes the setting, so the log is kept forever.
pub(super) fn set_retention_days(conn: &Connection, days: Option<u32>) -> Result<(), StoreError> {
    match days {
        Some(days) => write(conn, RETENTION_DAYS_KEY, &days.to_string()),
        None => {
            conn.execute("DELETE FROM preferences WHERE key = ?1", [RETENTION_DAYS_KEY])?;

            Ok(())
        }
    }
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

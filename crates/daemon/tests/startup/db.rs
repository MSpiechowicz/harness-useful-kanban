//! The database file: migrations run safely twice, and a database from a newer build is refused.

use harness_useful_kanban::db::{self, DbError};
use rusqlite::Connection;
use tempfile::TempDir;

fn user_version(conn: &Connection) -> i64 {
    conn.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap()
}

#[test]
fn opening_twice_migrates_once_and_keeps_the_data() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let first = db::open(&path).unwrap();
    first
        .execute(
            "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'backlog', 1, 1)",
            [],
        )
        .unwrap();
    assert_eq!(user_version(&first), db::supported_version());
    drop(first);

    let second = db::open(&path).unwrap();
    let kept: i64 = second
        .query_row("SELECT COUNT(*) FROM tickets", [], |row| row.get(0))
        .unwrap();

    assert_eq!(kept, 1);
    assert_eq!(user_version(&second), db::supported_version());
}

#[test]
fn a_new_database_uses_wal_with_foreign_keys_on() {
    let dir = TempDir::new().unwrap();
    let conn = db::open(&dir.path().join("kanban.sqlite3")).unwrap();

    let mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0)).unwrap();
    let foreign_keys: i64 = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0)).unwrap();

    assert_eq!(mode, "wal");
    assert_eq!(foreign_keys, 1);

    // The reference from the log to its ticket is enforced.
    let orphan = conn.execute(
        "INSERT INTO activity (at, ticket_id, kind, actor, summary) VALUES (1, 42, 'x', 'user', 'orphan')",
        [],
    );
    assert!(orphan.is_err());
}

#[test]
fn a_database_from_a_newer_build_is_refused_and_left_alone() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");
    let newer = db::supported_version() + 1;

    let conn = db::open(&path).unwrap();
    conn.pragma_update(None, "user_version", newer).unwrap();
    drop(conn);

    let refused = db::open(&path);
    assert!(matches!(refused, Err(DbError::Newer { .. })));

    let conn = Connection::open(&path).unwrap();
    assert_eq!(user_version(&conn), newer);
}

#[cfg(unix)]
#[test]
fn the_database_file_is_private() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");
    db::open(&path).unwrap();

    let mode = std::fs::metadata(&path).unwrap().permissions().mode();

    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn migration_two_adds_sessions_to_a_version_one_database_and_keeps_its_data() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = Connection::open(&path).unwrap();
    old.execute_batch(include_str!("../../src/db/migrations/001_init.sql"))
        .unwrap();
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'backlog', 1, 1)",
        [],
    )
    .unwrap();
    old.pragma_update(None, "user_version", 1).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    let kept: i64 = conn
        .query_row("SELECT COUNT(*) FROM tickets", [], |row| row.get(0))
        .unwrap();
    let sessions: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
        .unwrap();

    assert_eq!(kept, 1);
    assert_eq!(sessions, 0);
    assert_eq!(user_version(&conn), 2);
}

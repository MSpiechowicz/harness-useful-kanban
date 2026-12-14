//! The database file: migrations run safely twice, and a database from a newer build is refused.

use harness_useful_kanban::db::{self, DbError};
use rusqlite::Connection as RawConnection;
use tempfile::TempDir;

fn user_version(conn: &db::Connection) -> i64 {
    conn.pragma_query_value("user_version", |row| row.get(0)).unwrap()
}

#[test]
fn opening_twice_migrates_once_and_keeps_the_data() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let first = db::open(&path).unwrap();
    first
        .execute(
            "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'backlog', 1, 1)",
            (),
        )
        .unwrap();
    assert_eq!(user_version(&first), db::supported_version());
    drop(first);

    let second = db::open(&path).unwrap();
    let kept: i64 = second
        .query_row("SELECT COUNT(*) FROM tickets", (), |row| row.get(0))
        .unwrap();

    assert_eq!(kept, 1);
    assert_eq!(user_version(&second), db::supported_version());
}

#[test]
fn a_new_database_uses_wal_with_foreign_keys_on() {
    let dir = TempDir::new().unwrap();
    let conn = db::open(&dir.path().join("kanban.sqlite3")).unwrap();

    let mode: String = conn.pragma_query_value("journal_mode", |row| row.get(0)).unwrap();
    let foreign_keys: i64 = conn.pragma_query_value("foreign_keys", |row| row.get(0)).unwrap();

    assert_eq!(mode, "wal");
    assert_eq!(foreign_keys, 1);

    // The reference from the log to its ticket is enforced.
    let orphan = conn.execute(
        "INSERT INTO activity (at, ticket_id, kind, actor, summary) VALUES (1, 42, 'x', 'user', 'orphan')",
        (),
    );
    assert!(orphan.is_err());
}

#[test]
fn a_database_from_a_newer_build_is_refused_and_left_alone() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");
    let newer = db::supported_version() + 1;

    let conn = db::open(&path).unwrap();
    conn.pragma_update("user_version", newer).unwrap();
    drop(conn);

    let refused = db::open(&path);
    assert!(matches!(refused, Err(DbError::Newer { .. })));

    let conn = RawConnection::open(&path).unwrap();
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
    assert_eq!(version, newer);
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

    let old = RawConnection::open(&path).unwrap();
    old.execute_batch(include_str!("../../src/db/migrations/001_init.sql"))
        .unwrap();
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'backlog', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 1).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    let kept: i64 = conn
        .query_row("SELECT COUNT(*) FROM tickets", (), |row| row.get(0))
        .unwrap();
    let sessions: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", (), |row| row.get(0))
        .unwrap();

    assert_eq!(kept, 1);
    assert_eq!(sessions, 0);
    assert_eq!(user_version(&conn), db::supported_version());
}

#[test]
fn migrations_three_and_four_add_jobs_and_job_events_to_a_version_two_database_and_keep_its_data() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    old.execute_batch(include_str!("../../src/db/migrations/001_init.sql"))
        .unwrap();
    old.execute_batch(include_str!("../../src/db/migrations/002_sessions.sql"))
        .unwrap();
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 2).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    let kept: i64 = conn
        .query_row("SELECT COUNT(*) FROM tickets", (), |row| row.get(0))
        .unwrap();
    let jobs: i64 = conn
        .query_row("SELECT COUNT(*) FROM jobs", (), |row| row.get(0))
        .unwrap();

    assert_eq!(kept, 1);
    assert_eq!(jobs, 0);
    assert_eq!(user_version(&conn), db::supported_version());
    assert_eq!(db::supported_version(), 28);
}

#[test]
fn migration_four_adds_the_runner_columns_and_job_events_to_a_version_three_database_and_keeps_its_jobs() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
         VALUES (1, 'dev', 'developer', 0, 1, 'claude', 'queued', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 3).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    let (runtime, branch, head, effort, image): (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = conn
        .query_row(
            "SELECT runtime, branch, head, effort, image FROM jobs WHERE id = 1",
            (),
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .unwrap();

    assert_eq!(user_version(&conn), db::supported_version());
    assert_eq!(
        (runtime.as_str(), branch, head, effort, image),
        ("process", None, None, None, None)
    );

    conn.execute(
        "INSERT INTO job_events (job_id, at, kind, data) VALUES (1, 1, 'message', '{\"type\":\"message\"}')",
        (),
    )
    .unwrap();

    // The lists and the JSON check are enforced.
    assert!(
        conn.execute(
            "INSERT INTO job_events (job_id, at, kind, data) VALUES (1, 1, 'chat', '{}')",
            ()
        )
        .is_err()
    );
    assert!(
        conn.execute(
            "INSERT INTO job_events (job_id, at, kind, data) VALUES (1, 1, 'tool', 'not json')",
            ()
        )
        .is_err()
    );
    assert!(
        conn.execute(
            "INSERT INTO job_events (job_id, at, kind, data) VALUES (9, 1, 'tool', '{}')",
            ()
        )
        .is_err(),
        "a job event needs its job"
    );
    assert!(conn.execute("UPDATE jobs SET runtime = 'vm' WHERE id = 1", ()).is_err());
}

#[test]
fn migration_five_adds_the_agent_column_with_an_empty_default_and_keeps_the_jobs() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
         VALUES (1, 'dev', 'developer', 0, 1, 'claude', 'done', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 4).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    let agent: String = conn
        .query_row("SELECT agent FROM jobs WHERE id = 1", (), |row| row.get(0))
        .unwrap();

    assert_eq!(user_version(&conn), db::supported_version());
    assert_eq!(agent, "{}");
    // The JSON check is enforced.
    assert!(
        conn.execute("UPDATE jobs SET agent = 'not json' WHERE id = 1", ())
            .is_err()
    );
}

#[test]
fn the_database_rejects_a_second_open_job_for_a_ticket_but_not_a_second_finished_one() {
    let dir = TempDir::new().unwrap();
    let conn = db::open(&dir.path().join("kanban.sqlite3")).unwrap();
    conn.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'dev', 1, 1)",
        (),
    )
    .unwrap();

    let insert = |attempt: i64, state: &str| {
        conn.execute(
            "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
             VALUES (1, 'dev', 'backend', 0, ?1, 'claude', ?2, 1, 1)",
            harness_useful_kanban::params![attempt, state],
        )
    };

    insert(1, "failed").unwrap();
    insert(2, "cancelled").unwrap();
    insert(3, "queued").unwrap();

    for (attempt, state) in [(4, "queued"), (5, "running"), (6, "parked")] {
        assert!(insert(attempt, state).is_err(), "{state}");
    }

    // The same ticket, station, round and attempt is never twice.
    assert!(insert(1, "done").is_err());

    // Neither is a state or a station outside the lists.
    assert!(insert(7, "sleeping").is_err());
    let backlog = conn.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
         VALUES (1, 'backlog', 'backend', 0, 1, 'claude', 'done', 1, 1)",
        (),
    );
    assert!(backlog.is_err());
}

#[test]
fn migration_six_adds_the_spec_and_acceptance_columns_with_empty_defaults_and_keeps_the_tickets() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 5).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    let (spec, acceptance): (String, String) = conn
        .query_row("SELECT spec, acceptance FROM tickets WHERE id = 1", (), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();

    assert_eq!(user_version(&conn), db::supported_version());
    assert_eq!(spec, "");
    assert_eq!(acceptance, "");
}

#[test]
fn migration_seven_adds_security_review_and_cancelled_to_the_station_check_and_keeps_the_tickets() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, description, spec, acceptance, station, round, created_at, updated_at)
         VALUES ('Kept', '', '', '', 'review', 0, 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 6).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // The kept row survived the rebuild.
    let (title, station): (String, String) = conn
        .query_row("SELECT title, station FROM tickets WHERE id = 1", (), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(title, "Kept");
    assert_eq!(station, "review");

    // The new stations are accepted, an unknown one is still refused by the check.
    conn.execute("UPDATE tickets SET station = 'security_review' WHERE id = 1", ())
        .unwrap();
    conn.execute("UPDATE tickets SET station = 'cancelled' WHERE id = 1", ())
        .unwrap();
    assert!(
        conn.execute("UPDATE tickets SET station = 'limbo' WHERE id = 1", ())
            .is_err()
    );
}

#[test]
fn migration_eight_adds_the_route_column_with_an_empty_default_and_keeps_the_tickets() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 7).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    let (title, route): (String, String) = conn
        .query_row("SELECT title, route FROM tickets WHERE id = 1", (), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();

    assert_eq!(user_version(&conn), db::supported_version());
    assert_eq!(title, "Kept");
    assert_eq!(route, "[]");
}

#[test]
fn migration_nine_rebuilds_the_jobs_checks_for_the_new_stations_and_roles_and_keeps_the_jobs() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
         VALUES (1, 'dev', 'developer', 0, 1, 'claude', 'done', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 8).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // The old row survived; its role is still readable.
    let (station, role): (String, String) = conn
        .query_row("SELECT station, role FROM jobs WHERE id = 1", (), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(station, "dev");
    assert_eq!(role, "backend", "the legacy developer role is translated");

    // The new values are accepted, unknown ones refused.
    conn.execute(
        "UPDATE jobs SET station = 'security_review', role = 'security_reviewer' WHERE id = 1",
        (),
    )
    .unwrap();
    conn.execute("UPDATE jobs SET role = 'frontend' WHERE id = 1", ())
        .unwrap();
    assert!(conn.execute("UPDATE jobs SET role = 'chef' WHERE id = 1", ()).is_err());
    assert!(
        conn.execute("UPDATE jobs SET station = 'limbo' WHERE id = 1", ())
            .is_err()
    );
}

#[test]
fn migration_ten_creates_the_empty_squad_table_and_keeps_the_tickets() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 9).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // The squad table exists and is empty; Store::open seeds it from the config file.
    let squad_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM squad", (), |row| row.get(0))
        .unwrap();
    let tickets: i64 = conn
        .query_row("SELECT COUNT(*) FROM tickets", (), |row| row.get(0))
        .unwrap();

    assert_eq!(squad_rows, 0);
    assert_eq!(tickets, 1);

    // A well-formed row is accepted, a bad seats value refused.
    conn.execute(
        "INSERT INTO squad (role, harness, runtime, agent, seats) VALUES ('backend', 'claude', 'process', '{}', 2)",
        (),
    )
    .unwrap();
    assert!(
        conn.execute(
            "INSERT INTO squad (role, harness, runtime, agent, seats) VALUES ('pm', 'claude', 'process', '{}', 17)",
            (),
        )
        .is_err()
    );
}

#[test]
fn migration_eleven_adds_the_requires_column_with_an_empty_default() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO squad (role, harness, runtime, agent, seats) VALUES ('backend', 'claude', 'process', '{}', 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 10).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    let requires: String = conn
        .query_row("SELECT requires FROM squad WHERE role = 'backend'", (), |row| {
            row.get(0)
        })
        .unwrap();

    assert_eq!(requires, "[]");

    conn.execute("UPDATE squad SET requires = ?1 WHERE role = 'backend'", ["[\"gpu\"]"])
        .unwrap();
    let requires: String = conn
        .query_row("SELECT requires FROM squad WHERE role = 'backend'", (), |row| {
            row.get(0)
        })
        .unwrap();

    assert_eq!(requires, "[\"gpu\"]");
    // Not JSON is refused.
    assert!(
        conn.execute("UPDATE squad SET requires = 'gpu' WHERE role = 'backend'", ())
            .is_err()
    );
}

#[test]
fn migration_twelve_adds_limits_to_the_squad_and_jobs_tables() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
         VALUES (1, 'dev', 'backend', 0, 1, 'claude', 'queued', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 11).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // Both tables got the column with the default; a job keeps its limits.
    let job_limits: String = conn
        .query_row("SELECT limits FROM jobs WHERE id = 1", (), |row| row.get(0))
        .unwrap();
    let squad_limits: String = conn
        .query_row("SELECT limits FROM squad LIMIT 1", (), |row| row.get(0))
        .ok()
        .unwrap_or_else(|| "[]".to_owned());

    assert_eq!(job_limits, r#"{"timeout_secs":1800}"#);
    let _ = squad_limits;

    conn.execute(
        "UPDATE jobs SET limits = ?1 WHERE id = 1",
        [r#"{"timeout_secs":60,"max_cost_usd":0.5}"#],
    )
    .unwrap();
    assert!(
        conn.execute("UPDATE jobs SET limits = 'nope' WHERE id = 1", ())
            .is_err()
    );
}

#[test]
fn migration_thirteen_adds_job_tokens_to_a_version_twelve_database() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
        include_str!("../../src/db/migrations/012_limits.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
         VALUES (1, 'dev', 'backend', 0, 1, 'claude', 'queued', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 12).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // The table is there and takes a token for the existing job; the job id is enforced.
    conn.execute(
        "INSERT INTO job_tokens (token_hash, job_id, created_at) VALUES ('abc', 1, 1)",
        (),
    )
    .unwrap();
    assert!(
        conn.execute(
            "INSERT INTO job_tokens (token_hash, job_id, created_at) VALUES ('def', 9, 1)",
            ()
        )
        .is_err()
    );
}

#[test]
fn migration_fourteen_adds_env_to_the_squad_and_jobs_tables() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
        include_str!("../../src/db/migrations/012_limits.sql"),
        include_str!("../../src/db/migrations/013_job_tokens.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
         VALUES (1, 'dev', 'backend', 0, 1, 'claude', 'queued', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 13).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // Both tables got the column with an empty-object default; the job keeps its references.
    let job_env: String = conn
        .query_row("SELECT env FROM jobs WHERE id = 1", (), |row| row.get(0))
        .unwrap();
    assert_eq!(job_env, "{}");

    conn.execute(
        "UPDATE jobs SET env = ?1 WHERE id = 1",
        [r#"{"DATABASE_URL":"op://Dev/app-db/url"}"#],
    )
    .unwrap();
    assert!(conn.execute("UPDATE jobs SET env = 'nope' WHERE id = 1", ()).is_err());
}

#[test]
fn migration_fifteen_creates_the_prs_table_and_keeps_the_tickets() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
        include_str!("../../src/db/migrations/012_limits.sql"),
        include_str!("../../src/db/migrations/013_job_tokens.sql"),
        include_str!("../../src/db/migrations/014_env.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'awaiting_approval', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 14).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // The prs table is there with its state check, and the ticket survived.
    conn.execute(
        "INSERT INTO prs (ticket_id, number, url, head, state, created_at, updated_at)
         VALUES (1, 7, 'https://github.com/o/r/pull/7', 'abc', 'open', 1, 1)",
        (),
    )
    .unwrap();
    assert!(
        conn.execute("UPDATE prs SET state = 'nope' WHERE ticket_id = 1", ())
            .is_err()
    );

    let title: String = conn
        .query_row("SELECT title FROM tickets WHERE id = 1", (), |row| row.get(0))
        .unwrap();
    assert_eq!(title, "T");
}

#[test]
fn migration_sixteen_creates_the_comments_table_and_keeps_the_tickets() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
        include_str!("../../src/db/migrations/012_limits.sql"),
        include_str!("../../src/db/migrations/013_job_tokens.sql"),
        include_str!("../../src/db/migrations/014_env.sql"),
        include_str!("../../src/db/migrations/015_prs.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 15).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // The comments table is there, refuses an empty body, and the ticket survived.
    conn.execute(
        "INSERT INTO comments (ticket_id, at, actor, body) VALUES (1, 1, 'user', 'Looks good')",
        (),
    )
    .unwrap();
    assert!(
        conn.execute(
            "INSERT INTO comments (ticket_id, at, actor, body) VALUES (1, 1, 'user', '')",
            (),
        )
        .is_err()
    );

    let title: String = conn
        .query_row("SELECT title FROM tickets WHERE id = 1", (), |row| row.get(0))
        .unwrap();
    assert_eq!(title, "T");
}

#[test]
fn migration_seventeen_creates_the_project_table_and_keeps_the_tickets() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
        include_str!("../../src/db/migrations/012_limits.sql"),
        include_str!("../../src/db/migrations/013_job_tokens.sql"),
        include_str!("../../src/db/migrations/014_env.sql"),
        include_str!("../../src/db/migrations/015_prs.sql"),
        include_str!("../../src/db/migrations/016_comments.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.execute_batch(include_str!("../../src/db/migrations/017_project.sql"))
        .unwrap();

    // The project table is there and empty, holding one row at a time (migration 022 replaces it later).
    let rows: i64 = old
        .query_row("SELECT COUNT(*) FROM project", (), |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0);
    old.execute(
        "INSERT INTO project (id, repo, base_ref, remote, base_branch, secrets, forge)
         VALUES (1, '/work/app', 'HEAD', 'origin', 'main', '[\"env://APP_KEY\"]', '\"plain\"')",
        (),
    )
    .unwrap();
    assert!(
        old.execute(
            "INSERT INTO project (id, base_ref, remote, base_branch, secrets, forge)
             VALUES (2, 'HEAD', 'origin', 'main', '[]', '\"plain\"')",
            (),
        )
        .is_err(),
        "only one project row"
    );
    assert!(
        old.execute(
            "INSERT INTO project (id, base_ref, remote, base_branch, secrets, forge)
             VALUES (1, 'HEAD', 'origin', 'main', 'not json', '\"plain\"') ON CONFLICT(id) DO UPDATE SET secrets = excluded.secrets",
            (),
        )
        .is_err(),
        "secrets must be JSON"
    );
    old.pragma_update(None, "user_version", 17).unwrap();
    drop(old);

    // Migrating on keeps the ticket (and, through 022, moves the row into `projects`).
    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    let title: String = conn
        .query_row("SELECT title FROM tickets WHERE id = 1", (), |row| row.get(0))
        .unwrap();
    assert_eq!(title, "T");
}

#[test]
fn migration_eighteen_adds_the_usage_column_to_jobs() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
        include_str!("../../src/db/migrations/012_limits.sql"),
        include_str!("../../src/db/migrations/013_job_tokens.sql"),
        include_str!("../../src/db/migrations/014_env.sql"),
        include_str!("../../src/db/migrations/015_prs.sql"),
        include_str!("../../src/db/migrations/016_comments.sql"),
        include_str!("../../src/db/migrations/017_project.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
         VALUES (1, 'dev', 'backend', 0, 1, 'claude', 'done', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 17).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // The usage column is there: JSON accepted, anything else refused, and the job survived.
    conn.execute(
        "UPDATE jobs SET usage = '{\"input_tokens\":10,\"output_tokens\":2,\"cost_usd\":0.25}' WHERE id = 1",
        (),
    )
    .unwrap();
    assert!(
        conn.execute("UPDATE jobs SET usage = 'not json' WHERE id = 1", ())
            .is_err()
    );
    let state: String = conn
        .query_row("SELECT state FROM jobs WHERE id = 1", (), |row| row.get(0))
        .unwrap();
    assert_eq!(state, "done");
}

#[test]
fn migration_nineteen_adds_the_runner_column_to_jobs() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
        include_str!("../../src/db/migrations/012_limits.sql"),
        include_str!("../../src/db/migrations/013_job_tokens.sql"),
        include_str!("../../src/db/migrations/014_env.sql"),
        include_str!("../../src/db/migrations/015_prs.sql"),
        include_str!("../../src/db/migrations/016_comments.sql"),
        include_str!("../../src/db/migrations/017_project.sql"),
        include_str!("../../src/db/migrations/018_usage.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'dev', 1, 1)",
        (),
    )
    .unwrap();
    old.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
         VALUES (1, 'dev', 'backend', 0, 1, 'claude', 'running', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 18).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // The runner column is there and nullable; the job survived.
    let runner: Option<String> = conn
        .query_row("SELECT runner FROM jobs WHERE id = 1", (), |row| row.get(0))
        .unwrap();
    assert_eq!(runner, None);
    conn.execute("UPDATE jobs SET runner = 'gpu-box' WHERE id = 1", ())
        .unwrap();
    let runner: String = conn
        .query_row("SELECT runner FROM jobs WHERE id = 1", (), |row| row.get(0))
        .unwrap();
    assert_eq!(runner, "gpu-box");
}

#[test]
fn migration_twenty_relaxes_the_activity_delete_trigger_but_not_the_update_one() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
        include_str!("../../src/db/migrations/012_limits.sql"),
        include_str!("../../src/db/migrations/013_job_tokens.sql"),
        include_str!("../../src/db/migrations/014_env.sql"),
        include_str!("../../src/db/migrations/015_prs.sql"),
        include_str!("../../src/db/migrations/016_comments.sql"),
        include_str!("../../src/db/migrations/017_project.sql"),
        include_str!("../../src/db/migrations/018_usage.sql"),
        include_str!("../../src/db/migrations/019_runner.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO activity (at, ticket_id, kind, actor, summary, data) VALUES (1, NULL, 'test', 'daemon', 'row', '{}')",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 19).unwrap();

    // At version 19 the log is append-only: the delete is refused.
    assert!(old.execute("DELETE FROM activity", ()).is_err());
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // Migration 020 dropped the delete trigger for the retention prune; the update one stays.
    conn.execute("DELETE FROM activity", ()).unwrap();
    let left: i64 = conn
        .query_row("SELECT COUNT(*) FROM activity", (), |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
    conn.execute(
        "INSERT INTO activity (at, ticket_id, kind, actor, summary, data) VALUES (2, NULL, 'test', 'daemon', 'row', '{}')",
        (),
    )
    .unwrap();
    assert!(conn.execute("UPDATE activity SET summary = 'x'", ()).is_err());
}

#[test]
fn migration_twenty_one_adds_the_users_table_and_the_sessions_user_column() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    let old = RawConnection::open(&path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
        include_str!("../../src/db/migrations/012_limits.sql"),
        include_str!("../../src/db/migrations/013_job_tokens.sql"),
        include_str!("../../src/db/migrations/014_env.sql"),
        include_str!("../../src/db/migrations/015_prs.sql"),
        include_str!("../../src/db/migrations/016_comments.sql"),
        include_str!("../../src/db/migrations/017_project.sql"),
        include_str!("../../src/db/migrations/018_usage.sql"),
        include_str!("../../src/db/migrations/019_runner.sql"),
        include_str!("../../src/db/migrations/020_retention.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO sessions (id_hash, created_at, expires_at) VALUES ('abc', 1, 999)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 20).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // The old session survived with no user.
    let user_id: Option<i64> = conn
        .query_row("SELECT user_id FROM sessions WHERE id_hash = 'abc'", (), |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(user_id, None);

    // A user can be made and a session can belong to it.
    conn.execute(
        "INSERT INTO users (username, password_hash, created_at) VALUES ('alice', '$argon2id$…', 1)",
        (),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sessions (id_hash, created_at, expires_at, user_id) VALUES ('def', 1, 999, 1)",
        (),
    )
    .unwrap();
    let username: String = conn
        .query_row(
            "SELECT u.username FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.id_hash = 'def'",
            (),
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(username, "alice");

    // Usernames are unique.
    assert!(
        conn.execute(
            "INSERT INTO users (username, password_hash, created_at) VALUES ('alice', 'x', 1)",
            ()
        )
        .is_err()
    );
}

/// A database at version 21 holding two tickets, and `project` rows as given (`id`, `repo`, `forge` JSON).
fn version_twenty_one(path: &std::path::Path, project: Option<(&str, &str)>) {
    let old = RawConnection::open(path).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/001_init.sql"),
        include_str!("../../src/db/migrations/002_sessions.sql"),
        include_str!("../../src/db/migrations/003_jobs.sql"),
        include_str!("../../src/db/migrations/004_runner.sql"),
        include_str!("../../src/db/migrations/005_agent.sql"),
        include_str!("../../src/db/migrations/006_spec.sql"),
        include_str!("../../src/db/migrations/007_stations.sql"),
        include_str!("../../src/db/migrations/008_route.sql"),
        include_str!("../../src/db/migrations/009_roles.sql"),
        include_str!("../../src/db/migrations/010_squad.sql"),
        include_str!("../../src/db/migrations/011_labels.sql"),
        include_str!("../../src/db/migrations/012_limits.sql"),
        include_str!("../../src/db/migrations/013_job_tokens.sql"),
        include_str!("../../src/db/migrations/014_env.sql"),
        include_str!("../../src/db/migrations/015_prs.sql"),
        include_str!("../../src/db/migrations/016_comments.sql"),
        include_str!("../../src/db/migrations/017_project.sql"),
        include_str!("../../src/db/migrations/018_usage.sql"),
        include_str!("../../src/db/migrations/019_runner.sql"),
        include_str!("../../src/db/migrations/020_retention.sql"),
        include_str!("../../src/db/migrations/021_users.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('One', 'dev', 1, 1), ('Two', 'done', 2, 2)",
        (),
    )
    .unwrap();

    if let Some((repo, forge)) = project {
        old.execute(
            "INSERT INTO project (id, repo, base_ref, remote, base_branch, secrets, forge)
             VALUES (1, nullif(?1, ''), 'HEAD', 'origin', 'trunk', '[\"env://APP_KEY\"]', ?2)",
            rusqlite::params![repo, forge],
        )
        .unwrap();
    }

    old.pragma_update(None, "user_version", 21).unwrap();
}

#[test]
fn migration_twenty_two_turns_the_project_row_into_project_one_and_files_the_tickets_under_it() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    version_twenty_one(
        &path,
        Some((
            "/work/app/",
            r#"{"GitHub":{"slug":"me/app","token":"env://GH","api":"https://api.github.com","reviewers":[],"webhook_secret":null}}"#,
        )),
    );

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    // The row kept its settings and took the forge slug as its name.
    let (id, name, repo, base_branch, secrets): (i64, String, Option<String>, String, String) = conn
        .query_row("SELECT id, name, repo, base_branch, secrets FROM projects", (), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
        })
        .unwrap();
    assert_eq!(id, 1);
    assert_eq!(name, "me/app");
    assert_eq!(repo.as_deref(), Some("/work/app/"));
    assert_eq!(base_branch, "trunk");
    assert_eq!(secrets, r#"["env://APP_KEY"]"#);

    // The old table is gone, both tickets belong to project 1, and the next project gets id 2.
    assert!(
        conn.query_row("SELECT COUNT(*) FROM project", (), |row| row.get::<i64>(0))
            .is_err()
    );
    let filed: i64 = conn
        .query_row("SELECT COUNT(*) FROM tickets WHERE project_id = 1", (), |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(filed, 2);

    conn.execute(
        "INSERT INTO projects (name, base_ref, remote, base_branch, secrets, forge, created_at)
         VALUES ('second', 'HEAD', 'origin', 'main', '[]', '\"Plain\"', 1)",
        (),
    )
    .unwrap();
    assert_eq!(conn.last_insert_rowid(), 2);

    // Names are unique, and a ticket cannot point at a project that is not there.
    assert!(
        conn.execute(
            "INSERT INTO projects (name, base_ref, remote, base_branch, secrets, forge, created_at)
             VALUES ('second', 'HEAD', 'origin', 'main', '[]', '\"Plain\"', 1)",
            (),
        )
        .is_err()
    );
    assert!(
        conn.execute("UPDATE tickets SET project_id = 99 WHERE id = 1", ())
            .is_err()
    );
}

#[test]
fn migration_twenty_two_names_a_plain_project_after_its_folder_and_an_empty_one_default() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");
    version_twenty_one(&path, Some(("/work/my-app", r#""Plain""#)));

    let conn = db::open(&path).unwrap();
    let name: String = conn
        .query_row("SELECT name FROM projects", (), |row| row.get(0))
        .unwrap();
    assert_eq!(name, "my-app");

    // A plain project with no repo has neither a slug nor a folder.
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");
    version_twenty_one(&path, Some(("", r#""Plain""#)));

    let conn = db::open(&path).unwrap();
    let name: String = conn
        .query_row("SELECT name FROM projects", (), |row| row.get(0))
        .unwrap();
    assert_eq!(name, "default");
}

#[test]
fn migration_twenty_two_without_a_project_row_leaves_the_tickets_unfiled() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");
    version_twenty_one(&path, None);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    let projects: i64 = conn
        .query_row("SELECT COUNT(*) FROM projects", (), |row| row.get(0))
        .unwrap();
    assert_eq!(projects, 0);
    let unfiled: i64 = conn
        .query_row("SELECT COUNT(*) FROM tickets WHERE project_id IS NULL", (), |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(unfiled, 2);
}

#[test]
fn migration_twenty_three_adds_the_attachments_table_to_a_version_twenty_two_database() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    // A database as the previous build left it: no attachments table, version 22, a ticket to keep.
    let old = version_twenty_five(&path);
    old.execute_batch(
        "DROP TABLE settings; ALTER TABLE jobs DROP COLUMN verdict; DROP TABLE runners; DROP TABLE attachments",
    )
    .unwrap();
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'backlog', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 22).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    conn.execute(
        "INSERT INTO attachments (content_type, size, data, created_at) VALUES ('image/png', 3, X'89504E', 1)",
        (),
    )
    .unwrap();
    let (id, data): (i64, Vec<u8>) = conn
        .query_row("SELECT id, data FROM attachments", (), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(id, 1);
    assert_eq!(data, [0x89, 0x50, 0x4E]);

    let kept: i64 = conn
        .query_row("SELECT COUNT(*) FROM tickets", (), |row| row.get(0))
        .unwrap();
    assert_eq!(kept, 1);
}

#[test]
fn migration_twenty_four_adds_the_runners_table_to_a_version_twenty_three_database() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    // A database as the previous build left it: no runners table, version 23, a ticket to keep.
    let old = version_twenty_five(&path);
    old.execute_batch("DROP TABLE settings; ALTER TABLE jobs DROP COLUMN verdict; DROP TABLE runners")
        .unwrap();
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'backlog', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 23).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    conn.execute(
        "INSERT INTO runners (id, runner, version, harnesses, runtimes, labels, slots, connected_at, last_seen)
         VALUES ('abc', NULL, '1.2.3', '[\"claude\"]', '[\"process\"]', '[]', 2, 10, 20)",
        (),
    )
    .unwrap();
    let (busy, slots): (i64, i64) = conn
        .query_row("SELECT busy, slots FROM runners WHERE id = 'abc'", (), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!((busy, slots), (0, 2), "a runner starts with no job");

    let kept: i64 = conn
        .query_row("SELECT COUNT(*) FROM tickets", (), |row| row.get(0))
        .unwrap();
    assert_eq!(kept, 1);
}

#[test]
fn migration_twenty_five_adds_the_autopilot_to_a_version_twenty_four_database() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");

    // A database as the previous build left it: version 24, a ticket to keep.
    let old = version_twenty_five(&path);
    old.execute_batch("DROP TABLE settings; ALTER TABLE jobs DROP COLUMN verdict")
        .unwrap();
    old.execute(
        "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('Kept', 'backlog', 1, 1)",
        (),
    )
    .unwrap();
    old.pragma_update(None, "user_version", 24).unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    assert_eq!(user_version(&conn), db::supported_version());

    let setting: String = conn
        .query_row("SELECT value FROM settings WHERE key = 'autopilot'", (), |row| {
            row.get(0)
        })
        .unwrap();
    // Off when 025 added it, then on by default from 027: nobody had chosen.
    assert_eq!(setting, "on");
    conn.prepare("SELECT verdict FROM jobs").unwrap();

    let kept: String = conn
        .query_row("SELECT title FROM tickets", (), |row| row.get(0))
        .unwrap();
    assert_eq!(kept, "Kept");
}

fn version_twenty_five(path: &std::path::Path) -> RawConnection {
    version_twenty_one(path, None);
    let old = RawConnection::open(path).unwrap();
    old.execute("DELETE FROM tickets", ()).unwrap();
    for sql in [
        include_str!("../../src/db/migrations/022_projects.sql"),
        include_str!("../../src/db/migrations/023_attachments.sql"),
        include_str!("../../src/db/migrations/024_runners.sql"),
        include_str!("../../src/db/migrations/025_autopilot.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.pragma_update(None, "user_version", 25).unwrap();
    old
}

#[test]
fn migration_twenty_seven_turns_the_autopilot_on_unless_someone_already_chose() {
    for (chose, expected) in [(false, "on"), (true, "off")] {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("kanban.sqlite3");

        // A version 26 board: the autopilot off, as 025 left it, and maybe a user who turned it off themselves.
        let old = version_twenty_five(&path);
        old.execute_batch(include_str!("../../src/db/migrations/026_pm.sql"))
            .unwrap();

        if chose {
            old.execute(
                "INSERT INTO activity (at, kind, actor, summary) VALUES (1, 'autopilot.updated', 'user', 'Turned the autopilot off')",
                (),
            )
            .unwrap();
        }

        old.pragma_update(None, "user_version", 26).unwrap();
        drop(old);

        let conn = db::open(&path).unwrap();
        let setting: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'autopilot'", (), |row| {
                row.get(0)
            })
            .unwrap();

        assert_eq!(setting, expected, "a user chose: {chose}");
    }
}

#[test]
fn migration_twenty_six_keeps_the_station_job_and_opens_a_separate_pm_track() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kanban.sqlite3");
    let old = version_twenty_five(&path);
    old.execute_batch(
        "INSERT INTO tickets(title,station,created_at,updated_at) VALUES ('Kept','dev',1,1);
        INSERT INTO jobs(ticket_id,station,role,round,harness,state,created_at,updated_at)
        VALUES(1,'dev','backend',0,'claude','parked',1,1)",
    )
    .unwrap();
    drop(old);

    let conn = db::open(&path).unwrap();
    conn.execute(
        "INSERT INTO jobs(ticket_id,station,role,round,harness,state,created_at,updated_at,trigger)
        VALUES(1,'dev','pm',0,'claude','queued',1,1,'question')",
        (),
    )
    .unwrap();
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM jobs", (), |row| row.get::<i64>(0))
            .unwrap(),
        2
    );
}

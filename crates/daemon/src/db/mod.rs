//! Opens the SQLite database and brings its schema up to date.
//!
//! The file is private (0600 on Unix), runs in WAL mode with foreign keys on, and waits up to 5 s for a lock.
//! Migrations are tracked by `PRAGMA user_version`: migration `n` (1-based) leaves it at `n`. A database written by a
//! newer build is refused.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, TransactionBehavior};

/// How long a statement waits for another connection's lock.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The migrations in order; the schema version is the number of them applied.
const MIGRATIONS: [&str; 21] = [
    include_str!("migrations/001_init.sql"),
    include_str!("migrations/002_sessions.sql"),
    include_str!("migrations/003_jobs.sql"),
    include_str!("migrations/004_runner.sql"),
    include_str!("migrations/005_agent.sql"),
    include_str!("migrations/006_spec.sql"),
    include_str!("migrations/007_stations.sql"),
    include_str!("migrations/008_route.sql"),
    include_str!("migrations/009_roles.sql"),
    include_str!("migrations/010_squad.sql"),
    include_str!("migrations/011_labels.sql"),
    include_str!("migrations/012_limits.sql"),
    include_str!("migrations/013_job_tokens.sql"),
    include_str!("migrations/014_env.sql"),
    include_str!("migrations/015_prs.sql"),
    include_str!("migrations/016_comments.sql"),
    include_str!("migrations/017_project.sql"),
    include_str!("migrations/018_usage.sql"),
    include_str!("migrations/019_runner.sql"),
    include_str!("migrations/020_retention.sql"),
    include_str!("migrations/021_users.sql"),
];

/// Why the database could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("cannot create the database file: {0}")]
    Create(#[source] std::io::Error),

    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),

    #[error(
        "the database has schema version {found}, but this build only knows version {supported}; update the daemon"
    )]
    Newer { found: i64, supported: i64 },
}

/// Opens (creating when missing) the database at `path` and migrates it to the schema of this build.
pub fn open(path: &Path) -> Result<Connection, DbError> {
    create_private_file(path).map_err(DbError::Create)?;

    let mut conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
    // Migrations may rebuild a table (007 does); foreign keys are off while they run and on for the connection after.
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;

    migrate(&mut conn)?;

    conn.pragma_update(None, "foreign_keys", "ON")?;

    Ok(conn)
}

/// The schema version a database made by this build has.
pub fn supported_version() -> i64 {
    MIGRATIONS.len() as i64
}

/// Applies every migration the database has not seen yet, each in its own transaction.
fn migrate(conn: &mut Connection) -> Result<(), DbError> {
    for (index, sql) in MIGRATIONS.iter().enumerate() {
        let version = index as i64 + 1;

        // Immediate, and the version is read inside it: two daemons starting together run each migration once.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;

        if current > supported_version() {
            return Err(DbError::Newer {
                found: current,
                supported: supported_version(),
            });
        }

        if current >= version {
            continue;
        }

        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }

    Ok(())
}

/// Makes sure the file exists. A new file is private on Unix; SQLite gives its `-wal` and `-shm` files the same mode.
fn create_private_file(path: &Path) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    options.open(path).map(drop)
}

//! Opens the board's database and brings its schema up to date — a local SQLite file by default, or a remote libSQL
//! team database (`libsql://`, the "team databases" item of docs/backlog.md).
//!
//! The local file is private (0600 on Unix), runs in WAL mode with foreign keys on, and waits up to 5 s for a lock.
//! Migrations are tracked by `PRAGMA user_version`: migration `n` (1-based) leaves it at `n`. A database written by a
//! newer build is refused. Both backends share the same migrations and the same [`Connection`] API (see `conn`).

mod conn;
pub mod endpoint;
pub mod pg;

use std::path::{Path, PathBuf};
use std::time::Duration;

pub use conn::{
    Connection, DbParams, Error, OptionalExtension, Result, Row, Statement, Transaction, TransactionBehavior, Value,
};
pub use endpoint::Endpoint;

/// How long a statement waits for another connection's lock (local file).
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The migrations in order; the schema version is the number of them applied.
const MIGRATIONS: [&str; 28] = [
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
    include_str!("migrations/022_projects.sql"),
    include_str!("migrations/023_attachments.sql"),
    include_str!("migrations/024_runners.sql"),
    include_str!("migrations/025_autopilot.sql"),
    include_str!("migrations/026_pm.sql"),
    include_str!("migrations/027_autopilot_on.sql"),
    include_str!("migrations/028_ci_fix.sql"),
];

/// The PostgreSQL dialect of the migrations, applied by the same version counter (the `_schema` table instead
/// of `PRAGMA user_version`). PostgreSQL swaps a CHECK constraint instead of rebuilding a table (007, 009).
const PG_MIGRATIONS: [&str; 28] = [
    include_str!("migrations/pg/001_init.sql"),
    include_str!("migrations/pg/002_sessions.sql"),
    include_str!("migrations/pg/003_jobs.sql"),
    include_str!("migrations/pg/004_runner.sql"),
    include_str!("migrations/pg/005_agent.sql"),
    include_str!("migrations/pg/006_spec.sql"),
    include_str!("migrations/pg/007_stations.sql"),
    include_str!("migrations/pg/008_route.sql"),
    include_str!("migrations/pg/009_roles.sql"),
    include_str!("migrations/pg/010_squad.sql"),
    include_str!("migrations/pg/011_labels.sql"),
    include_str!("migrations/pg/012_limits.sql"),
    include_str!("migrations/pg/013_job_tokens.sql"),
    include_str!("migrations/pg/014_env.sql"),
    include_str!("migrations/pg/015_prs.sql"),
    include_str!("migrations/pg/016_comments.sql"),
    include_str!("migrations/pg/017_project.sql"),
    include_str!("migrations/pg/018_usage.sql"),
    include_str!("migrations/pg/019_runner.sql"),
    include_str!("migrations/pg/020_retention.sql"),
    include_str!("migrations/pg/021_users.sql"),
    include_str!("migrations/pg/022_projects.sql"),
    include_str!("migrations/pg/023_attachments.sql"),
    include_str!("migrations/pg/024_runners.sql"),
    include_str!("migrations/pg/025_autopilot.sql"),
    include_str!("migrations/pg/026_pm.sql"),
    include_str!("migrations/pg/027_autopilot_on.sql"),
    include_str!("migrations/pg/028_ci_fix.sql"),
];

/// Which database the board uses.
#[derive(Clone, PartialEq, Eq)]
pub enum Backend {
    /// The SQLite file in the data dir (the default).
    Local(PathBuf),
    /// A remote libSQL team database; the token goes in the `Authorization` header, never in the URL.
    Libsql { endpoint: Endpoint, token: Option<String> },
    /// A PostgreSQL team database; the password goes in the connection's password field, never in the URL.
    Postgres {
        endpoint: Endpoint,
        password: Option<String>,
    },
}

impl std::fmt::Debug for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Local(path) => f.debug_tuple("Local").field(path).finish(),
            // The token is a secret: it never appears in logs or the `Debug` output.
            Self::Libsql { endpoint, token } => f
                .debug_struct("Libsql")
                .field("endpoint", endpoint)
                .field("token", &token.as_ref().map(|_| "<set>"))
                .finish(),
            Self::Postgres { endpoint, password } => f
                .debug_struct("Postgres")
                .field("endpoint", endpoint)
                .field("password", &password.as_ref().map(|_| "<set>"))
                .finish(),
        }
    }
}

impl Backend {
    pub fn local(path: PathBuf) -> Self {
        Self::Local(path)
    }

    /// The location as shown to the user (never with credentials).
    pub fn describe(&self) -> String {
        match self {
            Self::Local(path) => path.display().to_string(),
            Self::Libsql { endpoint, .. } => format!("libSQL at {}", endpoint.display()),
            Self::Postgres { endpoint, .. } => format!("PostgreSQL at {}", endpoint.display()),
        }
    }

    /// The kind of backend, as `GET /api/data` reports it.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Local(_) => "local",
            Self::Libsql { .. } => "libsql",
            Self::Postgres { .. } => "postgres",
        }
    }
}

/// Why the database could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("cannot create the database file: {0}")]
    Create(#[source] std::io::Error),

    #[error("database error: {0}")]
    Sql(#[from] conn::Error),

    #[error("the team database URL is not valid: {0}")]
    Endpoint(String),

    #[error("the database task failed: {0}")]
    Task(#[from] tokio::task::JoinError),

    #[error(
        "the database has schema version {found}, but this build only knows version {supported}; update the daemon"
    )]
    Newer { found: i64, supported: i64 },
}

/// Opens (creating when missing) the local database at `path` and migrates it to the schema of this build.
pub fn open(path: &Path) -> std::result::Result<Connection, DbError> {
    create_private_file(path).map_err(DbError::Create)?;

    let conn = rusqlite::Connection::open(path).map_err(conn::Error::from)?;
    let conn = Connection::Local(conn);

    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update_and_check("journal_mode", "WAL", |row| row.get::<_, String>(0))?;
    // Migrations may rebuild a table (007 does); foreign keys are off while they run and on for the connection after.
    conn.pragma_update("foreign_keys", "OFF")?;
    conn.pragma_update("synchronous", "NORMAL")?;

    let mut conn = conn;
    migrate(&mut conn, &MIGRATIONS)?;

    conn.pragma_update("foreign_keys", "ON")?;

    Ok(conn)
}

/// Opens the backend's database and migrates it. Remote (libSQL) connections are made asynchronously, so this is
/// async; the returned [`Connection`] is driven synchronously by the store afterwards.
pub async fn open_backend(backend: &Backend) -> std::result::Result<Connection, DbError> {
    match backend {
        Backend::Local(path) => open(path),
        Backend::Libsql { endpoint, token } => {
            // The remote driver is async and the store drives the connection synchronously, so the open runs
            // on a blocking thread, where `block_on` is allowed — not on a runtime worker, where it panics.
            let endpoint = endpoint.clone();
            let token = token.clone();
            tokio::task::spawn_blocking(move || open_libsql(&endpoint, &token))
                .await
                .map_err(DbError::Task)?
        }
        Backend::Postgres { endpoint, password } => {
            let endpoint = endpoint.clone();
            let password = password.clone();
            tokio::task::spawn_blocking(move || open_postgres(&endpoint, password.as_deref()))
                .await
                .map_err(DbError::Task)?
        }
    }
}

/// Opens and migrates the PostgreSQL team database. Runs on a blocking thread (see [`open_backend`]).
fn open_postgres(endpoint: &Endpoint, password: Option<&str>) -> std::result::Result<Connection, DbError> {
    let conn = pg::connect_blocking(endpoint, password)?;
    let mut conn = Connection::Postgres(conn);

    // The schema version lives in this table (PostgreSQL has no `user_version` pragma).
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS _schema (id INTEGER PRIMARY KEY CHECK (id = 1), version BIGINT NOT NULL);\n\
         INSERT INTO _schema (id, version) VALUES (1, 0) ON CONFLICT (id) DO NOTHING;",
    )?;
    migrate(&mut conn, &PG_MIGRATIONS)?;

    Ok(conn)
}

/// Opens and migrates the remote libSQL team database. Runs on a blocking thread (see [`open_backend`]).
fn open_libsql(endpoint: &Endpoint, token: &Option<String>) -> std::result::Result<Connection, DbError> {
    let database = conn::block_on(
        libsql::Builder::new_remote(endpoint.url().to_owned(), token.clone().unwrap_or_default()).build(),
    )
    .map_err(conn::Error::Remote)?;
    let mut conn = Connection::Remote(database.connect().map_err(conn::Error::Remote)?);

    // The server manages its own journal and lock; foreign keys and the schema version are plain PRAGMAs.
    let _ = conn.execute("PRAGMA foreign_keys = ON", ());
    migrate(&mut conn, &MIGRATIONS)?;

    Ok(conn)
}

/// The schema version a database made by this build has.
pub fn supported_version() -> i64 {
    MIGRATIONS.len() as i64
}

/// Applies every migration the database has not seen yet, each in its own transaction. `migrations` is the
/// backend's dialect of the same numbered migrations.
fn migrate(conn: &mut Connection, migrations: &[&str]) -> std::result::Result<(), DbError> {
    for (index, sql) in migrations.iter().enumerate() {
        let version = index as i64 + 1;

        // Immediate, and the version is read inside it: two daemons starting together run each migration once.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: i64 = tx.pragma_query_value("user_version", |row| row.get(0))?;

        if current > supported_version() {
            return Err(DbError::Newer {
                found: current,
                supported: supported_version(),
            });
        }

        if current >= version {
            tx.commit()?;
            continue;
        }

        tx.execute_batch(sql)?;
        tx.pragma_update("user_version", version)?;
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

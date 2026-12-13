//! Starts the daemon: the data folder, the token, the database, the listener and the graceful shutdown.

use std::path::Path;

use tokio::net::TcpListener;

use crate::config::{Config, ConfigError};
use crate::db::DbError;
use crate::events::{EventHub, Shutdown};
use crate::state::AppState;
use crate::store::{Store, StoreError};
use crate::token::{self, TokenError};

/// The database file's name inside the data dir.
pub const DATABASE_FILE: &str = "kanban.sqlite3";

/// Why the daemon could not start or stopped with an error.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error(transparent)]
    Config(#[from] ConfigError),

    #[error("cannot create the data folder {}: {source}", path.display())]
    DataDir {
        path: std::path::PathBuf,
        source: std::io::Error,
    },

    #[error("the data folder {} {problem}; fix it with `chmod 700 {}` (and `chown` to your user)", path.display(), path.display())]
    UnsafeDataDir {
        path: std::path::PathBuf,
        problem: &'static str,
    },

    #[error(transparent)]
    Token(#[from] TokenError),

    #[error(transparent)]
    Database(#[from] DbError),

    #[error("the forge token cannot be resolved: {0}")]
    ForgeToken(String),

    #[error("the MCP stdio server failed: {0}")]
    Mcp(String),

    #[error(transparent)]
    Store(#[from] StoreError),

    #[error("cannot listen on {addr}: {source}")]
    Bind {
        addr: std::net::SocketAddr,
        source: std::io::Error,
    },

    #[error("the server stopped: {0}")]
    Io(#[from] std::io::Error),

    #[error("{0}")]
    User(String),
}

/// Runs the daemon until Ctrl-C or SIGTERM.
pub async fn serve(config: Config) -> Result<(), ServeError> {
    config.require_loopback()?;

    prepare_data_dir(&config.data_dir)?;
    let token = token::resolve(&config.data_dir, config.token.as_deref())?;
    let store = Store::open_backend(
        &config.database,
        EventHub::new(),
        config.squad.clone(),
        config.project.clone(),
    )
    .await?;

    // The database is the source of truth for the projects (migrations 017 and 022): the first was seeded from the
    // config file while the database was fresh, so read them back and run with what it holds.
    let projects = store.projects().await?;

    // No runner is connected yet, so a job that was running when the daemon last stopped has nobody to finish it.
    let abandoned = store.fail_running_jobs("the daemon restarted".to_owned()).await?;
    if !abandoned.is_empty() {
        tracing::warn!(
            "failed {} job(s) that were running when the daemon stopped",
            abandoned.len()
        );
    }

    let listener = TcpListener::bind(config.listen)
        .await
        .map_err(|source| ServeError::Bind {
            addr: config.listen,
            source,
        })?;
    tracing::info!("listening on http://{}", listener.local_addr()?);

    // An API forge needs its token; resolve the reference once now, so a typo fails the start instead of the
    // first approval (the adapters re-resolve per call). Every project with an API forge is checked.
    for forge in projects.iter().filter_map(|project| project.forge.api()) {
        crate::secrets::resolve(&forge.token, &|name| std::env::var(name).ok()).map_err(ServeError::ForgeToken)?;
    }

    let shutdown = Shutdown::new();
    let state = AppState::new(store, token, config.listen, shutdown.clone())
        .with_projects(projects.clone())
        .with_config_file(config.config_file.clone())
        .with_data_dir(config.data_dir.clone())
        .with_database(config.database.clone());

    // Prune the activity log past the stored retention — at start and then hourly (Settings → Data).
    let pruner = crate::retention::spawn_pruner(state.clone());

    // Prune the rows of runners nobody has touched, and tell the open boards when the connected runners changed
    // on another daemon that shares the database.
    let presence = crate::presence::spawn_presence(state.clone());

    let autopilot = crate::autopilot::spawn_autopilot(state.clone());

    // Watch open PRs on an API forge until the daemon stops — by webhook when the forge can reach the daemon, and
    // every 10 s regardless, since a webhook may be lost or the secret unconfigured.
    let poller = if crate::forge::flow::has_api_forge(&state) {
        let mut hooked: Vec<&str> = projects
            .iter()
            .filter(|project| project.forge.api().is_some_and(|forge| forge.webhook_secret.is_some()))
            .map(|project| project.forge.name())
            .collect();

        hooked.sort_unstable();
        hooked.dedup();

        if hooked.is_empty() {
            tracing::info!("no `project.webhook_secret` configured; polling the forge for PR approvals every 10 s");
        } else {
            for forge_name in hooked {
                tracing::info!(
                    "webhooks: POST /webhooks/{forge_name}; polling the forge for PR approvals every 10 s as well"
                );
            }
        }

        Some(crate::forge::flow::spawn_poller(state.clone()))
    } else {
        None
    };

    axum::serve(listener, crate::app(state))
        .with_graceful_shutdown(async move {
            wait_for_signal().await;
            tracing::info!("shutting down");

            // Open event streams would otherwise keep the shutdown waiting.
            shutdown.trigger();
        })
        .await?;

    pruner.abort();
    autopilot.abort();
    presence.abort();

    if let Some(poller) = poller {
        poller.abort();
    }

    Ok(())
}

/// Prints the token for the `token` command, making it when there is none.
pub fn print_token(config: &Config) -> Result<(), ServeError> {
    prepare_data_dir(&config.data_dir)?;
    println!("{}", token::resolve(&config.data_dir, config.token.as_deref())?);

    Ok(())
}

/// `user add`: creates a board user in the data dir's database. The password is read from standard input, one
/// line, so it never sits in the process's arguments or the shell history.
pub async fn user_add(config: &Config, username: &str) -> Result<(), ServeError> {
    prepare_data_dir(&config.data_dir)?;

    let mut password = String::new();
    std::io::stdin().read_line(&mut password).map_err(ServeError::Io)?;
    let password = password.trim_end_matches(['\r', '\n']);

    if password.is_empty() {
        return Err(ServeError::User("the password is empty".to_owned()));
    }

    let store = open_store(config).await?;
    let user = store.create_user(username, password).await?;
    println!("added #{} `{}`", user.id, user.username);

    Ok(())
}

/// `user list`: prints the board's users, one per line, oldest first.
pub async fn user_list(config: &Config) -> Result<(), ServeError> {
    prepare_data_dir(&config.data_dir)?;

    for user in open_store(config).await?.users().await? {
        println!("#{}\t{}", user.id, user.username);
    }

    Ok(())
}

/// Opens the data dir's database (migrating it), seeded from the config file when fresh — the same store the
/// daemon and the `mcp` command open.
async fn open_store(config: &Config) -> Result<Store, ServeError> {
    Ok(Store::open_backend(
        &config.database,
        EventHub::new(),
        config.squad.clone(),
        config.project.clone(),
    )
    .await?)
}

/// Runs the MCP server over stdio (the `mcp` command): opens the same database the daemon uses and serves the
/// board's tools to the spawning client over stdin/stdout. No HTTP, so no token or host check — the caller is a
/// local process of the same user, and the scope is always master. Jobs a running daemon has in flight are left
/// alone: this process shares the database but owns no runner, so it must not fail them.
pub async fn serve_mcp_stdio(config: Config) -> Result<(), ServeError> {
    prepare_data_dir(&config.data_dir)?;
    let token = token::resolve(&config.data_dir, config.token.as_deref())?;
    let store = Store::open_backend(
        &config.database,
        EventHub::new(),
        config.squad.clone(),
        config.project.clone(),
    )
    .await?;
    let projects = store.projects().await?;

    let state = AppState::new(store, token, config.listen, Shutdown::new())
        .with_projects(projects)
        .with_config_file(config.config_file.clone())
        .with_data_dir(config.data_dir.clone())
        .with_database(config.database.clone());

    crate::mcp::serve_stdio(state).await.map_err(ServeError::Mcp)
}

/// Creates the data folder; on Unix a folder made here is private (0700), and one that was already there must be
/// owned by this user and not writable by the group or others. Windows relies on the profile folder's access list.
fn prepare_data_dir(path: &Path) -> Result<(), ServeError> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }

    builder.create(path).map_err(|source| ServeError::DataDir {
        path: path.to_owned(),
        source,
    })?;

    #[cfg(unix)]
    check_data_dir(path)?;

    Ok(())
}

#[cfg(unix)]
fn check_data_dir(path: &Path) -> Result<(), ServeError> {
    use std::os::unix::fs::MetadataExt;

    let unsafe_dir = |problem| ServeError::UnsafeDataDir {
        path: path.to_owned(),
        problem,
    };

    let meta = std::fs::metadata(path).map_err(|source| ServeError::DataDir {
        path: path.to_owned(),
        source,
    })?;

    if meta.uid() != nix::unistd::getuid().as_raw() {
        return Err(unsafe_dir("is not owned by the user running the daemon"));
    }

    if meta.mode() & 0o022 != 0 {
        return Err(unsafe_dir("can be written to by other users"));
    }

    Ok(())
}

/// Completes on Ctrl-C, or on SIGTERM on Unix.
async fn wait_for_signal() {
    let ctrl_c = async {
        if tokio::signal::ctrl_c().await.is_err() {
            // Without a handler this signal never arrives; do not shut down because of it.
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};

        match signal(SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

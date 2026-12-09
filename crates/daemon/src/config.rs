//! The daemon's settings: defaults, then the TOML file, then environment variables, then flags.
//!
//! The file is `--config`, else `HARNESS_KANBAN_CONFIG`, else `<data dir>/config.toml`; only the default file may be
//! missing. To find that default the data dir comes from the flag, the environment or the platform default (the file's
//! own `data_dir` cannot move the file that holds it). An empty environment variable counts as unset.

use std::net::SocketAddr;
use std::path::PathBuf;

use serde::Deserialize;

use crate::cli::Flags;
use crate::db::{Backend, Endpoint};
use crate::project::{Project, ProjectError, ProjectPayload};
use crate::server::DATABASE_FILE;
use crate::squad::{Squad, SquadError, SquadFile};

pub const ENV_CONFIG: &str = "HARNESS_KANBAN_CONFIG";
pub const ENV_LISTEN: &str = "HARNESS_KANBAN_LISTEN";
pub const ENV_DATA_DIR: &str = "HARNESS_KANBAN_DATA_DIR";
pub const ENV_TOKEN: &str = "HARNESS_KANBAN_TOKEN";
pub const ENV_DATABASE_URL: &str = "HARNESS_KANBAN_DATABASE_URL";
pub const ENV_DATABASE_TOKEN: &str = "HARNESS_KANBAN_DATABASE_TOKEN";

pub const DEFAULT_LISTEN: &str = "127.0.0.1:4327";

/// The folder inside the platform's per-machine data folder.
const APP_FOLDER: &str = "harness-useful-kanban";

/// The default config file's name inside the data dir.
const CONFIG_FILE: &str = "config.toml";

/// What the config file may hold.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    listen: Option<String>,
    data_dir: Option<PathBuf>,
    squad: Option<SquadFile>,
    project: Option<ProjectPayload>,
    database: Option<DatabaseFile>,
}

/// The config file's `[database]` table: a remote team database instead of the local SQLite file. The token in the
/// file is a secret reference (`env://NAME`), never a literal — the environment variable of the same name may hold
/// the literal.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct DatabaseFile {
    url: Option<String>,
    token: Option<String>,
}

/// The settings the daemon runs with.
#[derive(Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub data_dir: PathBuf,
    /// The squad the config file's `[squad]` tables resolve to; imported into the database when it has none, and
    /// re-importable with `POST /api/squad/import`. The database is the source of truth from then on.
    pub squad: Squad,
    /// The repository jobs work in; imported into the database when it has none, and re-importable with
    /// `POST /api/project/import`. The database is the source of truth from then on.
    pub project: Project,
    /// The token `HARNESS_KANBAN_TOKEN` sets, if any. It is a secret: see the `Debug` impl.
    pub token: Option<String>,
    /// Which database the board uses: the local SQLite file in the data dir, or a remote libSQL team database
    /// (`[database] url` / `HARNESS_KANBAN_DATABASE_URL`). The token never appears in the `Debug` impl.
    pub database: Backend,
    /// The config file that was read, when there is one; `POST /api/squad/import` and `POST /api/project/import`
    /// re-read it.
    pub config_file: Option<PathBuf>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("listen", &self.listen)
            .field("data_dir", &self.data_dir)
            .field("squad", &self.squad)
            .field("project", &self.project)
            .field("token", &self.token.as_ref().map(|_| "<set>"))
            .field("database", &self.database.describe())
            .field("config_file", &self.config_file)
            .finish()
    }
}

/// Why the settings could not be read.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read the config file {}: {source}", path.display())]
    Read { path: PathBuf, source: std::io::Error },

    #[error("invalid config file {}: {source}", path.display())]
    Parse { path: PathBuf, source: toml::de::Error },

    #[error("invalid squad in the config file: {0}")]
    Squad(#[from] SquadError),

    #[error("invalid project in the config file: {0}")]
    Project(#[from] ProjectError),

    #[error("`{0}` is not a listen address; use IP:PORT, for example 127.0.0.1:4327")]
    InvalidListen(String),

    #[error("cannot find a data folder; set --data-dir or HARNESS_KANBAN_DATA_DIR")]
    NoDataDir,

    #[error("refusing to listen on {0}: only loopback addresses are allowed until TLS is supported")]
    NonLoopback(SocketAddr),

    #[error("the team database cannot be used: {0}")]
    Database(String),
}

impl Config {
    /// Resolves the settings from the flags, the environment (`env` returns a variable's value) and the file.
    pub fn resolve(flags: &Flags, env: &dyn Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let var = |name: &str| env(name).filter(|value| !value.is_empty());

        let chosen_data_dir = flags.data_dir.clone().or_else(|| var(ENV_DATA_DIR).map(PathBuf::from));
        let early_data_dir = chosen_data_dir.clone().or_else(default_data_dir);

        let explicit_file = flags.config.clone().or_else(|| var(ENV_CONFIG).map(PathBuf::from));
        let file_path = explicit_file
            .clone()
            .or_else(|| early_data_dir.clone().map(|dir| dir.join(CONFIG_FILE)));
        let (file, config_file) = match &file_path {
            Some(path) => {
                let file = read_file(path, explicit_file.is_some())?;
                let exists = path.try_exists().unwrap_or(false);

                (file, exists.then(|| path.clone()))
            }
            None => (FileConfig::default(), None),
        };

        let listen_text = flags
            .listen
            .clone()
            .or_else(|| var(ENV_LISTEN))
            .or(file.listen)
            .unwrap_or_else(|| DEFAULT_LISTEN.to_owned());
        let listen = listen_text
            .parse()
            .map_err(|_| ConfigError::InvalidListen(listen_text))?;

        let data_dir = chosen_data_dir
            .or(file.data_dir)
            .or_else(default_data_dir)
            .ok_or(ConfigError::NoDataDir)?;

        let squad = file.squad.unwrap_or_default().resolve()?;
        let project = file.project.unwrap_or_default().resolve()?;

        let database = resolve_database(var(ENV_DATABASE_URL), file.database, &data_dir, &var)?;

        Ok(Self {
            listen,
            data_dir,
            squad,
            project,
            token: var(ENV_TOKEN),
            database,
            config_file,
        })
    }

    /// Fails for an address that is not loopback: the token travels in clear text, so until TLS is supported the
    /// daemon is for this machine only.
    pub fn require_loopback(&self) -> Result<(), ConfigError> {
        if self.listen.ip().is_loopback() {
            Ok(())
        } else {
            Err(ConfigError::NonLoopback(self.listen))
        }
    }
}

/// `<per-machine data folder>/harness-useful-kanban`; the folder is `%LOCALAPPDATA%` on Windows, not the roaming one,
/// because a SQLite database does not belong in a roaming profile.
fn default_data_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| dir.join(APP_FOLDER))
}

/// The board's database: a libSQL team database when a URL is set (the environment wins over the file), else the
/// SQLite file in the data dir. The URL is validated here, so a typo fails the start with the reason; the token is
/// a secret — from the environment as a literal, from the file only as an `env://NAME` reference.
fn resolve_database(
    env_url: Option<String>,
    file: Option<DatabaseFile>,
    data_dir: &std::path::Path,
    var: &dyn Fn(&str) -> Option<String>,
) -> Result<Backend, ConfigError> {
    let Some(url) = env_url.or_else(|| file.as_ref().and_then(|db| db.url.clone())) else {
        return Ok(Backend::Local(data_dir.join(DATABASE_FILE)));
    };

    let endpoint = Endpoint::parse(&url).map_err(|error| ConfigError::Database(error.to_string()))?;

    // The environment variable holds the literal secret; the file may only reference one (`env://NAME`).
    let secret = match var(ENV_DATABASE_TOKEN) {
        Some(literal) => Some(literal),
        None => file
            .and_then(|db| db.token)
            .map(|reference| crate::secrets::resolve(&reference, var).map_err(ConfigError::Database))
            .transpose()?,
    };

    match endpoint.scheme() {
        // The secret is the libSQL token / the PostgreSQL password.
        crate::db::endpoint::Scheme::Postgres => Ok(Backend::Postgres {
            endpoint,
            password: secret,
        }),
        _ => Ok(Backend::Libsql {
            endpoint,
            token: secret,
        }),
    }
}

/// Parses the `[squad]` tables of a TOML text, as the config file holds them — the TOML import behind
/// `POST /api/squad/import`.
pub fn squad_from_toml(text: &str) -> Result<Squad, ConfigError> {
    let file: FileConfig = toml::from_str(text).map_err(|source| ConfigError::Parse {
        path: PathBuf::from("<imported TOML>"),
        source,
    })?;

    Ok(file.squad.unwrap_or_default().resolve()?)
}

/// Parses the `[project]` table of a TOML text, unresolved — the TOML import behind `POST /api/project/import`.
/// The store resolves (validates) it when it replaces the project.
pub fn project_payload_from_toml(text: &str) -> Result<ProjectPayload, ConfigError> {
    let file: FileConfig = toml::from_str(text).map_err(|source| ConfigError::Parse {
        path: PathBuf::from("<imported TOML>"),
        source,
    })?;

    Ok(file.project.unwrap_or_default())
}

fn read_file(path: &std::path::Path, must_exist: bool) -> Result<FileConfig, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !must_exist => return Ok(FileConfig::default()),
        Err(source) => {
            return Err(ConfigError::Read {
                path: path.to_owned(),
                source,
            });
        }
    };

    toml::from_str(&text).map_err(|source| ConfigError::Parse {
        path: path.to_owned(),
        source,
    })
}

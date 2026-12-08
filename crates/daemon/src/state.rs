//! What every request handler can reach.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use crate::auth::Auth;
use crate::events::Shutdown;
use crate::forge::{self, Forge};
use crate::project::Project;
use crate::runner::HELLO_TIMEOUT;
use crate::store::Store;

#[derive(Debug, Clone)]
pub struct AppState {
    pub store: Store,
    pub auth: Arc<Auth>,
    pub shutdown: Shutdown,
    /// The repository a runner works in; none until [`AppState::with_project`] sets one.
    pub project: Arc<Project>,
    /// The forge an approved ticket goes through (design 10), built from the project.
    pub forge: Arc<dyn Forge>,
    /// The folder the database, the token file and the config file live in; `GET /api/data` shows it.
    pub data_dir: PathBuf,
    /// One merge at a time: the plain-git forge holds this while it merges and pushes.
    pub forge_lock: Arc<Mutex<()>>,
    /// How long a runner connection may take to say `hello`.
    pub hello_timeout: Duration,
    /// The config file the daemon was started with, when there is one; `POST /api/squad/import` re-reads it.
    pub config_file: Option<PathBuf>,
}

impl AppState {
    /// `listen` is the address the daemon is bound to: its host is accepted in the `Host` header.
    pub fn new(store: Store, token: String, listen: SocketAddr, shutdown: Shutdown) -> Self {
        let project = Project::default();

        Self {
            store,
            auth: Arc::new(Auth::new(token, listen)),
            shutdown,
            forge: forge::build(&project, Arc::new(|name| std::env::var(name).ok())),
            project: Arc::new(project),
            data_dir: PathBuf::new(),
            forge_lock: Arc::new(Mutex::new(())),
            hello_timeout: HELLO_TIMEOUT,
            config_file: None,
        }
    }

    /// The same state with the project a runner's jobs work in; the forge is rebuilt from it (the token reference
    /// resolves against the daemon's own environment).
    pub fn with_project(mut self, project: Project) -> Self {
        self.forge = forge::build(&project, Arc::new(|name| std::env::var(name).ok()));
        self.project = Arc::new(project);

        self
    }

    /// The same state with a specific forge (tests build one against a mock API).
    pub fn with_forge(mut self, forge: Arc<dyn Forge>) -> Self {
        self.forge = forge;

        self
    }

    /// The same state with the config file the daemon was started with.
    pub fn with_config_file(mut self, config_file: Option<PathBuf>) -> Self {
        self.config_file = config_file;

        self
    }

    /// The same state with the data folder the daemon was started with.
    pub fn with_data_dir(mut self, data_dir: PathBuf) -> Self {
        self.data_dir = data_dir;

        self
    }
}

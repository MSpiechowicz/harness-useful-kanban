//! What every request handler can reach.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::sync::Mutex;

use crate::auth::Auth;
use crate::db::Backend;
use crate::events::Shutdown;
use crate::forge::{self, Forge};
use crate::project::{Project, ProjectPayload};
use crate::runner::HELLO_TIMEOUT;
use crate::store::{Actor, Store, StoreError};

#[derive(Debug, Clone)]
pub struct AppState {
    pub store: Store,
    pub auth: Arc<Auth>,
    pub shutdown: Shutdown,
    /// The repository a runner works in, as the daemon runs with it. Lives in the database (migration 017); this
    /// is the running copy, swapped by [`AppState::set_project`] when the project changes.
    project: Arc<RwLock<Project>>,
    /// The forge an approved ticket goes through (design 10), built from the project; rebuilt with it.
    forge: Arc<RwLock<Arc<dyn Forge>>>,
    /// One project change at a time: the database write and the running copy swap under this lock, so the two
    /// never disagree after a `PUT /api/project`.
    project_lock: Arc<Mutex<()>>,
    /// The folder the database, the token file and the config file live in; `GET /api/data` shows it.
    pub data_dir: PathBuf,
    /// One merge at a time: the plain-git forge holds this while it merges and pushes.
    pub forge_lock: Arc<Mutex<()>>,
    /// How long a runner connection may take to say `hello`.
    pub hello_timeout: Duration,
    /// The config file the daemon was started with, when there is one; `POST /api/squad/import` and
    /// `POST /api/project/import` re-read it.
    pub config_file: Option<PathBuf>,
    /// Which database the board uses (the local file, or a remote libSQL team database); `GET /api/data` shows it.
    pub database: Backend,
}

impl AppState {
    /// `listen` is the address the daemon is bound to: its host is accepted in the `Host` header.
    pub fn new(store: Store, token: String, listen: SocketAddr, shutdown: Shutdown) -> Self {
        let project = Project::default();

        Self {
            store,
            auth: Arc::new(Auth::new(token, listen)),
            shutdown,
            forge: Arc::new(RwLock::new(forge::build(
                &project,
                Arc::new(|name| std::env::var(name).ok()),
            ))),
            project: Arc::new(RwLock::new(project)),
            project_lock: Arc::new(Mutex::new(())),
            data_dir: PathBuf::new(),
            forge_lock: Arc::new(Mutex::new(())),
            hello_timeout: HELLO_TIMEOUT,
            config_file: None,
            database: Backend::Local(PathBuf::new()),
        }
    }

    /// The project the daemon runs with: the repository, the merge target, the secret references and the forge.
    pub fn project(&self) -> Project {
        self.project.read().expect("the project lock is never poisoned").clone()
    }

    /// The forge built from the running project.
    pub fn forge(&self) -> Arc<dyn Forge> {
        self.forge.read().expect("the forge lock is never poisoned").clone()
    }

    /// Swaps in a new project and rebuilds the forge from it (the token reference resolves against the daemon's own
    /// environment).
    pub fn set_project(&self, project: Project) {
        let forge = forge::build(&project, Arc::new(|name| std::env::var(name).ok()));

        *self.project.write().expect("the project lock is never poisoned") = project;
        *self.forge.write().expect("the forge lock is never poisoned") = forge;
    }

    /// Replaces the project in the database (logged as `actor`'s doing, `project.updated`) and swaps the running
    /// copy and the forge, under one lock so a concurrent change cannot leave the two disagreeing. An invalid
    /// payload is a conflict and changes nothing.
    pub async fn replace_project(&self, actor: Actor, payload: ProjectPayload) -> Result<Project, StoreError> {
        let _guard = self.project_lock.lock().await;
        let project = self.store.replace_project(actor, payload).await?;

        self.set_project(project.clone());

        Ok(project)
    }

    /// The same state with the project a runner's jobs work in; the forge is rebuilt from it (the token reference
    /// resolves against the daemon's own environment).
    pub fn with_project(self, project: Project) -> Self {
        self.set_project(project);

        self
    }

    /// The same state with a specific forge (tests build one against a mock API).
    pub fn with_forge(self, forge: Arc<dyn Forge>) -> Self {
        *self.forge.write().expect("the forge lock is never poisoned") = forge;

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

    /// The same state with the database backend the daemon was started with.
    pub fn with_database(mut self, database: Backend) -> Self {
        self.database = database;

        self
    }
}

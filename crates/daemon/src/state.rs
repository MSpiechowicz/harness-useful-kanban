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
use crate::model::now_millis;
use crate::project::{Project, ProjectPayload};
use crate::runner::{HELLO_TIMEOUT, RUNNER_HEARTBEAT, RUNNER_STALE};
use crate::store::{Actor, Store, StoreError};

/// A project as the daemon runs with it: the project and the forge built from it.
#[derive(Debug, Clone)]
struct Running {
    project: Project,
    forge: Arc<dyn Forge>,
}

impl Running {
    /// The token reference of an API forge resolves against the daemon's own environment.
    fn new(project: Project) -> Self {
        let forge = forge::build(&project, Arc::new(|name| std::env::var(name).ok()));

        Self { project, forge }
    }
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub store: Store,
    pub auth: Arc<Auth>,
    pub shutdown: Shutdown,
    /// The projects the daemon runs with, by id, each with the forge built from it (design 10). They live in the
    /// database (migrations 017 and 022); this is the running copy, swapped when a project changes. The first is the
    /// default project; a bare daemon has one placeholder with id 0 until it is told otherwise.
    projects: Arc<RwLock<Vec<Running>>>,
    /// One project change at a time: the database write and the running copy swap under this lock, so the two
    /// never disagree after a `PUT /api/projects/{id}`.
    project_lock: Arc<Mutex<()>>,
    /// The folder the database, the token file and the config file live in; `GET /api/data` shows it.
    pub data_dir: PathBuf,
    /// One merge at a time: the plain-git forge holds this while it merges and pushes.
    pub forge_lock: Arc<Mutex<()>>,
    /// How long a runner connection may take to say `hello`.
    pub hello_timeout: Duration,
    /// How often a connected runner's row is touched, and the presence task prunes and compares the live runners.
    pub runner_heartbeat: Duration,
    /// How often to catch up with activity on other daemons.
    pub autopilot_interval: Duration,
    /// How long a runner's row may go untouched before it no longer counts as connected: a daemon that crashed left it.
    pub runner_stale: Duration,
    /// The config file the daemon was started with, when there is one; `POST /api/squad/import` and
    /// `POST /api/project/import` re-read it.
    pub config_file: Option<PathBuf>,
    /// Which database the board uses (the local file, or a remote libSQL team database); `GET /api/data` shows it.
    pub database: Backend,
}

impl AppState {
    /// `listen` is the address the daemon is bound to: its host is accepted in the `Host` header.
    pub fn new(store: Store, token: String, listen: SocketAddr, shutdown: Shutdown) -> Self {
        Self {
            store,
            auth: Arc::new(Auth::new(token, listen)),
            shutdown,
            projects: Arc::new(RwLock::new(vec![Running::new(Project::default())])),
            project_lock: Arc::new(Mutex::new(())),
            data_dir: PathBuf::new(),
            forge_lock: Arc::new(Mutex::new(())),
            hello_timeout: HELLO_TIMEOUT,
            runner_heartbeat: RUNNER_HEARTBEAT,
            autopilot_interval: Duration::from_secs(10),
            runner_stale: RUNNER_STALE,
            config_file: None,
            database: Backend::Local(PathBuf::new()),
        }
    }

    /// The time (unix milliseconds) before which a runner's row is stale: one not touched since then is not connected.
    pub fn runners_stale_before(&self) -> i64 {
        let stale = i64::try_from(self.runner_stale.as_millis()).unwrap_or(i64::MAX);

        now_millis().saturating_sub(stale)
    }

    fn running(&self) -> std::sync::RwLockReadGuard<'_, Vec<Running>> {
        self.projects.read().expect("the project lock is never poisoned")
    }

    /// The default project (the lowest id): the repository, the merge target, the secret references and the forge.
    pub fn project(&self) -> Project {
        self.running()
            .first()
            .map(|running| running.project.clone())
            .unwrap_or_default()
    }

    /// The forge built from the default project.
    pub fn forge(&self) -> Arc<dyn Forge> {
        self.running()
            .first()
            .map(|running| running.forge.clone())
            .expect("the daemon always runs with a project")
    }

    /// Every project the daemon runs with, by id.
    pub fn projects(&self) -> Vec<Project> {
        self.running().iter().map(|running| running.project.clone()).collect()
    }

    /// The project with this id.
    pub fn project_by_id(&self, id: i64) -> Option<Project> {
        self.running()
            .iter()
            .find(|running| running.project.id == id)
            .map(|running| running.project.clone())
    }

    /// The forge of every project, by id: a webhook is checked against each.
    pub fn forges(&self) -> Vec<Arc<dyn Forge>> {
        self.running().iter().map(|running| running.forge.clone()).collect()
    }

    /// The forge of the project with this id.
    pub fn forge_for(&self, project_id: i64) -> Option<Arc<dyn Forge>> {
        self.running()
            .iter()
            .find(|running| running.project.id == project_id)
            .map(|running| running.forge.clone())
    }

    /// The project a ticket belongs to, with its forge: the ticket's own project, or the default one when the ticket
    /// has none (it was made before the board had a project). A missing ticket is [`StoreError::NotFound`].
    pub async fn project_of_ticket(&self, ticket_id: i64) -> Result<(Project, Arc<dyn Forge>), StoreError> {
        let ticket = self.store.ticket(ticket_id).await?;
        let running = self.running();

        let own = ticket
            .summary
            .project
            .and_then(|id| running.iter().find(|running| running.project.id == id));
        let chosen = own
            .or_else(|| running.first())
            .expect("the daemon always runs with a project");

        Ok((chosen.project.clone(), chosen.forge.clone()))
    }

    /// True when any project goes through an API forge (github, gitea, gitlab): the poller and the webhooks matter.
    pub fn has_api_forge(&self) -> bool {
        self.running().iter().any(|running| running.project.forge.is_api())
    }

    /// Swaps in a project and rebuilds its forge (the token reference resolves against the daemon's own
    /// environment). A project with id 0 is the placeholder for one that is not stored: it replaces every project.
    /// A stored project replaces the one with its id, or joins the others, and drops the placeholder.
    pub fn set_project(&self, project: Project) {
        let mut projects = self.projects.write().expect("the project lock is never poisoned");

        if project.id == 0 {
            *projects = vec![Running::new(project)];

            return;
        }

        projects.retain(|running| running.project.id != 0);

        match projects.iter_mut().find(|running| running.project.id == project.id) {
            Some(running) => *running = Running::new(project),
            None => {
                projects.push(Running::new(project));
                projects.sort_by_key(|running| running.project.id);
            }
        }
    }

    /// Swaps in exactly these projects, each with a rebuilt forge. None runs the bare default.
    pub fn set_projects(&self, projects: Vec<Project>) {
        let mut running: Vec<Running> = projects.into_iter().map(Running::new).collect();

        if running.is_empty() {
            running.push(Running::new(Project::default()));
        }

        running.sort_by_key(|running| running.project.id);

        *self.projects.write().expect("the project lock is never poisoned") = running;
    }

    /// Drops a project from the running copy.
    fn remove_project(&self, id: i64) {
        let mut projects = self.projects.write().expect("the project lock is never poisoned");

        projects.retain(|running| running.project.id != id);

        if projects.is_empty() {
            projects.push(Running::new(Project::default()));
        }
    }

    /// Replaces the default project in the database (logged as `actor`'s doing, `project.updated`) and swaps the
    /// running copy and its forge, under one lock so a concurrent change cannot leave the two disagreeing. An
    /// invalid payload is a conflict and changes nothing.
    pub async fn replace_project(&self, actor: Actor, payload: ProjectPayload) -> Result<Project, StoreError> {
        let _guard = self.project_lock.lock().await;
        let project = self.store.replace_project(actor, payload).await?;

        self.set_project(project.clone());

        Ok(project)
    }

    /// Adds a project (logged `project.created`) and starts running it.
    pub async fn create_project(&self, actor: Actor, payload: ProjectPayload) -> Result<Project, StoreError> {
        let _guard = self.project_lock.lock().await;
        let project = self.store.create_project(actor, payload).await?;

        self.set_project(project.clone());

        Ok(project)
    }

    /// Replaces the project `id` (logged `project.updated`) and swaps the running copy and its forge.
    pub async fn replace_project_by_id(
        &self,
        actor: Actor,
        id: i64,
        payload: ProjectPayload,
    ) -> Result<Project, StoreError> {
        let _guard = self.project_lock.lock().await;
        let project = self.store.replace_project_by_id(actor, id, payload).await?;

        self.set_project(project.clone());

        Ok(project)
    }

    /// Deletes a project no ticket belongs to (logged `project.deleted`) and stops running it.
    pub async fn delete_project(&self, actor: Actor, id: i64) -> Result<(), StoreError> {
        let _guard = self.project_lock.lock().await;

        self.store.delete_project(actor, id).await?;
        self.remove_project(id);

        Ok(())
    }

    /// The same state with the project a runner's jobs work in; the forge is rebuilt from it (the token reference
    /// resolves against the daemon's own environment). See [`AppState::set_project`] for how it joins the others.
    pub fn with_project(self, project: Project) -> Self {
        self.set_project(project);

        self
    }

    /// The same state running exactly these projects (the daemon starts with what the database holds).
    pub fn with_projects(self, projects: Vec<Project>) -> Self {
        self.set_projects(projects);

        self
    }

    /// The same state with a specific forge for the default project (tests build one against a mock API).
    pub fn with_forge(self, forge: Arc<dyn Forge>) -> Self {
        if let Some(first) = self
            .projects
            .write()
            .expect("the project lock is never poisoned")
            .first_mut()
        {
            first.forge = forge;
        }

        self
    }

    /// The same state with a specific forge for the project `project_id` (tests build one against a mock API).
    pub fn with_forge_for(self, project_id: i64, forge: Arc<dyn Forge>) -> Self {
        if let Some(running) = self
            .projects
            .write()
            .expect("the project lock is never poisoned")
            .iter_mut()
            .find(|running| running.project.id == project_id)
        {
            running.forge = forge;
        }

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

//! What every request handler can reach.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use crate::auth::Auth;
use crate::events::Shutdown;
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
    /// One merge at a time: the plain-git forge holds this while it merges and pushes.
    pub forge_lock: Arc<Mutex<()>>,
    /// How long a runner connection may take to say `hello`.
    pub hello_timeout: Duration,
}

impl AppState {
    /// `listen` is the address the daemon is bound to: its host is accepted in the `Host` header.
    pub fn new(store: Store, token: String, listen: SocketAddr, shutdown: Shutdown) -> Self {
        Self {
            store,
            auth: Arc::new(Auth::new(token, listen)),
            shutdown,
            project: Arc::new(Project::default()),
            forge_lock: Arc::new(Mutex::new(())),
            hello_timeout: HELLO_TIMEOUT,
        }
    }

    /// The same state with the project a runner's jobs work in.
    pub fn with_project(mut self, project: Project) -> Self {
        self.project = Arc::new(project);

        self
    }
}

//! What every request handler can reach.

use std::net::SocketAddr;
use std::sync::Arc;

use crate::auth::Auth;
use crate::events::Shutdown;
use crate::store::Store;

#[derive(Debug, Clone)]
pub struct AppState {
    pub store: Store,
    pub auth: Arc<Auth>,
    pub shutdown: Shutdown,
}

impl AppState {
    /// `listen` is the address the daemon is bound to: its host is accepted in the `Host` header.
    pub fn new(store: Store, token: String, listen: SocketAddr, shutdown: Shutdown) -> Self {
        Self {
            store,
            auth: Arc::new(Auth::new(token, listen)),
            shutdown,
        }
    }
}

//! The activity retention prune (Settings → Data, design 12): at daemon start and then hourly, delete the
//! activity rows older than the stored retention and log the prune. Migration 020 relaxed the append-only delete
//! trigger for exactly this (docs/backlog.md, "Data").

use std::time::Duration;

use crate::state::AppState;

/// How often the prune runs after the start.
pub const PRUNE_INTERVAL: Duration = Duration::from_secs(3600);

/// One prune; a failure is logged and does not stop the schedule.
pub async fn prune_once(state: &AppState) {
    match state.store.prune_activity().await {
        Ok(0) => {}
        Ok(deleted) => tracing::info!("retention prune deleted {deleted} activity rows"),
        Err(error) => tracing::warn!("retention prune failed: {error}"),
    }
}

/// Prunes once at once (the first tick of an interval is immediate) and then every [`PRUNE_INTERVAL`], until the
/// daemon shuts down.
pub fn spawn_pruner(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(PRUNE_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut shutdown = state.shutdown.subscribe();

        loop {
            tokio::select! {
                // `changed` also ends when the sender is dropped.
                _ = shutdown.changed() => break,
                _ = interval.tick() => prune_once(&state).await,
            }
        }
    })
}

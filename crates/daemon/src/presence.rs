//! Which runners are connected, across every daemon that shares the database.
//!
//! Each daemon writes the rows of its own runners (see [`crate::runner`]) and tells its own event streams when they
//! change. This task covers the rest: every [`crate::state::AppState::runner_heartbeat`] it deletes the rows no daemon
//! touches any more (one that crashed left them), and tells the streams when the set of live runners, or what they
//! offer, differs from the last look, so a runner that connected to another daemon, or expired, reaches this daemon's
//! boards too.

use crate::state::AppState;
use crate::store::{RunnerOffer, StoreError};

/// What the live runners looked like: each one's row id and what it offers. Not how many jobs it runs, which changes
/// with every job.
type Fingerprint = Vec<(String, RunnerOffer)>;

/// One look: prunes the stale rows and returns what the live runners are.
async fn look(state: &AppState) -> Result<Fingerprint, StoreError> {
    let stale_before = state.runners_stale_before();

    let pruned = state.store.prune_runners(stale_before).await?;

    if pruned > 0 {
        tracing::info!("pruned {pruned} stale runner rows");
    }

    let live = state.store.live_runners(stale_before).await?;

    Ok(live.into_iter().map(|runner| (runner.id, runner.offer)).collect())
}

/// Looks at once (the first tick of an interval is immediate) and then every heartbeat, until the daemon shuts down;
/// publishes `runners.changed` whenever a look differs from the one before. A failed look is logged and does not stop
/// the schedule.
pub fn spawn_presence(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(state.runner_heartbeat);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut shutdown = state.shutdown.subscribe();
        let mut seen: Option<Fingerprint> = None;

        loop {
            tokio::select! {
                // `changed` also ends when the sender is dropped.
                _ = shutdown.changed() => break,
                _ = interval.tick() => {}
            }

            match look(&state).await {
                // The first look is the baseline: no stream is open that has seen anything older.
                Ok(now) if seen.as_ref().is_some_and(|before| *before != now) => {
                    state.store.publish_runners();
                    seen = Some(now);
                }
                Ok(now) => seen = Some(now),
                Err(error) => tracing::warn!("runner presence check failed: {error}"),
            }
        }
    })
}

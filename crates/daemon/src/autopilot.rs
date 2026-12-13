//! Activity is a hint. The durable subjects in the database tell the watcher which PM turns are due.

use std::time::Duration;

use harness_useful_kanban_protocol::{Role, Station};
use tokio::task::JoinHandle;

use crate::model::TicketSummary;
use crate::state::AppState;
use crate::store::StoreError;

/// Local activity wakes the PM promptly. The timer also catches changes made on another daemon.
pub fn spawn_autopilot(state: AppState) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(state.autopilot_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut shutdown = state.shutdown.subscribe();
        let mut activity = state.store.subscribe();
        let mut pending = false;
        let mut listening = true;

        loop {
            tokio::select! {
                _ = shutdown.changed() => break,
                _ = interval.tick() => {
                    listening = !activity.is_closed();
                }
                event = activity.recv(), if listening => {
                    match event {
                        Ok(_) => pending = true,
                        Err(_) => {
                            pending = false;
                            listening = false;
                        }
                    }
                    continue;
                }
                _ = tokio::time::sleep(Duration::from_millis(500)), if pending => {}
            }

            pending = false;
            if let Err(error) = tick(&state).await {
                tracing::warn!("autopilot pass failed: {error}");
            }
        }
    })
}

pub(crate) fn in_progress(card: &TicketSummary) -> bool {
    Role::for_station(card.station).is_some() || card.station == Station::Merge
}

/// A disabled board needs only a read. Recheck the switch under the dispatch lock.
pub async fn tick(state: &AppState) -> Result<(), StoreError> {
    if state.store.autopilot().await? {
        state.store.wake_pm().await?;
    }
    Ok(())
}

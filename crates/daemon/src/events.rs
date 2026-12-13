//! Fans new activity rows, job events and changes of the connected runners out to the open event streams, and tells
//! them when the daemon is stopping.

use std::sync::Arc;

use tokio::sync::{broadcast, watch};

use crate::model::{ActivityEvent, JobEventNotice};

/// How many events a slow stream may fall behind before it is told to resync.
const CAPACITY: usize = 256;

/// Delivers each committed activity row, each stored job event and each change of the connected runners to every
/// subscriber. They have separate channels: a job's chatter must not push the rows that move the board out of a slow
/// stream's buffer.
#[derive(Debug, Clone)]
pub struct EventHub {
    sender: broadcast::Sender<Arc<ActivityEvent>>,
    job_events: broadcast::Sender<Arc<JobEventNotice>>,
    /// Carries no data: a subscriber that hears it reads the runners again.
    runners: broadcast::Sender<()>,
}

impl EventHub {
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(CAPACITY);
        let (job_events, _) = broadcast::channel(CAPACITY);
        let (runners, _) = broadcast::channel(CAPACITY);

        Self {
            sender,
            job_events,
            runners,
        }
    }

    /// Sends the event to the current subscribers. Call it after the transaction that wrote the row committed.
    pub fn publish(&self, event: ActivityEvent) {
        // No subscriber is not an error: nobody is watching.
        let _ = self.sender.send(Arc::new(event));
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<ActivityEvent>> {
        self.sender.subscribe()
    }

    /// Sends a stored job event to the current subscribers, like [`Self::publish`].
    pub fn publish_job_event(&self, event: JobEventNotice) {
        let _ = self.job_events.send(Arc::new(event));
    }

    pub fn subscribe_job_events(&self) -> broadcast::Receiver<Arc<JobEventNotice>> {
        self.job_events.subscribe()
    }

    /// Tells the subscribers that the connected runners, or what they offer, changed, like [`Self::publish`].
    pub fn publish_runners(&self) {
        let _ = self.runners.send(());
    }

    pub fn subscribe_runners(&self) -> broadcast::Receiver<()> {
        self.runners.subscribe()
    }
}

impl Default for EventHub {
    fn default() -> Self {
        Self::new()
    }
}

/// Ends the open event streams so a graceful shutdown does not wait for them.
#[derive(Debug, Clone)]
pub struct Shutdown {
    sender: Arc<watch::Sender<bool>>,
}

impl Shutdown {
    pub fn new() -> Self {
        let (sender, _) = watch::channel(false);

        Self {
            sender: Arc::new(sender),
        }
    }

    pub fn trigger(&self) {
        self.sender.send_replace(true);
    }

    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.sender.subscribe()
    }
}

impl Default for Shutdown {
    fn default() -> Self {
        Self::new()
    }
}

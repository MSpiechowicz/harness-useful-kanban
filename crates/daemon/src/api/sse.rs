//! `GET /api/events`: each new activity row as a server-sent event.
//!
//! The stream subscribes to the hub first, then replays the rows after the client's cursor, then follows the hub and
//! skips what the replay already sent. A client that fell too far behind is told to `resync`: it reloads the board.
//!
//! The job events of running jobs come on the same stream as `job.event`, without an id: they are not in the activity
//! log, so a reconnect does not replay them (the board reads a job's history from `GET /api/jobs/{id}/events`). A
//! client that fell behind on them is told to `resync` too.
//!
//! `runners.changed` (also without an id, with `{}` as data) says that the connected runners, or what they offer, changed:
//! a client reads what it shows of them again. A client that fell behind on it gets one.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::{self, Stream};
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, watch};

use super::ApiError;
use super::extract::ApiQuery;
use crate::model::{ActivityEvent, JobEventNotice};
use crate::state::AppState;
use crate::store::Replay;

const KEEP_ALIVE: Duration = Duration::from_secs(15);

#[derive(Deserialize)]
pub struct Params {
    after: Option<i64>,
}

/// What the stream still has to send, and what it listens to.
struct Feed {
    /// The replay, sent before anything live.
    pending: VecDeque<Event>,
    live: broadcast::Receiver<Arc<ActivityEvent>>,
    job_events: broadcast::Receiver<Arc<JobEventNotice>>,
    runners: broadcast::Receiver<()>,
    shutdown: watch::Receiver<bool>,
    /// The newest row the replay sent: live events up to it were sent already.
    replayed: i64,
}

pub async fn stream(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiQuery(params): ApiQuery<Params>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let after = resume_point(&headers, params.after)?;

    // Subscribe before reading the log: a row committed in between is then in the replay or in the stream, or both.
    let live = state.store.subscribe();
    let job_events = state.store.subscribe_job_events();
    let runners = state.store.subscribe_runners();
    let mut feed = Feed {
        pending: VecDeque::new(),
        live,
        job_events,
        runners,
        shutdown: state.shutdown.subscribe(),
        replayed: 0,
    };

    if let Some(after) = after {
        match state.store.replay(after).await? {
            Replay::Events(events) => {
                for event in &events {
                    feed.replayed = event.activity.id;
                    feed.pending.push_back(to_sse(event));
                }
            }
            Replay::TooMany => feed.pending.push_back(resync()),
        }
    }

    let events = stream::unfold(feed, next_event);

    Ok(Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE).text("keep-alive")))
}

/// The cursor to replay from: `Last-Event-ID`, which a reconnecting browser updates, else `?after=`. Without either
/// the stream only carries what happens from now on.
fn resume_point(headers: &HeaderMap, after: Option<i64>) -> Result<Option<i64>, ApiError> {
    let from_header = match headers.get("last-event-id") {
        Some(value) => {
            let id = value
                .to_str()
                .ok()
                .and_then(|text| text.trim().parse::<i64>().ok())
                .ok_or_else(|| ApiError::invalid("Last-Event-ID must be an activity id"))?;

            Some(id)
        }
        None => None,
    };

    Ok(from_header.or(after).map(|id| id.max(0)))
}

/// The next event of the stream, or `None` when the stream ends: the daemon is stopping or the hub is gone.
async fn next_event(mut feed: Feed) -> Option<(Result<Event, Infallible>, Feed)> {
    if let Some(event) = feed.pending.pop_front() {
        return Some((Ok(event), feed));
    }

    loop {
        tokio::select! {
            biased;

            () = stopped(&mut feed.shutdown) => return None,

            received = feed.live.recv() => match received {
                Ok(event) if event.activity.id <= feed.replayed => continue,
                Ok(event) => return Some((Ok(to_sse(&event)), feed)),
                Err(RecvError::Lagged(_)) => return Some((Ok(resync()), feed)),
                Err(RecvError::Closed) => return None,
            },

            received = feed.job_events.recv() => match received {
                Ok(notice) => return Some((Ok(job_event_to_sse(&notice)), feed)),
                Err(RecvError::Lagged(_)) => return Some((Ok(resync()), feed)),
                Err(RecvError::Closed) => return None,
            },

            // A runner change carries nothing, so a client that missed some needs the same single event.
            received = feed.runners.recv() => match received {
                Ok(()) | Err(RecvError::Lagged(_)) => return Some((Ok(runners_changed()), feed)),
                Err(RecvError::Closed) => return None,
            },
        }
    }
}

/// Completes when the daemon starts shutting down.
async fn stopped(shutdown: &mut watch::Receiver<bool>) {
    // An error means the sender is gone, which also ends the stream.
    let _ = shutdown.wait_for(|stopping| *stopping).await;
}

fn to_sse(event: &ActivityEvent) -> Event {
    Event::default()
        .id(event.activity.id.to_string())
        .event(event.activity.kind.as_str())
        .json_data(event)
        .unwrap_or_else(|_| resync())
}

/// A job event has no id, so it never moves the client's cursor.
fn job_event_to_sse(notice: &JobEventNotice) -> Event {
    Event::default()
        .event("job.event")
        .json_data(notice)
        .unwrap_or_else(|_| resync())
}

/// Tells the board to read the connected runners again; it has no id, so it never moves the client's cursor.
fn runners_changed() -> Event {
    Event::default().event("runners.changed").data("{}")
}

/// Tells the board to reload; it has no id, so it never moves the client's cursor.
fn resync() -> Event {
    Event::default().event("resync").data("{}")
}

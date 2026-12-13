//! The event stream: live events, replay from a cursor, resync, and the end of the stream on shutdown.

use std::time::Duration;

use axum::body::Body;
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use harness_useful_kanban::squad::Harness;
use harness_useful_kanban::store::Actor;
use harness_useful_kanban_protocol::{JobEvent, RuntimeKind};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::support::{Daemon, authed, request, with_json, without_body};

const WAIT: Duration = Duration::from_secs(5);

/// One server-sent event.
#[derive(Debug)]
pub(crate) struct Sent {
    pub(crate) id: Option<String>,
    pub(crate) event: String,
    pub(crate) data: Value,
}

/// Reads a stream's body and cuts it into events, skipping keep-alive comments.
pub(crate) struct Reader {
    body: Body,
    buffer: String,
}

impl Reader {
    pub(crate) fn new(body: Body) -> Self {
        Self {
            body,
            buffer: String::new(),
        }
    }

    /// The next event, or `None` when the stream ended.
    pub(crate) async fn next(&mut self) -> Option<Sent> {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();

                if let Some(sent) = parse(&block) {
                    return Some(sent);
                }

                continue;
            }

            let frame = timeout(WAIT, self.body.frame()).await.expect("the stream went quiet")?;
            let data = frame.unwrap().into_data().unwrap();
            self.buffer.push_str(std::str::from_utf8(&data).unwrap());
        }
    }
}

fn parse(block: &str) -> Option<Sent> {
    let mut id = None;
    let mut event = None;
    let mut data = None;

    for line in block.lines() {
        if let Some(value) = line.strip_prefix("id:") {
            id = Some(value.trim().to_owned());
        } else if let Some(value) = line.strip_prefix("event:") {
            event = Some(value.trim().to_owned());
        } else if let Some(value) = line.strip_prefix("data:") {
            data = Some(serde_json::from_str(value.trim()).unwrap());
        }
    }

    Some(Sent {
        id,
        event: event?,
        data: data?,
    })
}

pub(crate) async fn connect(daemon: &Daemon, uri: &str) -> Reader {
    let response = daemon.send(without_body(authed("GET", uri))).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );

    Reader::new(response.into_body())
}

#[tokio::test]
async fn a_new_row_is_streamed_with_its_ticket() {
    let daemon = Daemon::new();
    let mut stream = connect(&daemon, "/api/events").await;

    daemon.create("Login form").await;
    daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "dev" }),
        ))
        .await;

    let created = stream.next().await.unwrap();
    assert_eq!(created.event, "ticket.created");
    assert_eq!(created.id.as_deref(), Some("1"));
    assert_eq!(created.data["activity"]["id"], 1);
    assert_eq!(created.data["activity"]["ticket_id"], 1);
    assert_eq!(created.data["ticket"]["title"], "Login form");
    assert_eq!(created.data["ticket"]["station"], "backlog");

    let moved = stream.next().await.unwrap();
    assert_eq!(moved.event, "ticket.moved");
    assert_eq!(moved.id.as_deref(), Some("2"));
    assert_eq!(
        moved.data["activity"]["data"],
        json!({ "from": "backlog", "to": "dev" })
    );
    assert_eq!(moved.data["ticket"]["station"], "dev");
}

#[tokio::test]
async fn a_no_op_move_streams_nothing() {
    let daemon = Daemon::new();
    daemon.create("Stay").await;
    let mut stream = connect(&daemon, "/api/events").await;

    daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "backlog" }),
        ))
        .await;
    daemon.create("Next").await;

    // The first thing the stream carries is the next real change.
    let next = stream.next().await.unwrap();
    assert_eq!(next.id.as_deref(), Some("2"));
}

#[tokio::test]
async fn missed_rows_are_replayed_then_the_stream_goes_live_without_repeats() {
    let daemon = Daemon::new();
    for title in ["One", "Two", "Three"] {
        daemon.create(title).await;
    }

    let mut stream = connect(&daemon, "/api/events?after=1").await;
    daemon.create("Four").await;

    let ids: Vec<String> = [
        stream.next().await.unwrap(),
        stream.next().await.unwrap(),
        stream.next().await.unwrap(),
    ]
    .into_iter()
    .map(|sent| sent.id.unwrap())
    .collect();

    assert_eq!(ids, ["2", "3", "4"]);
}

#[tokio::test]
async fn last_event_id_resumes_and_wins_over_the_query() {
    let daemon = Daemon::new();
    for title in ["One", "Two", "Three"] {
        daemon.create(title).await;
    }

    let resumed = daemon
        .send(without_body(
            authed("GET", "/api/events?after=0").header("last-event-id", "2"),
        ))
        .await;
    let mut stream = Reader::new(resumed.into_body());

    assert_eq!(stream.next().await.unwrap().id.as_deref(), Some("3"));
}

#[tokio::test]
async fn too_many_missed_rows_ask_for_a_resync() {
    let daemon = Daemon::new();
    for number in 0..501 {
        daemon
            .state
            .store
            .create_ticket(Actor::User, format!("Ticket {number}"), String::new())
            .await
            .unwrap();
    }

    let mut stream = connect(&daemon, "/api/events?after=0").await;
    let first = stream.next().await.unwrap();

    assert_eq!(first.event, "resync");
    assert_eq!(first.id, None);
    assert_eq!(first.data, json!({}));

    // The stream stays open for live events afterwards.
    daemon.create("After").await;
    assert_eq!(stream.next().await.unwrap().id.as_deref(), Some("502"));
}

#[tokio::test]
async fn exactly_500_missed_rows_are_replayed() {
    let daemon = Daemon::new();
    for number in 0..500 {
        daemon
            .state
            .store
            .create_ticket(Actor::User, format!("Ticket {number}"), String::new())
            .await
            .unwrap();
    }

    let mut stream = connect(&daemon, "/api/events?after=0").await;

    assert_eq!(stream.next().await.unwrap().id.as_deref(), Some("1"));
}

#[tokio::test]
async fn a_client_that_falls_behind_is_told_to_resync() {
    let daemon = Daemon::new();
    let mut stream = connect(&daemon, "/api/events").await;

    // More than the hub buffers while the client reads nothing.
    for number in 0..300 {
        daemon
            .state
            .store
            .create_ticket(Actor::User, format!("Ticket {number}"), String::new())
            .await
            .unwrap();
    }

    let first = stream.next().await.unwrap();

    assert_eq!(first.event, "resync");
    assert_eq!(first.id, None);
}

#[tokio::test]
async fn a_bad_resume_point_is_refused() {
    let daemon = Daemon::new();

    let query = daemon.send(without_body(authed("GET", "/api/events?after=soon"))).await;
    assert_eq!(query.status(), StatusCode::BAD_REQUEST);

    let header = daemon
        .send(without_body(
            authed("GET", "/api/events").header("last-event-id", "abc"),
        ))
        .await;
    assert_eq!(header.status(), StatusCode::BAD_REQUEST);

    let unsigned = daemon.send(without_body(request("GET", "/api/events"))).await;
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn open_streams_end_when_the_daemon_shuts_down() {
    let daemon = Daemon::new();
    let mut stream = connect(&daemon, "/api/events").await;

    daemon.state.shutdown.trigger();

    assert!(stream.next().await.is_none());
}

#[tokio::test]
async fn job_rows_stream_with_the_ticket_badge_live_and_in_replay() {
    let daemon = Daemon::new();
    daemon.create("Login form").await;
    daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "dev" }),
        ))
        .await;
    let mut live = connect(&daemon, "/api/events").await;

    daemon
        .send(with_json(authed("POST", "/api/jobs"), &json!({ "ticket": 1 })))
        .await;
    daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "test" }),
        ))
        .await;

    let badge = json!({ "id": 1, "key": "#1/dev/r1", "role": "backend", "seat": null, "state": "queued" });

    let queued = live.next().await.unwrap();
    assert_eq!(queued.event, "job.queued");
    assert_eq!(queued.id.as_deref(), Some("3"));
    assert_eq!(queued.data["activity"]["data"]["job"]["key"], "#1/dev/r1");
    assert_eq!(queued.data["ticket"]["job"], badge);

    let cancelled = live.next().await.unwrap();
    assert_eq!(cancelled.event, "job.cancelled");
    assert_eq!(cancelled.data["ticket"]["station"], "dev");
    assert_eq!(cancelled.data["ticket"]["job"]["state"], "cancelled");

    let moved = live.next().await.unwrap();
    assert_eq!(moved.event, "ticket.moved");
    assert_eq!(moved.data["ticket"]["job"], Value::Null);

    // A replay reads the ticket as it is now, so the rows before the move show the station it has now: no badge.
    let mut replay = connect(&daemon, "/api/events?after=2").await;
    let first = replay.next().await.unwrap();
    assert_eq!(first.event, "job.queued");
    assert_eq!(first.data["ticket"]["station"], "test");
    assert_eq!(first.data["ticket"]["job"], Value::Null);

    // The activity row's own columns are intact after the join: the job's station, and the ticket's title.
    assert_eq!(first.data["activity"]["station"], "dev");
    assert_eq!(first.data["activity"]["round"], 0);
    assert_eq!(first.data["ticket"]["title"], "Login form");
}

#[tokio::test]
async fn a_replay_carries_the_badge_of_a_job_still_at_its_station() {
    let daemon = Daemon::new();
    daemon.create("Login form").await;
    daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "review" }),
        ))
        .await;
    daemon
        .send(with_json(authed("POST", "/api/jobs"), &json!({ "ticket": 1 })))
        .await;

    let mut replay = connect(&daemon, "/api/events?after=0").await;
    for _ in 0..2 {
        replay.next().await.unwrap();
    }
    let queued = replay.next().await.unwrap();

    assert_eq!(queued.event, "job.queued");
    assert_eq!(
        queued.data["ticket"]["job"],
        json!({ "id": 1, "key": "#1/review/r1", "role": "reviewer", "seat": null, "state": "queued" })
    );
}

/// A running job on ticket 1, which sits at the dev station.
async fn running_job(daemon: &Daemon) {
    daemon.create("Login form").await;
    daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "dev" }),
        ))
        .await;
    daemon.state.store.dispatch_job(Actor::User, 1, None).await.unwrap();
    daemon
        .state
        .store
        .claim_next(&[Harness::Claude], &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_job_event_streams_without_an_id_with_its_ticket() {
    let daemon = Daemon::new();
    running_job(&daemon).await;
    let mut stream = connect(&daemon, "/api/events").await;

    daemon
        .state
        .store
        .append_job_event(
            1,
            JobEvent::Tool {
                name: "Bash".to_owned(),
                detail: "git status".to_owned(),
            },
        )
        .await
        .unwrap()
        .unwrap();

    let sent = stream.next().await.unwrap();

    assert_eq!(sent.event, "job.event");
    assert_eq!(sent.id, None);
    assert_eq!(sent.data["job_id"], 1);
    assert_eq!(sent.data["ticket_id"], 1);
    assert_eq!(sent.data["kind"], "tool");
    assert_eq!(
        sent.data["data"],
        json!({ "type": "tool", "name": "Bash", "detail": "git status" })
    );
    assert!(sent.data["id"].is_i64());
    assert!(sent.data["at"].as_str().unwrap().ends_with('Z'));
}

#[tokio::test]
async fn a_client_that_falls_behind_on_job_events_is_told_to_resync() {
    let daemon = Daemon::new();
    running_job(&daemon).await;
    let mut stream = connect(&daemon, "/api/events").await;

    for number in 0..300 {
        daemon
            .state
            .store
            .append_job_event(
                1,
                JobEvent::Message {
                    text: format!("line {number}"),
                },
            )
            .await
            .unwrap();
    }

    let first = stream.next().await.unwrap();

    assert_eq!(first.event, "resync");
    assert_eq!(first.id, None);
}

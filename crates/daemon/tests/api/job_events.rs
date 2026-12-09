//! A job's events: what the store keeps, the caps, and `GET /api/jobs/{id}/events`.

use axum::http::StatusCode;
use harness_useful_kanban::squad::Harness;
use harness_useful_kanban::store::{Actor, MAX_EVENT_BYTES, MAX_EVENTS_PER_JOB};
use harness_useful_kanban_protocol::{JobEvent, RuntimeKind};
use serde_json::{Value, json};

use crate::support::{Daemon, authed, json_body, with_json, without_body};

/// A daemon with job 1 running on ticket 1.
async fn running_job() -> Daemon {
    let daemon = Daemon::new();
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

    daemon
}

fn message(text: impl Into<String>) -> JobEvent {
    JobEvent::Message { text: text.into() }
}

async fn get(daemon: &Daemon, uri: &str) -> (StatusCode, Value) {
    let response = daemon.send(without_body(authed("GET", uri))).await;
    let status = response.status();

    (status, json_body(response).await)
}

#[tokio::test]
async fn events_come_back_oldest_first_with_their_kind_and_data() {
    let daemon = running_job().await;
    let store = &daemon.state.store;

    store
        .append_job_event(
            1,
            JobEvent::Progress {
                text: "started".to_owned(),
            },
        )
        .await
        .unwrap();
    store.append_job_event(1, message("hello")).await.unwrap();
    store
        .append_job_event(
            1,
            JobEvent::Usage {
                input_tokens: 10,
                output_tokens: 20,
                cost_usd: Some(0.25),
                turns: None,
                duration_ms: None,
            },
        )
        .await
        .unwrap();

    let (status, page) = get(&daemon, "/api/jobs/1/events").await;
    let items = page["items"].as_array().unwrap();

    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["next_after"], Value::Null);
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["kind"], "progress");
    assert_eq!(items[1]["kind"], "message");
    assert_eq!(items[2]["kind"], "usage");
    assert_eq!(items[1]["job_id"], 1);
    assert_eq!(items[1]["data"], json!({ "type": "message", "text": "hello" }));
    assert_eq!(
        items[2]["data"],
        json!({ "type": "usage", "input_tokens": 10, "output_tokens": 20, "cost_usd": 0.25 })
    );
    assert!(items[0]["id"].as_i64() < items[1]["id"].as_i64());
    assert!(items[0]["at"].as_str().unwrap().ends_with('Z'));
}

#[tokio::test]
async fn paging_by_after_and_the_limit_rules() {
    let daemon = running_job().await;

    for number in 0..5 {
        daemon
            .state
            .store
            .append_job_event(1, message(format!("line {number}")))
            .await
            .unwrap();
    }

    let (_, first) = get(&daemon, "/api/jobs/1/events?limit=2").await;
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    let cursor = first["next_after"].as_i64().unwrap();
    assert_eq!(cursor, first["items"][1]["id"]);

    let (_, second) = get(&daemon, &format!("/api/jobs/1/events?limit=2&after={cursor}")).await;
    assert_eq!(second["items"][0]["data"]["text"], "line 2");
    assert_eq!(second["items"].as_array().unwrap().len(), 2);

    let cursor = second["next_after"].as_i64().unwrap();
    let (_, last) = get(&daemon, &format!("/api/jobs/1/events?limit=2&after={cursor}")).await;
    assert_eq!(last["items"].as_array().unwrap().len(), 1);
    assert_eq!(last["next_after"], Value::Null);

    for bad in ["limit=0", "limit=-1", "limit=x", "after=x"] {
        let (status, body) = get(&daemon, &format!("/api/jobs/1/events?{bad}")).await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
        assert_eq!(body["error"], "invalid_request", "{bad}");
    }
}

#[tokio::test]
async fn the_default_page_is_200_and_the_largest_500() {
    let daemon = running_job().await;

    for number in 0..520 {
        daemon
            .state
            .store
            .append_job_event(1, message(format!("line {number}")))
            .await
            .unwrap();
    }

    let (_, default) = get(&daemon, "/api/jobs/1/events").await;
    assert_eq!(default["items"].as_array().unwrap().len(), 200);
    assert!(default["next_after"].is_i64());

    let (_, huge) = get(&daemon, "/api/jobs/1/events?limit=100000").await;
    assert_eq!(huge["items"].as_array().unwrap().len(), 500);
}

#[tokio::test]
async fn a_missing_job_is_404_and_a_job_without_events_is_an_empty_page() {
    let daemon = running_job().await;

    assert_eq!(get(&daemon, "/api/jobs/9/events").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&daemon, "/api/jobs/x/events").await.0, StatusCode::NOT_FOUND);

    let (status, page) = get(&daemon, "/api/jobs/1/events").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page, json!({ "items": [], "next_after": null }));
}

#[tokio::test]
async fn the_route_needs_the_token() {
    let daemon = running_job().await;
    let response = daemon
        .send(without_body(crate::support::request("GET", "/api/jobs/1/events")))
        .await;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_event_of_a_job_that_is_not_running_is_not_stored() {
    let daemon = running_job().await;
    let store = &daemon.state.store;
    store.cancel_job(Actor::User, 1).await.unwrap();

    assert!(store.append_job_event(1, message("late")).await.unwrap().is_none());
    assert!(store.job_events(1, None, 10).await.unwrap().items.is_empty());
    assert!(matches!(
        store.append_job_event(9, message("nobody's")).await,
        Err(harness_useful_kanban::store::StoreError::NotFound)
    ));
}

#[tokio::test]
async fn an_event_over_16_kib_is_cut_to_fit() {
    let daemon = running_job().await;
    let store = &daemon.state.store;

    let row = store
        .append_job_event(1, message("é".repeat(40_000)))
        .await
        .unwrap()
        .unwrap();

    let stored = row.data["text"].as_str().unwrap();
    assert!(!stored.is_empty());
    assert!(stored.chars().all(|c| c == 'é'), "cut at a character boundary");
    assert!(row.data.to_string().len() <= MAX_EVENT_BYTES);

    let small = store.append_job_event(1, message("short")).await.unwrap().unwrap();
    assert_eq!(small.data["text"], "short");

    let tool = store
        .append_job_event(
            1,
            JobEvent::Tool {
                name: "n".repeat(30_000),
                detail: "d".repeat(30_000),
            },
        )
        .await
        .unwrap()
        .unwrap();
    assert!(tool.data.to_string().len() <= MAX_EVENT_BYTES);
}

#[tokio::test]
async fn a_job_keeps_5000_events_then_one_note_that_the_log_was_cut() {
    let daemon = running_job().await;
    let store = &daemon.state.store;

    for number in 0..MAX_EVENTS_PER_JOB {
        assert!(
            store
                .append_job_event(1, message(number.to_string()))
                .await
                .unwrap()
                .is_some()
        );
    }

    let note = store.append_job_event(1, message("over")).await.unwrap().unwrap();
    assert_eq!(note.kind, "progress");
    assert!(note.data["text"].as_str().unwrap().contains("log truncated"));

    assert!(store.append_job_event(1, message("more")).await.unwrap().is_none());
    assert!(store.append_job_event(1, message("more")).await.unwrap().is_none());

    let count = MAX_EVENTS_PER_JOB + 1;
    let (_, page) = get(&daemon, "/api/jobs/1/events?after=4990&limit=500").await;
    assert_eq!(page["items"].as_array().unwrap().len() as i64, count - 4990);
    assert_eq!(page["next_after"], Value::Null);
}

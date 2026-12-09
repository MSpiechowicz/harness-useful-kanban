//! `GET` and `PUT /api/data`: the Settings → Data page — the file locations and the activity retention, whose
//! prune is what migration 020 relaxed the append-only delete trigger for.

use axum::http::StatusCode;
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::support::{Daemon, authed, json_body, request, with_json, without_body};

async fn get(daemon: &Daemon, uri: &str) -> (StatusCode, Value) {
    let response = daemon.send(without_body(authed("GET", uri))).await;

    (response.status(), json_body(response).await)
}

async fn put(daemon: &Daemon, uri: &str, body: &Value) -> (StatusCode, Value) {
    let response = daemon.send(with_json(authed("PUT", uri), body)).await;

    (response.status(), json_body(response).await)
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

const DAY_MS: i64 = 86_400_000;

/// Appends an activity row directly, as if it were written `at` millis ago.
fn insert_activity(daemon: &Daemon, at: i64, summary: &str) {
    let conn = Connection::open(daemon.dir.path().join("kanban.sqlite3")).unwrap();
    conn.execute(
        "INSERT INTO activity (at, ticket_id, kind, actor, summary, data) VALUES (?1, NULL, 'test', 'daemon', ?2, '{}')",
        rusqlite::params![at, summary],
    )
    .unwrap();
}

async fn activity_summaries(daemon: &Daemon) -> Vec<String> {
    let (status, page) = get(daemon, "/api/activity").await;
    assert_eq!(status, StatusCode::OK, "{page}");

    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["summary"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn the_data_endpoint_shows_no_retention_by_default() {
    let daemon = Daemon::new();

    let (status, body) = get(&daemon, "/api/data").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["retention_days"], Value::Null);
}

#[tokio::test]
async fn put_data_sets_the_retention_and_prunes_the_rows_past_it_at_once() {
    let daemon = Daemon::new();
    insert_activity(&daemon, now_millis() - 40 * DAY_MS, "old row");
    insert_activity(&daemon, now_millis(), "new row");

    let (status, body) = put(&daemon, "/api/data", &json!({ "retention_days": 30 })).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["retention_days"], 30);

    // The old row is gone; the new one, the `retention.updated` and the `retention.pruned` rows stay.
    let (status, page) = get(&daemon, "/api/activity").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["items"].as_array().unwrap();
    let kinds: Vec<&str> = items.iter().map(|row| row["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["retention.pruned", "retention.updated", "test"]);
    assert!(
        !activity_summaries(&daemon)
            .await
            .iter()
            .any(|summary| summary == "old row")
    );

    let pruned = &items[0];
    assert_eq!(pruned["actor"], "daemon");
    assert_eq!(pruned["data"]["deleted"], 1);
    assert_eq!(pruned["data"]["retention_days"], 30);
}

#[tokio::test]
async fn the_stored_retention_drives_the_periodic_prune() {
    let daemon = Daemon::new();
    let (status, _) = put(&daemon, "/api/data", &json!({ "retention_days": 30 })).await;
    assert_eq!(status, StatusCode::OK);

    insert_activity(&daemon, now_millis() - 40 * DAY_MS, "old row");
    insert_activity(&daemon, now_millis(), "new row");

    // What the daemon's hourly task runs.
    let deleted = daemon.state.store.prune_activity().await.unwrap();
    assert_eq!(deleted, 1);

    let summaries = activity_summaries(&daemon).await;
    assert!(summaries.iter().any(|summary| summary == "new row"));
    assert!(!summaries.iter().any(|summary| summary == "old row"));
}

#[tokio::test]
async fn put_data_null_keeps_the_log_forever_and_prunes_nothing() {
    let daemon = Daemon::new();
    insert_activity(&daemon, now_millis() - 400 * DAY_MS, "ancient row");

    let (status, body) = put(&daemon, "/api/data", &json!({ "retention_days": null })).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["retention_days"], Value::Null);
    assert!(
        activity_summaries(&daemon)
            .await
            .iter()
            .any(|summary| summary == "ancient row")
    );
}

#[tokio::test]
async fn put_data_with_an_invalid_retention_is_a_400_and_changes_nothing() {
    let daemon = Daemon::new();

    for body in [
        json!({ "retention_days": 0 }),
        json!({ "retention_days": 36_501 }),
        json!({ "retention_days": -1 }),
    ] {
        let (status, answer) = put(&daemon, "/api/data", &body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body} → {answer}");
        assert_eq!(answer["error"], "invalid_request");
    }

    let (status, body) = get(&daemon, "/api/data").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["retention_days"], Value::Null);
}

#[tokio::test]
async fn the_data_endpoint_needs_the_token_for_writes() {
    let daemon = Daemon::new();
    let response = daemon.send(with_json(request("PUT", "/api/data"), &json!({}))).await;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

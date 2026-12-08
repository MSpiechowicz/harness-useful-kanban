//! Creating, reading, listing and moving tickets, the board, and the preferences.

use axum::http::StatusCode;
use axum::http::header::LOCATION;
use serde_json::{Value, json};

use crate::support::{Daemon, authed, json_body, with_json, without_body};

const STATIONS: [&str; 11] = [
    "backlog",
    "spec",
    "design",
    "dev",
    "test",
    "review",
    "security_review",
    "awaiting_approval",
    "merge",
    "done",
    "cancelled",
];

async fn activity_ids(daemon: &Daemon) -> Vec<i64> {
    let response = daemon.send(without_body(authed("GET", "/api/activity"))).await;
    let page = json_body(response).await;

    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_i64().unwrap())
        .collect()
}

#[tokio::test]
async fn a_new_ticket_starts_in_the_backlog_and_can_be_read_back() {
    let daemon = Daemon::new();

    let response = daemon
        .send(with_json(
            authed("POST", "/api/tickets"),
            &json!({ "title": "  Login form  ", "description": "Email and password" }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()[LOCATION], "/api/tickets/1");

    let ticket = json_body(response).await;
    assert_eq!(ticket["id"], 1);
    assert_eq!(ticket["title"], "Login form");
    assert_eq!(ticket["description"], "Email and password");
    assert_eq!(ticket["station"], "backlog");
    assert_eq!(ticket["round"], 0);
    assert!(ticket["created_at"].as_str().unwrap().ends_with('Z'));
    assert!(ticket["updated_at"].as_str().unwrap().ends_with('Z'));

    let fetched = daemon.send(without_body(authed("GET", "/api/tickets/1"))).await;
    assert_eq!(fetched.status(), StatusCode::OK);
    assert_eq!(json_body(fetched).await, ticket);
}

#[tokio::test]
async fn a_ticket_without_a_description_has_an_empty_one() {
    let daemon = Daemon::new();

    let ticket = daemon.create("Plain").await;

    assert_eq!(ticket["description"], "");
}

#[tokio::test]
async fn invalid_tickets_are_refused_with_a_json_error() {
    let daemon = Daemon::new();

    let too_long_title = "x".repeat(201);
    let too_long_description = "x".repeat(20_001);
    let bodies = [
        json!({ "title": "" }),
        json!({ "title": "   " }),
        json!({ "title": too_long_title }),
        json!({ "title": "ok", "description": too_long_description }),
        json!({ "description": "no title" }),
        json!({ "title": 7 }),
    ];

    for body in bodies {
        let response = daemon.send(with_json(authed("POST", "/api/tickets"), &body)).await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(json_body(response).await["error"], "invalid_request");
    }

    let broken = axum::http::Request::builder()
        .method("POST")
        .uri("/api/tickets")
        .header("host", "localhost")
        .header("authorization", format!("Bearer {}", crate::support::TOKEN))
        .header("content-type", "application/json")
        .body(axum::body::Body::from("{not json"))
        .unwrap();
    let response = daemon.send(broken).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(json_body(response).await["error"], "invalid_request");

    // Nothing was created, so nothing was logged.
    assert!(activity_ids(&daemon).await.is_empty());
}

#[tokio::test]
async fn a_body_over_64_kib_is_refused() {
    let daemon = Daemon::new();
    let body = json!({ "title": "big", "description": "x".repeat(70 * 1024) });

    let response = daemon.send(with_json(authed("POST", "/api/tickets"), &body)).await;

    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json_body(response).await["error"], "payload_too_large");
}

#[tokio::test]
async fn an_unknown_ticket_is_a_404_everywhere() {
    let daemon = Daemon::new();

    for (method, uri) in [
        ("GET", "/api/tickets/99"),
        ("GET", "/api/tickets/abc"),
        ("GET", "/api/tickets/99/activity"),
    ] {
        let response = daemon.send(without_body(authed(method, uri))).await;

        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(json_body(response).await["error"], "not_found");
    }

    let moved = daemon
        .send(with_json(
            authed("POST", "/api/tickets/99/move"),
            &json!({ "station": "dev" }),
        ))
        .await;
    assert_eq!(moved.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_ticket_moves_to_any_station_and_each_move_is_logged() {
    let daemon = Daemon::new();
    daemon.create("Login form").await;

    // From the backlog straight to done, then back to spec: no order is enforced.
    for station in ["done", "spec"] {
        let response = daemon
            .send(with_json(
                authed("POST", "/api/tickets/1/move"),
                &json!({ "station": station }),
            ))
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(json_body(response).await["station"], station);
    }

    let log = json_body(
        daemon
            .send(without_body(authed("GET", "/api/tickets/1/activity")))
            .await,
    )
    .await;
    let rows = log["items"].as_array().unwrap();

    // Newest first: two moves, then the creation.
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["kind"], "ticket.moved");
    assert_eq!(rows[0]["data"], json!({ "from": "done", "to": "spec" }));
    assert_eq!(rows[0]["station"], "spec");
    assert_eq!(rows[0]["actor"], "user");
    assert_eq!(rows[0]["ticket_id"], 1);
    assert_eq!(rows[1]["data"], json!({ "from": "backlog", "to": "done" }));
    assert_eq!(rows[2]["kind"], "ticket.created");
    assert_eq!(rows[2]["data"], json!({}));
}

/// Moves ticket `id` to `station` over REST and returns the status and the body.
async fn move_ticket(daemon: &Daemon, id: i64, station: &str) -> (StatusCode, Value) {
    let response = daemon
        .send(with_json(
            authed("POST", &format!("/api/tickets/{id}/move")),
            &json!({ "station": station }),
        ))
        .await;

    (response.status(), json_body(response).await)
}

#[tokio::test]
async fn a_move_back_to_dev_starts_a_new_round_and_the_cap_refuses_the_move_past_it() {
    let daemon = Daemon::new();
    daemon.create("Rework me").await;

    // Forward moves do not raise the round.
    for station in ["dev", "test"] {
        let (status, ticket) = move_ticket(&daemon, 1, station).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(ticket["round"], 0, "{station}");
    }

    // The rework bounce test -> dev starts round r2 (stored 1) and logs it.
    let (status, ticket) = move_ticket(&daemon, 1, "dev").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ticket["station"], "dev");
    assert_eq!(ticket["round"], 1);

    let log = json_body(
        daemon
            .send(without_body(authed("GET", "/api/tickets/1/activity")))
            .await,
    )
    .await;
    let rows = log["items"].as_array().unwrap();
    assert_eq!(rows[0]["kind"], "ticket.moved");
    assert_eq!(rows[0]["round"], 1);
    assert_eq!(rows[0]["summary"], "Moved #1 from Test to Dev (round r2)");
    assert_eq!(rows[0]["data"], json!({ "from": "test", "to": "dev", "round": 1 }));

    // A job dispatched now runs the new round.
    let response = daemon
        .send(with_json(authed("POST", "/api/jobs"), &json!({ "ticket": 1 })))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let job = json_body(response).await;
    assert_eq!(job["key"], "#1/dev/r2");
    assert_eq!(job["round"], 1);

    // The second bounce reaches r3 (stored 2), the cap.
    move_ticket(&daemon, 1, "test").await;
    let (status, ticket) = move_ticket(&daemon, 1, "dev").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ticket["round"], 2);

    // Past the cap the move is a 409: the ticket stays where it is, its open job is not cancelled and nothing is
    // logged — the PM re-plans or escalates.
    move_ticket(&daemon, 1, "test").await;
    let response = daemon
        .send(with_json(authed("POST", "/api/jobs"), &json!({ "ticket": 1 })))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let before = activity_ids(&daemon).await;

    let (status, body) = move_ticket(&daemon, 1, "dev").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "conflict");
    assert_eq!(
        body["message"],
        "#1 is in round 3 of at most 3; the PM re-plans or escalates instead of moving it back to dev again"
    );

    let fetched = json_body(daemon.send(without_body(authed("GET", "/api/tickets/1"))).await).await;
    assert_eq!(fetched["station"], "test");
    assert_eq!(fetched["round"], 2);

    let job = json_body(daemon.send(without_body(authed("GET", "/api/jobs/2"))).await).await;
    assert_eq!(job["state"], "queued", "the refused move cancelled nothing");
    assert_eq!(activity_ids(&daemon).await, before, "the refused move logged nothing");
}

#[tokio::test]
async fn moving_to_the_current_station_is_a_no_op_without_a_row() {
    let daemon = Daemon::new();
    let created = daemon.create("Stay").await;
    let before = activity_ids(&daemon).await;

    let response = daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "backlog" }),
        ))
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_body(response).await, created);
    assert_eq!(activity_ids(&daemon).await, before);
}

#[tokio::test]
async fn an_unknown_station_is_refused() {
    let daemon = Daemon::new();
    daemon.create("Nowhere").await;

    let response = daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "limbo" }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(json_body(response).await["error"], "invalid_request");

    let listed = daemon
        .send(without_body(authed("GET", "/api/tickets?station=limbo")))
        .await;
    assert_eq!(listed.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_board_groups_tickets_by_station_in_train_order() {
    let daemon = Daemon::new();

    let empty = json_body(daemon.send(without_body(authed("GET", "/api/board"))).await).await;
    assert_eq!(empty["cursor"], 0);
    assert_eq!(empty["stations"].as_array().unwrap().len(), 11);

    daemon.create("First").await;
    daemon.create("Second").await;
    daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "dev" }),
        ))
        .await;

    let board = json_body(daemon.send(without_body(authed("GET", "/api/board"))).await).await;
    let stations = board["stations"].as_array().unwrap();

    let ids: Vec<&str> = stations.iter().map(|station| station["id"].as_str().unwrap()).collect();
    assert_eq!(ids, STATIONS);
    assert_eq!(stations[2]["label"], "Design");
    assert_eq!(stations[7]["label"], "Awaiting approval");
    assert_eq!(stations[10]["label"], "Cancelled");

    let titles = |index: usize| -> Vec<&str> {
        stations[index]["tickets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|ticket| ticket["title"].as_str().unwrap())
            .collect()
    };
    assert_eq!(titles(0), ["Second"]);
    assert_eq!(titles(3), ["First"]);

    // Two creations and one move: the newest activity row is the third.
    assert_eq!(board["cursor"], 3);

    // A board ticket is a summary: no description.
    assert!(stations[3]["tickets"][0].get("description").is_none());
    assert_eq!(stations[3]["tickets"][0]["round"], 0);
}

#[tokio::test]
async fn tickets_list_oldest_first_and_filter_by_station() {
    let daemon = Daemon::new();
    daemon.create("A").await;
    daemon.create("B").await;
    daemon.create("C").await;
    daemon
        .send(with_json(
            authed("POST", "/api/tickets/2/move"),
            &json!({ "station": "test" }),
        ))
        .await;

    let all = json_body(daemon.send(without_body(authed("GET", "/api/tickets"))).await).await;
    let titles: Vec<&str> = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["A", "B", "C"]);

    let tested = json_body(
        daemon
            .send(without_body(authed("GET", "/api/tickets?station=test")))
            .await,
    )
    .await;
    assert_eq!(tested["items"].as_array().unwrap().len(), 1);
    assert_eq!(tested["items"][0]["title"], "B");
}

#[tokio::test]
async fn the_theme_defaults_to_system_and_is_kept() {
    let daemon = Daemon::new();

    let initial = json_body(daemon.send(without_body(authed("GET", "/api/preferences"))).await).await;
    assert_eq!(initial, json!({ "theme": "system" }));

    let saved = daemon
        .send(with_json(
            authed("PUT", "/api/preferences"),
            &json!({ "theme": "dark" }),
        ))
        .await;
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(json_body(saved).await, json!({ "theme": "dark" }));

    let again = json_body(daemon.send(without_body(authed("GET", "/api/preferences"))).await).await;
    assert_eq!(again, json!({ "theme": "dark" }));

    let invalid = daemon
        .send(with_json(
            authed("PUT", "/api/preferences"),
            &json!({ "theme": "neon" }),
        ))
        .await;
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_version_names_the_daemon_and_the_protocol() {
    let daemon = Daemon::new();

    let version: Value = json_body(daemon.send(without_body(authed("GET", "/api/version"))).await).await;

    assert_eq!(version["name"], "harness-useful-kanban");
    assert_eq!(version["version"], harness_useful_kanban::VERSION);
    assert_eq!(version["protocol"], json!({ "major": 1, "minor": 0 }));
}

#[tokio::test]
async fn a_body_not_declared_as_json_is_refused_and_writes_nothing() {
    let daemon = Daemon::new();

    // A cross-site form or `no-cors` fetch can only send these without a preflight.
    for content_type in [None, Some("text/plain"), Some("application/x-www-form-urlencoded")] {
        let mut builder = authed("POST", "/api/tickets");
        if let Some(content_type) = content_type {
            builder = builder.header("content-type", content_type);
        }

        let request = builder.body(axum::body::Body::from(r#"{"title":"x"}"#)).unwrap();
        let response = daemon.send(request).await;

        assert_eq!(
            response.status(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "{content_type:?}"
        );
        assert_eq!(json_body(response).await["error"], "unsupported_media_type");
    }

    // A charset parameter is still JSON.
    let request = authed("POST", "/api/tickets")
        .header("content-type", "application/json; charset=utf-8")
        .body(axum::body::Body::from(r#"{"title":"x"}"#))
        .unwrap();
    assert_eq!(daemon.send(request).await.status(), StatusCode::CREATED);

    assert_eq!(activity_ids(&daemon).await.len(), 1);
}

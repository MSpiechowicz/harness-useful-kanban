//! Creating, reading, listing and moving tickets, the board, and the preferences.

use axum::http::StatusCode;
use axum::http::header::LOCATION;
use http_body_util::BodyExt;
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

async fn preferences(daemon: &Daemon) -> Value {
    json_body(daemon.send(without_body(authed("GET", "/api/preferences"))).await).await
}

async fn put_preferences(daemon: &Daemon, body: &Value) -> axum::http::Response<axum::body::Body> {
    daemon.send(with_json(authed("PUT", "/api/preferences"), body)).await
}

#[tokio::test]
async fn the_theme_defaults_to_system_and_is_kept() {
    let daemon = Daemon::new();

    assert_eq!(
        preferences(&daemon).await,
        json!({ "theme": "system", "board_view": "classic", "columns": {} })
    );

    let saved = put_preferences(&daemon, &json!({ "theme": "dark" })).await;
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(
        json_body(saved).await,
        json!({ "theme": "dark", "board_view": "classic", "columns": {} })
    );
    assert_eq!(
        preferences(&daemon).await,
        json!({ "theme": "dark", "board_view": "classic", "columns": {} })
    );

    let invalid = put_preferences(&daemon, &json!({ "theme": "neon" })).await;
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn board_view_updates_are_independent_and_invalid_updates_are_atomic() {
    let daemon = Daemon::new();
    let styles = json!({ "dev": { "icon": "code", "color": "blue" } });
    put_preferences(&daemon, &json!({ "theme": "dark", "columns": styles })).await;

    let saved = put_preferences(&daemon, &json!({ "board_view": "reactor" })).await;
    assert_eq!(saved.status(), StatusCode::OK);
    let expected = json!({ "theme": "dark", "board_view": "reactor", "columns": styles });
    assert_eq!(json_body(saved).await, expected);
    assert_eq!(preferences(&daemon).await, expected);

    let invalid = put_preferences(&daemon, &json!({ "theme": "light", "board_view": "unknown" })).await;
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    assert_eq!(preferences(&daemon).await, expected);

    put_preferences(&daemon, &json!({ "theme": "light" })).await;
    put_preferences(&daemon, &json!({ "columns": {} })).await;
    assert_eq!(
        preferences(&daemon).await,
        json!({ "theme": "light", "board_view": "reactor", "columns": {} })
    );

    put_preferences(&daemon, &json!({ "board_view": "classic" })).await;
    assert_eq!(preferences(&daemon).await["board_view"], "classic");
}

#[tokio::test]
async fn an_unknown_stored_board_view_falls_back_to_classic() {
    let daemon = Daemon::new();
    put_preferences(&daemon, &json!({ "board_view": "reactor" })).await;
    let conn = rusqlite::Connection::open(daemon.dir.path().join("kanban.sqlite3")).unwrap();
    let changed = conn
        .execute("UPDATE preferences SET value = 'future' WHERE key = 'board_view'", [])
        .unwrap();
    assert_eq!(changed, 1);
    assert_eq!(preferences(&daemon).await["board_view"], "classic");
}

#[tokio::test]
async fn column_styles_are_kept_replaced_and_survive_a_theme_only_update() {
    let daemon = Daemon::new();
    let styles = json!({
        "dev": { "icon": "circle-dot", "color": "yellow" },
        "done": { "icon": "circle-check", "color": "green" },
    });

    let saved = put_preferences(&daemon, &json!({ "theme": "light", "columns": styles })).await;
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(
        json_body(saved).await,
        json!({ "theme": "light", "board_view": "classic", "columns": styles })
    );
    assert_eq!(
        preferences(&daemon).await,
        json!({ "theme": "light", "board_view": "classic", "columns": styles })
    );

    // A theme-only update keeps the columns.
    put_preferences(&daemon, &json!({ "theme": "dark" })).await;
    assert_eq!(
        preferences(&daemon).await,
        json!({ "theme": "dark", "board_view": "classic", "columns": styles })
    );

    // Columns, when present, replace the whole map; an empty map resets every column.
    let replaced = json!({ "review": { "icon": "eye", "color": "blue" } });
    put_preferences(&daemon, &json!({ "theme": "dark", "columns": replaced })).await;
    assert_eq!(
        preferences(&daemon).await,
        json!({ "theme": "dark", "board_view": "classic", "columns": replaced })
    );

    put_preferences(&daemon, &json!({ "theme": "dark", "columns": {} })).await;
    assert_eq!(
        preferences(&daemon).await,
        json!({ "theme": "dark", "board_view": "classic", "columns": {} })
    );
}

#[tokio::test]
async fn a_bad_column_style_is_refused_and_changes_nothing() {
    let daemon = Daemon::new();
    let good = json!({ "dev": { "icon": "code", "color": "blue" } });

    put_preferences(&daemon, &json!({ "theme": "dark", "columns": good })).await;

    let bad = [
        json!({ "nowhere": { "icon": "code", "color": "blue" } }),
        json!({ "dev": { "icon": "skull", "color": "blue" } }),
        json!({ "dev": { "icon": "code", "color": "chartreuse" } }),
        json!({ "dev": { "icon": "code" } }),
    ];

    for columns in bad {
        let response = put_preferences(&daemon, &json!({ "theme": "light", "columns": columns })).await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{columns}");
    }

    assert_eq!(
        preferences(&daemon).await,
        json!({ "theme": "dark", "board_view": "classic", "columns": good })
    );
}

#[tokio::test]
async fn a_stored_column_style_that_is_no_longer_valid_is_dropped_on_read() {
    let daemon = Daemon::new();
    let good = json!({ "dev": { "icon": "code", "color": "blue" } });

    put_preferences(&daemon, &json!({ "theme": "dark", "columns": good })).await;

    let conn = rusqlite::Connection::open(daemon.dir.path().join("kanban.sqlite3")).unwrap();
    conn.execute(
        "UPDATE preferences SET value = ?1 WHERE key = 'columns'",
        [r#"{"dev":{"icon":"code","color":"blue"},"test":{"icon":"gone","color":"blue"},"nowhere":{"icon":"code","color":"blue"}}"#],
    )
    .unwrap();

    assert_eq!(
        preferences(&daemon).await,
        json!({ "theme": "dark", "board_view": "classic", "columns": good })
    );
}

async fn post_comment(daemon: &Daemon, ticket: i64, body: &Value) -> axum::http::Response<axum::body::Body> {
    daemon
        .send(with_json(
            authed("POST", &format!("/api/tickets/{ticket}/comments")),
            body,
        ))
        .await
}

async fn comments(daemon: &Daemon, uri: &str) -> Value {
    json_body(daemon.send(without_body(authed("GET", uri))).await).await
}

#[tokio::test]
async fn comments_are_stored_and_listed_oldest_first_in_pages() {
    let daemon = Daemon::new();
    daemon.create("Login form").await;
    daemon.create("Other").await;

    assert_eq!(
        comments(&daemon, "/api/tickets/1/comments").await,
        json!({ "items": [], "next_after": null })
    );

    let first = post_comment(&daemon, 1, &json!({ "body": "  First *note*  " })).await;
    assert_eq!(first.status(), StatusCode::CREATED);

    let first = json_body(first).await;
    assert_eq!(first["id"], 1);
    assert_eq!(first["ticket_id"], 1);
    assert_eq!(first["actor"], "user");
    assert_eq!(first["job_id"], Value::Null);
    assert_eq!(first["body"], "First *note*");
    assert!(first["at"].as_str().unwrap().ends_with('Z'));

    post_comment(&daemon, 1, &json!({ "body": "Second" })).await;
    post_comment(&daemon, 2, &json!({ "body": "On the other ticket" })).await;
    post_comment(&daemon, 1, &json!({ "body": "Third" })).await;

    let all = comments(&daemon, "/api/tickets/1/comments").await;
    let bodies: Vec<&str> = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|comment| comment["body"].as_str().unwrap())
        .collect();
    assert_eq!(bodies, ["First *note*", "Second", "Third"]);
    assert_eq!(all["next_after"], Value::Null);

    let page = comments(&daemon, "/api/tickets/1/comments?limit=2").await;
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(page["next_after"], 2);

    let rest = comments(&daemon, "/api/tickets/1/comments?after=2&limit=2").await;
    assert_eq!(rest["items"].as_array().unwrap().len(), 1);
    assert_eq!(rest["items"][0]["body"], "Third");
    assert_eq!(rest["next_after"], Value::Null);

    let zero = daemon
        .send(without_body(authed("GET", "/api/tickets/1/comments?limit=0")))
        .await;
    assert_eq!(zero.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_empty_or_too_long_comment_and_a_missing_ticket_are_refused() {
    let daemon = Daemon::new();
    daemon.create("Login form").await;

    for body in ["", "   \n\t "] {
        let response = post_comment(&daemon, 1, &json!({ "body": body })).await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body:?}");
    }

    let too_long = post_comment(&daemon, 1, &json!({ "body": "x".repeat(20_001) })).await;
    assert_eq!(too_long.status(), StatusCode::BAD_REQUEST);

    let longest = post_comment(&daemon, 1, &json!({ "body": "x".repeat(20_000) })).await;
    assert_eq!(longest.status(), StatusCode::CREATED);

    let missing_field = post_comment(&daemon, 1, &json!({})).await;
    assert_eq!(missing_field.status(), StatusCode::BAD_REQUEST);

    assert_eq!(
        post_comment(&daemon, 9, &json!({ "body": "Hi" })).await.status(),
        StatusCode::NOT_FOUND
    );

    let missing = daemon
        .send(without_body(authed("GET", "/api/tickets/9/comments")))
        .await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    // Only the one valid comment was stored.
    assert_eq!(
        comments(&daemon, "/api/tickets/1/comments").await["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_comment_is_logged_without_its_body_and_leaves_the_ticket_untouched() {
    let daemon = Daemon::new();
    daemon.create("Login form").await;
    daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "dev" }),
        ))
        .await;

    let before = json_body(daemon.send(without_body(authed("GET", "/api/tickets/1"))).await).await;

    post_comment(&daemon, 1, &json!({ "body": "A secret-free note" })).await;

    let after = json_body(daemon.send(without_body(authed("GET", "/api/tickets/1"))).await).await;
    assert_eq!(after, before, "a comment does not bump the ticket's updated_at");

    let activity = json_body(
        daemon
            .send(without_body(authed("GET", "/api/tickets/1/activity")))
            .await,
    )
    .await;
    let row = &activity["items"][0];

    assert_eq!(row["kind"], "comment.created");
    assert_eq!(row["actor"], "user");
    assert_eq!(row["ticket_id"], 1);
    assert_eq!(row["station"], "dev");
    assert_eq!(row["round"], 0);
    assert_eq!(row["summary"], "Commented on #1");
    assert_eq!(row["data"], json!({ "comment_id": 1 }));
    assert!(!row.to_string().contains("secret-free"));
}

#[tokio::test]
async fn a_new_comment_reaches_the_event_stream_as_comment_created_with_its_ticket() {
    let daemon = Daemon::new();
    daemon.create("Login form").await;

    let stream = daemon.send(without_body(authed("GET", "/api/events"))).await;
    assert_eq!(stream.status(), StatusCode::OK);
    let mut body = stream.into_body();

    post_comment(&daemon, 1, &json!({ "body": "Seen live" })).await;

    let mut received = String::new();
    let block = loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), body.frame())
            .await
            .expect("the stream went quiet")
            .expect("the stream ended")
            .unwrap();
        received.push_str(std::str::from_utf8(&frame.into_data().unwrap()).unwrap());

        if let Some(block) = received
            .split("\n\n")
            .find(|block| block.contains("event: comment.created"))
        {
            break block.to_owned();
        }
    };

    let data = block.lines().find_map(|line| line.strip_prefix("data:")).unwrap();
    let event: Value = serde_json::from_str(data.trim()).unwrap();

    assert_eq!(event["activity"]["kind"], "comment.created");
    assert_eq!(event["activity"]["data"], json!({ "comment_id": 1 }));
    assert_eq!(event["ticket"]["id"], 1);
    assert_eq!(event["ticket"]["title"], "Login form");
}

#[tokio::test]
async fn the_version_names_the_daemon_and_the_protocol() {
    let daemon = Daemon::new();

    let version: Value = json_body(daemon.send(without_body(authed("GET", "/api/version"))).await).await;

    assert_eq!(version["name"], "harness-useful-kanban");
    assert_eq!(version["version"], harness_useful_kanban::VERSION);
    assert_eq!(version["protocol"], json!({ "major": 1, "minor": 1 }));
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

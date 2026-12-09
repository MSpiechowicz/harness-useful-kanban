//! The append-only activity log and its paging.

use axum::http::StatusCode;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use rusqlite::Connection;
use serde_json::Value;

use crate::support::{Daemon, authed, json_body, request, text_body, without_body};

async fn page(daemon: &Daemon, query: &str) -> Value {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/activity{query}"))))
        .await;
    assert_eq!(response.status(), 200);

    json_body(response).await
}

fn ids(page: &Value) -> Vec<i64> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_i64().unwrap())
        .collect()
}

#[tokio::test]
async fn the_log_pages_newest_first_with_a_cursor() {
    let daemon = Daemon::new();
    for number in 0..120 {
        daemon.create(&format!("Ticket {number}")).await;
    }

    let first = page(&daemon, "").await;
    assert_eq!(first["items"].as_array().unwrap().len(), 50);
    assert_eq!(first["items"][0]["id"], 120);
    assert_eq!(first["next_before"], 71);

    let second = page(&daemon, "?before=71").await;
    assert_eq!(second["items"].as_array().unwrap().len(), 50);
    assert_eq!(second["items"][0]["id"], 70);
    assert_eq!(second["next_before"], 21);

    let third = page(&daemon, "?before=21").await;
    assert_eq!(third["items"].as_array().unwrap().len(), 20);
    assert_eq!(third["items"][19]["id"], 1);
    assert_eq!(third["next_before"], Value::Null);
}

#[tokio::test]
async fn the_page_size_is_capped_and_checked() {
    let daemon = Daemon::new();
    for number in 0..205 {
        daemon.create(&format!("Ticket {number}")).await;
    }

    assert_eq!(ids(&page(&daemon, "?limit=5").await).len(), 5);
    assert_eq!(ids(&page(&daemon, "?limit=1000").await).len(), 200);

    for bad in ["?limit=0", "?limit=-3", "?limit=lots", "?before=soon"] {
        let response = daemon
            .send(without_body(authed("GET", &format!("/api/activity{bad}"))))
            .await;

        assert_eq!(response.status(), 400, "{bad}");
    }
}

#[tokio::test]
async fn the_log_can_be_narrowed_to_one_ticket() {
    let daemon = Daemon::new();
    daemon.create("One").await;
    daemon.create("Two").await;

    let only_two = page(&daemon, "?ticket=2").await;

    assert_eq!(ids(&only_two), [2]);
    assert_eq!(only_two["items"][0]["ticket_id"], 2);
}

#[tokio::test]
async fn the_database_refuses_to_change_a_logged_row_and_leaves_deletes_to_the_retention_prune() {
    let daemon = Daemon::new();
    daemon.create("Logged").await;

    let conn = Connection::open(daemon.dir.path().join("kanban.sqlite3")).unwrap();

    // The update trigger stays; migration 020 dropped the delete trigger for the retention prune.
    let update = conn.execute("UPDATE activity SET summary = 'rewritten' WHERE id = 1", []);
    assert!(update.is_err());

    let summary: String = conn
        .query_row("SELECT summary FROM activity WHERE id = 1", [], |row| row.get(0))
        .unwrap();
    assert_ne!(summary, "rewritten");

    let delete = conn.execute("DELETE FROM activity WHERE id = 1", []);
    assert!(delete.is_ok());

    let left: i64 = conn
        .query_row("SELECT COUNT(*) FROM activity", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

async fn export(daemon: &Daemon, query: &str) -> (StatusCode, axum::http::HeaderMap, String) {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/activity/export{query}"))))
        .await;
    let status = response.status();
    let headers = response.headers().clone();

    (status, headers, text_body(response).await)
}

#[tokio::test]
async fn the_export_returns_every_row_oldest_first_as_json_by_default() {
    let daemon = Daemon::new();
    daemon.create("First").await;
    daemon.create("Second").await;

    let (status, headers, body) = export(&daemon, "").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[CONTENT_TYPE], "application/json; charset=utf-8");
    assert!(
        headers[CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment; filename=\"activity-")
    );
    assert!(headers[CONTENT_DISPOSITION].to_str().unwrap().ends_with(".json\""));

    let page: Value = serde_json::from_str(&body).unwrap();
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], 1);
    assert_eq!(items[1]["id"], 2);
    assert_eq!(items[0]["kind"], "ticket.created");
    assert_eq!(items[1]["summary"], "Created #2 \"Second\"");
}

#[tokio::test]
async fn the_export_renders_csv_with_a_header_and_escaped_cells() {
    let daemon = Daemon::new();
    let title = "Login, \"with extras\"";
    daemon.create(title).await;

    let (status, headers, body) = export(&daemon, "?format=csv").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[CONTENT_TYPE], "text/csv; charset=utf-8");
    assert!(headers[CONTENT_DISPOSITION].to_str().unwrap().ends_with(".csv\""));

    let lines: Vec<&str> = body.lines().collect();
    assert_eq!(lines[0], "id,at,ticket_id,kind,actor,station,round,summary,data");
    assert_eq!(lines.len(), 2);
    // The summary holds a comma and quotes, so its cell is quoted with the quotes doubled (RFC 4180).
    let summary = format!("Created #1 \"{title}\"");
    let escaped = format!("\"{}\"", summary.replace('"', "\"\""));
    assert!(lines[1].contains(&escaped), "expected {escaped} in {}", lines[1]);
    assert!(lines[1].starts_with("1,"), "{}", lines[1]);
    assert!(lines[1].ends_with(",{}"), "{}", lines[1]);
}

#[tokio::test]
async fn the_export_refuses_an_unknown_format_and_needs_the_token() {
    let daemon = Daemon::new();

    let (status, _, body) = export(&daemon, "?format=xml").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.contains("format must be json or csv"), "{body}");

    let response = daemon.send(without_body(request("GET", "/api/activity/export"))).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

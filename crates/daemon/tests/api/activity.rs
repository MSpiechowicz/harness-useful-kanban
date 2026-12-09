//! The append-only activity log and its paging.

use rusqlite::Connection;
use serde_json::Value;

use crate::support::{Daemon, authed, json_body, without_body};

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

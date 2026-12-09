//! The squad in the database: seeded from the config file when the database is fresh, then changed through the
//! API and re-imported from the TOML file — no restart.

use axum::http::StatusCode;
use harness_useful_kanban::events::EventHub;
use harness_useful_kanban::squad::{Harness, RoleConfig, Squad};
use harness_useful_kanban::store::{Actor, Store};
use serde_json::{Value, json};

use crate::support::{Daemon, authed, json_body, with_json};

/// A squad whose backend runs codex with gpt-5 and has two seats.
fn codex_backend() -> Squad {
    Squad {
        backend: RoleConfig {
            harness: Harness::Codex,
            model: Some("gpt-5".to_owned()),
            seats: 2,
            ..RoleConfig::default()
        },
        ..Squad::default()
    }
}

async fn get(daemon: &Daemon, uri: &str) -> (StatusCode, Value) {
    let response = daemon.send(crate::support::without_body(authed("GET", uri))).await;

    (response.status(), json_body(response).await)
}

async fn put(daemon: &Daemon, uri: &str, body: &Value) -> (StatusCode, Value) {
    let response = daemon.send(with_json(authed("PUT", uri), body)).await;

    (response.status(), json_body(response).await)
}

async fn post(daemon: &Daemon, uri: &str, body: &Value) -> (StatusCode, Value) {
    let response = daemon.send(with_json(authed("POST", uri), body)).await;

    (response.status(), json_body(response).await)
}

#[tokio::test]
async fn the_squad_is_seeded_from_the_config_only_while_the_database_is_empty() {
    let daemon = Daemon::with_squad(codex_backend());

    // Fresh database: the seed landed.
    let (_, squad) = get(&daemon, "/api/squad").await;
    assert_eq!(squad["roles"][4]["harness"], "codex");
    assert_eq!(squad["roles"][4]["model"], "gpt-5");
    assert_eq!(squad["roles"][4]["seats"].as_array().unwrap().len(), 2);

    // A change through the store persists.
    let mut other = Squad::default();
    other.tester.model = Some("gemini-3".to_owned());
    daemon
        .state
        .store
        .replace_squad(Actor::User, other.clone())
        .await
        .unwrap();

    // Reopening with a different seed does not overwrite it: the database is the source of truth now.
    let reopened = Store::open(
        &daemon.dir.path().join("kanban.sqlite3"),
        EventHub::new(),
        codex_backend(),
        harness_useful_kanban::project::Project::default(),
    )
    .unwrap();
    let (_, squad) = get(&daemon, "/api/squad").await;
    let status = reopened.squad().await.unwrap();

    assert_eq!(squad["roles"][6]["model"], "gemini-3");
    assert_eq!(status.roles[6].model.as_deref(), Some("gemini-3"));
    assert_eq!(
        status.roles[4].harness, "claude",
        "the reopen seed did not overwrite the table"
    );
}

#[tokio::test]
async fn put_replaces_the_squad_and_a_new_job_uses_it_without_a_restart() {
    use harness_useful_kanban_protocol::Station;

    let daemon = Daemon::new();
    let ticket = daemon.create("A ticket").await["id"].as_i64().unwrap();
    daemon
        .state
        .store
        .move_ticket(Actor::User, ticket, Station::Dev)
        .await
        .unwrap();

    // Before: the default claude backend.
    let (status, job) = post(&daemon, "/api/jobs", &json!({ "ticket": ticket })).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(job["harness"], "claude");

    // Replace the squad through the API: backend becomes codex/gpt-5 with two seats.
    let (status, squad) = put(
        &daemon,
        "/api/squad",
        &json!({ "backend": { "harness": "codex", "model": "gpt-5", "seats": 2 } }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{squad}");
    assert_eq!(squad["roles"][4]["harness"], "codex");
    assert_eq!(squad["roles"][4]["model"], "gpt-5");
    assert_eq!(squad["roles"][4]["seats"].as_array().unwrap().len(), 2);

    // A new ticket's job is queued with the new config — no restart.
    let second = daemon.create("Another").await["id"].as_i64().unwrap();
    daemon
        .state
        .store
        .move_ticket(Actor::User, second, Station::Dev)
        .await
        .unwrap();
    let (_, job) = post(&daemon, "/api/jobs", &json!({ "ticket": second })).await;

    assert_eq!(job["harness"], "codex");
    assert_eq!(job["model"], "gpt-5");

    // The change is in the activity log.
    let (_, activity) = get(&daemon, "/api/activity").await;
    let kinds: Vec<&str> = activity["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["kind"].as_str().unwrap())
        .collect();

    assert!(kinds.contains(&"squad.updated"), "{kinds:?}");
}

#[tokio::test]
async fn an_invalid_squad_is_a_400_and_changes_nothing() {
    let daemon = Daemon::new();

    let (status, body) = put(&daemon, "/api/squad", &json!({ "backend": { "seats": 99 } })).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["message"].as_str().unwrap().contains("squad.backend.seats"),
        "{body}"
    );

    let (_, squad) = get(&daemon, "/api/squad").await;
    assert_eq!(squad["roles"][4]["seats"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_job_is_claimed_only_by_a_runner_whose_labels_cover_the_roles_requires() {
    use harness_useful_kanban_protocol::RuntimeKind;

    let mut squad = Squad::default();
    squad.backend.requires = vec!["gpu".to_owned()];
    let daemon = Daemon::with_squad(squad);
    let store = &daemon.state.store;

    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;

    // No labels: the job waits.
    assert!(
        store
            .claim_next(&[Harness::Claude], &[RuntimeKind::Process], &[], None)
            .await
            .unwrap()
            .is_none()
    );
    // A different label does not help either.
    assert!(
        store
            .claim_next(
                &[Harness::Claude],
                &[RuntimeKind::Process],
                &["gemini-login".to_owned()],
                None,
            )
            .await
            .unwrap()
            .is_none()
    );
    // The required label takes it.
    let taken = store
        .claim_next(
            &[Harness::Claude],
            &[RuntimeKind::Process],
            &["gpu".to_owned(), "extra".to_owned()],
            None,
        )
        .await
        .unwrap()
        .unwrap();

    assert_eq!(taken.seat.as_deref(), Some("backend-1"));

    // The squad status shows what the role requires.
    let (_, status) = get(&daemon, "/api/squad").await;
    assert_eq!(status["roles"][4]["requires"], json!(["gpu"]));

    // And the API can set requires; an invalid label is a 400.
    let (status, _) = put(&daemon, "/api/squad", &json!({ "tester": { "requires": ["gpu"] } })).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = put(&daemon, "/api/squad", &json!({ "tester": { "requires": ["-gpu"] } })).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["message"].as_str().unwrap().contains("squad.tester.requires"),
        "{body}"
    );
}

async fn ticket_at(daemon: &Daemon, station: &str) -> i64 {
    let id = daemon.create("A ticket").await["id"].as_i64().unwrap();
    let (status, _) = post(
        daemon,
        &format!("/api/tickets/{id}/move"),
        &json!({ "station": station }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    id
}

async fn dispatch(daemon: &Daemon, ticket: i64) -> Value {
    let (status, job) = post(daemon, "/api/jobs", &json!({ "ticket": ticket })).await;
    assert_eq!(status, StatusCode::CREATED, "{job}");

    job
}

#[tokio::test]
async fn limits_set_through_the_api_reach_the_queued_job() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;

    let (status, squad) = put(
        &daemon,
        "/api/squad",
        &json!({ "backend": { "limits": { "timeout_secs": 600, "max_cost_usd": 0.5 } } }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{squad}");
    assert_eq!(
        squad["roles"][4]["limits"],
        json!({ "timeout_secs": 600, "max_cost_usd": 0.5 })
    );

    let (_, job) = post(&daemon, "/api/jobs", &json!({ "ticket": ticket })).await;
    assert_eq!(job["limits"], json!({ "timeout_secs": 600, "max_cost_usd": 0.5 }));

    // An invalid budget is a 400 and changes nothing.
    let (status, body) = put(
        &daemon,
        "/api/squad",
        &json!({ "backend": { "limits": { "max_cost_usd": -1.0 } } }),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["message"].as_str().unwrap().contains("squad.backend.limits"),
        "{body}"
    );
}

#[tokio::test]
async fn post_import_reads_the_squad_tables_from_the_config_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[squad.backend]\nharness = \"codex\"\nmodel = \"gpt-5\"\n").unwrap();

    let daemon = Daemon::configured(Squad::default(), move |state| {
        state.with_config_file(Some(path.clone()))
    });

    let (status, squad) = post(&daemon, "/api/squad/import", &json!({})).await;

    assert_eq!(status, StatusCode::OK, "{squad}");
    assert_eq!(squad["roles"][4]["harness"], "codex");
    assert_eq!(squad["roles"][4]["model"], "gpt-5");

    // Without a config file there is nothing to import.
    let bare = Daemon::new();
    let (status, _) = post(&bare, "/api/squad/import", &json!({})).await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_role_env_of_secret_references_is_stored_shown_and_copied_into_new_jobs() {
    let mut squad = Squad::default();
    squad.backend.env = std::collections::BTreeMap::from([
        ("DATABASE_URL".to_owned(), "op://Dev/app-db/url".to_owned()),
        ("STRIPE_KEY".to_owned(), "vault://kv/app/stripe#key".to_owned()),
    ]);
    let daemon = Daemon::with_squad(squad);

    // The squad status shows the references (never values).
    let (_, status) = get(&daemon, "/api/squad").await;
    assert_eq!(
        status["roles"][4]["env"],
        json!({ "DATABASE_URL": "op://Dev/app-db/url", "STRIPE_KEY": "vault://kv/app/stripe#key" })
    );

    // A job queued for the role carries the references.
    let ticket = ticket_at(&daemon, "dev").await;
    let job = dispatch(&daemon, ticket).await;
    assert_eq!(
        job["env"],
        json!({ "DATABASE_URL": "op://Dev/app-db/url", "STRIPE_KEY": "vault://kv/app/stripe#key" })
    );

    // The API can set env; an invalid name or reference is a 400 and changes nothing.
    let (status, _) = put(
        &daemon,
        "/api/squad",
        &json!({ "tester": { "env": { "ADMIN_PASS": "dotenv://.env.test#ADMIN_PASS" } } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, status) = get(&daemon, "/api/squad").await;
    assert_eq!(
        status["roles"][6]["env"],
        json!({ "ADMIN_PASS": "dotenv://.env.test#ADMIN_PASS" })
    );

    let (status, body) = put(
        &daemon,
        "/api/squad",
        &json!({ "tester": { "env": { "1BAD": "env://X" } } }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["message"].as_str().unwrap().contains("squad.tester.env"), "{body}");

    let (status, body) = put(&daemon, "/api/squad", &json!({ "tester": { "env": { "KEY": "-no" } } })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["message"].as_str().unwrap().contains("squad.tester.env"), "{body}");
}

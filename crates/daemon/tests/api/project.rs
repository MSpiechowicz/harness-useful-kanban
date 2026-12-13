//! `GET` and `PUT /api/project` and `POST /api/project/import`: the project lives in the database (migration 017),
//! seeded from the config file when the database is fresh, then changed through the API without a restart. Also
//! `GET /api/data`: the Settings → Data page.

use std::path::PathBuf;

use axum::http::StatusCode;
use harness_useful_kanban::events::EventHub;
use harness_useful_kanban::project::Project;
use harness_useful_kanban::squad::Squad;
use harness_useful_kanban::store::Store;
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

async fn post(daemon: &Daemon, uri: &str, body: &Value) -> (StatusCode, Value) {
    let response = daemon.send(with_json(authed("POST", uri), body)).await;

    (response.status(), json_body(response).await)
}

#[tokio::test]
async fn the_project_is_shown_with_its_defaults_and_no_config_file() {
    let daemon = Daemon::new();

    let (status, body) = get(&daemon, "/api/project").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], 1);
    assert_eq!(body["name"], "default");
    assert_eq!(body["clone"], false);
    assert_eq!(body["repo"], Value::Null);
    assert_eq!(body["base_ref"], "HEAD");
    assert_eq!(body["remote"], "origin");
    assert_eq!(body["base_branch"], "main");
    assert_eq!(body["secrets"], serde_json::json!([]));
    assert_eq!(body["config_file"], Value::Null);
}

#[tokio::test]
async fn the_project_shows_the_repo_and_secret_names_it_runs_with() {
    let project = Project {
        repo: Some(PathBuf::from("/home/me/app")),
        secrets: vec!["op://Dev/app-db/url".to_owned()],
        ..Project::default()
    };
    let daemon = Daemon::configured(Squad::default(), |state| {
        state
            .with_project(project)
            .with_config_file(Some(PathBuf::from("/home/me/.config/harness/config.toml")))
    });

    let (status, body) = get(&daemon, "/api/project").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["repo"], "/home/me/app");
    assert_eq!(body["secrets"], serde_json::json!(["op://Dev/app-db/url"]));
    assert_eq!(body["config_file"], "/home/me/.config/harness/config.toml");
}

#[tokio::test]
async fn the_project_and_data_endpoints_need_the_token() {
    let daemon = Daemon::new();

    for uri in ["/api/project", "/api/data"] {
        let response = daemon.send(without_body(request("GET", uri))).await;

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }
}

#[tokio::test]
async fn put_replaces_the_project_logs_it_and_the_daemon_runs_with_it() {
    let daemon = Daemon::new();
    let repo = tempfile::TempDir::new().unwrap();
    let repo_path = repo.path().display().to_string();

    let (status, body) = put(
        &daemon,
        "/api/project",
        &json!({
            "repo": repo_path,
            "base_ref": "v9",
            "remote": "upstream",
            "base_branch": "trunk",
            "secrets": ["op://Dev/app-db/url"],
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["repo"], repo_path);
    assert_eq!(body["base_ref"], "v9");
    assert_eq!(body["remote"], "upstream");
    assert_eq!(body["base_branch"], "trunk");
    assert_eq!(body["secrets"], json!(["op://Dev/app-db/url"]));
    assert_eq!(body["forge"], "plain");

    // The GET shows it, the running copy and the database hold it.
    let (_, shown) = get(&daemon, "/api/project").await;
    assert_eq!(shown["base_ref"], "v9");
    assert_eq!(daemon.state.project().base_ref, "v9");
    assert_eq!(daemon.state.project().repo, Some(PathBuf::from(&repo_path)));
    assert_eq!(daemon.state.store.project().await.unwrap().remote, "upstream");

    // The change is in the activity log, naming the fields that changed.
    let (_, activity) = get(&daemon, "/api/activity").await;
    let updated = activity["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "project.updated")
        .expect("a project.updated row");
    assert_eq!(updated["actor"], "user");
    let changed: Vec<&str> = updated["data"]["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.as_str().unwrap())
        .collect();
    assert_eq!(changed, ["repo", "base_ref", "remote", "base_branch", "secrets"]);
}

#[tokio::test]
async fn an_invalid_project_is_a_400_and_changes_nothing() {
    let daemon = Daemon::new();

    // A relative repo path.
    let (status, body) = put(&daemon, "/api/project", &json!({ "repo": "app" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["message"].as_str().unwrap().contains("project.repo"), "{body}");

    // Forge keys on the plain forge.
    let (status, body) = put(&daemon, "/api/project", &json!({ "forge": "plain", "slug": "me/app" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["message"].as_str().unwrap().contains("API"), "{body}");

    // An API forge without a token.
    let (status, body) = put(&daemon, "/api/project", &json!({ "forge": "github", "slug": "me/app" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["message"].as_str().unwrap().contains("project.token"), "{body}");

    // Nothing changed: the defaults are still there and no activity row was written.
    let (_, shown) = get(&daemon, "/api/project").await;
    assert_eq!(shown["repo"], Value::Null);
    assert_eq!(shown["base_ref"], "HEAD");
    let (_, activity) = get(&daemon, "/api/activity").await;
    assert!(
        !activity["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "project.updated"),
        "{activity}"
    );
}

#[tokio::test]
async fn put_rebuilds_the_forge_from_the_new_project() {
    let daemon = Daemon::new();
    assert_eq!(daemon.state.forge().name(), "plain");

    let (status, body) = put(
        &daemon,
        "/api/project",
        &json!({ "forge": "github", "slug": "me/app", "token": "env://GITHUB_TOKEN", "reviewers": ["alice"] }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["forge"], "github");
    assert_eq!(body["slug"], "me/app");
    assert_eq!(body["token"], "env://GITHUB_TOKEN");
    assert_eq!(body["api"], "https://api.github.com");
    assert_eq!(body["reviewers"], json!(["alice"]));
    assert_eq!(daemon.state.forge().name(), "github", "the forge was rebuilt");

    // Back to plain.
    let (status, body) = put(&daemon, "/api/project", &json!({ "forge": "plain" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(daemon.state.forge().name(), "plain");
    assert!(body.get("slug").is_none(), "plain takes no slug: {body}");
}

#[tokio::test]
async fn the_project_is_seeded_from_the_config_only_while_the_database_is_empty() {
    let dir = tempfile::TempDir::new().unwrap();
    let seed = Project {
        repo: Some(dir.path().join("app")),
        base_ref: "from-config".to_owned(),
        ..Project::default()
    };

    // Fresh database: the seed landed.
    let store = Store::open(
        &dir.path().join("kanban.sqlite3"),
        EventHub::new(),
        Squad::default(),
        seed.clone(),
    )
    .unwrap();
    assert_eq!(
        store.project().await.unwrap(),
        Project { id: 1, ..seed.clone() },
        "the seed became project 1"
    );

    // A change through the store persists.
    let changed = Project {
        base_ref: "from-api".to_owned(),
        ..Project::default()
    };
    store
        .replace_project(
            harness_useful_kanban::store::Actor::User,
            serde_json::from_value(json!({ "base_ref": "from-api" })).unwrap(),
        )
        .await
        .unwrap();

    // Reopening with a different seed does not overwrite it: the database is the source of truth now.
    let reopened = Store::open(
        &dir.path().join("kanban.sqlite3"),
        EventHub::new(),
        Squad::default(),
        Project {
            base_ref: "from-config-again".to_owned(),
            ..Project::default()
        },
    )
    .unwrap();
    assert_eq!(
        reopened.project().await.unwrap().base_ref,
        "from-api",
        "the reopen seed did not overwrite the table"
    );
    assert_ne!(changed.base_ref, "from-config");
}

#[tokio::test]
async fn post_import_reads_the_project_table_from_the_config_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let repo = dir.path().join("app");
    std::fs::create_dir(&repo).unwrap();
    let path = dir.path().join("config.toml");
    // A Windows path's backslashes are escape starts in a TOML basic string — escape them (and any quote).
    let repo_toml = repo.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
    std::fs::write(
        &path,
        format!("[project]\nrepo = \"{repo_toml}\"\nbase_ref = \"v9\"\nsecrets = [\"env://APP_KEY\"]\n"),
    )
    .unwrap();

    let daemon = Daemon::configured(Squad::default(), move |state| {
        state.with_config_file(Some(path.clone()))
    });

    let (status, body) = post(&daemon, "/api/project/import", &json!({})).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["repo"], repo.display().to_string());
    assert_eq!(body["base_ref"], "v9");
    assert_eq!(body["secrets"], json!(["env://APP_KEY"]));
    assert_eq!(daemon.state.project().base_ref, "v9", "the running copy was swapped");

    // Without a config file there is nothing to import.
    let bare = Daemon::new();
    let (status, _) = post(&bare, "/api/project/import", &json!({})).await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_project_endpoint_needs_the_token_for_writes_too() {
    let daemon = Daemon::new();

    for (method, uri) in [("PUT", "/api/project"), ("POST", "/api/project/import")] {
        let response = daemon.send(with_json(request(method, uri), &json!({}))).await;

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
}

#[tokio::test]
async fn the_data_endpoint_names_the_files_in_the_data_dir() {
    let daemon = Daemon::new();
    let data_dir = daemon.dir.path();

    let (status, body) = get(&daemon, "/api/data").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data_dir"], data_dir.display().to_string());
    assert_eq!(body["database"], data_dir.join("kanban.sqlite3").display().to_string());
    assert_eq!(body["token_file"], data_dir.join("token").display().to_string());
    assert_eq!(body["config_file"], Value::Null);
    assert_eq!(body["database_kind"], "local");
    assert_eq!(body["database_reachable"], true);
}

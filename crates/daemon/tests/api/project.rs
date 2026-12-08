//! `GET /api/project` and `GET /api/data`: the Settings pages' read-only views of the daemon's settings and
//! files.

use std::path::PathBuf;

use axum::http::StatusCode;
use harness_useful_kanban::project::Project;
use harness_useful_kanban::squad::Squad;
use serde_json::Value;

use crate::support::{Daemon, authed, json_body, request, without_body};

async fn get(daemon: &Daemon, uri: &str) -> (StatusCode, Value) {
    let response = daemon.send(without_body(authed("GET", uri))).await;

    (response.status(), json_body(response).await)
}

#[tokio::test]
async fn the_project_is_shown_with_its_defaults_and_no_config_file() {
    let daemon = Daemon::new();

    let (status, body) = get(&daemon, "/api/project").await;

    assert_eq!(status, StatusCode::OK, "{body}");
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
async fn the_data_endpoint_names_the_files_in_the_data_dir() {
    let daemon = Daemon::new();
    let data_dir = daemon.dir.path();

    let (status, body) = get(&daemon, "/api/data").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data_dir"], data_dir.display().to_string());
    assert_eq!(body["database"], data_dir.join("kanban.sqlite3").display().to_string());
    assert_eq!(body["token_file"], data_dir.join("token").display().to_string());
    assert_eq!(body["config_file"], Value::Null);
}

//! Many projects (migration 022): `/api/projects`, the project a ticket belongs to, and the forge flow per project —
//! a clone project (an API forge with no local checkout, the runner clones it) opens its PR without pushing, and
//! two projects each send their tickets' PRs to their own forge.

use std::path::Path;
use std::sync::Arc;

use axum::http::StatusCode;
use harness_useful_kanban::forge::{self, Forge, flow};
use harness_useful_kanban::project::{ApiForgeProject, ForgeKind, Project};
use harness_useful_kanban::store::JobOutcome;
use harness_useful_kanban_protocol::RuntimeKind;
use serde_json::{Value, json};

use crate::forge_github::{MockGh, Shared, git, mock_github, move_to, repo_with_remote, ticket};
use crate::support::{Daemon, authed, json_body, with_json, without_body};
use crate::webhooks::{github_webhook, hmac_sha256_hex};

async fn call(daemon: &Daemon, method: &str, uri: &str, body: Option<&Value>) -> (StatusCode, Value) {
    let builder = authed(method, uri);
    let request = match body {
        Some(body) => with_json(builder, body),
        None => without_body(builder),
    };
    let response = daemon.send(request).await;
    let status = response.status();

    if status == StatusCode::NO_CONTENT {
        return (status, Value::Null);
    }

    (status, json_body(response).await)
}

/// Adds a project through the API; panics unless it is created.
async fn add_project(daemon: &Daemon, body: Value) -> Value {
    let (status, created) = call(daemon, "POST", "/api/projects", Some(&body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");

    created
}

/// A project on GitHub with no local checkout: the runner clones `o/r`.
fn clone_project(name: &str) -> Value {
    json!({ "name": name, "forge": "github", "slug": "o/r", "token": "env://TEST_GH_TOKEN", "reviewers": ["alice"] })
}

/// The github forge of a project against the mock API at `api`, with a fake environment for the token and the
/// webhook secret `hook`.
fn mock_forge(api: &str, hook: Option<(&'static str, &'static str)>) -> Arc<dyn Forge> {
    let project = Project {
        forge: ForgeKind::GitHub(ApiForgeProject {
            solo_approval: None,
            slug: "o/r".to_owned(),
            token: "env://TEST_GH_TOKEN".to_owned(),
            api: api.to_owned(),
            reviewers: vec!["alice".to_owned()],
            webhook_secret: hook.map(|(name, _)| format!("env://{name}")),
        }),
        ..Project::default()
    };

    forge::build(
        &project,
        Arc::new(move |name| match name {
            "TEST_GH_TOKEN" => Some("test-token".to_owned()),
            _ => hook
                .filter(|(hook, _)| *hook == name)
                .map(|(_, secret)| secret.to_owned()),
        }),
    )
}

/// Creates a ticket in `project`, moves it to dev, runs a job on it to done and returns the ticket id. With a
/// `repo` the job's branch gets a real commit there, as a local runner would leave it.
async fn ticket_with_finished_job(daemon: &Daemon, project: i64, repo: Option<&Path>) -> i64 {
    let (status, created) = call(
        daemon,
        "POST",
        "/api/tickets",
        Some(&json!({ "title": "Do the thing", "project": project })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_i64().unwrap();

    let (status, moved) = move_to(daemon, id, "dev").await;
    assert_eq!(status, StatusCode::OK, "{moved}");

    let (status, queued) = call(daemon, "POST", "/api/jobs", Some(&json!({ "ticket": id }))).await;
    assert_eq!(status, StatusCode::CREATED, "{queued}");

    let claimed = daemon
        .state
        .store
        .claim_next(
            &harness_useful_kanban::squad::Harness::ALL,
            &[RuntimeKind::Process],
            &[],
            None,
        )
        .await
        .unwrap()
        .expect("a job waits");
    let branch = claimed.branch.clone().unwrap();

    let head = match repo {
        Some(repo) => {
            git(repo, &["checkout", "--quiet", "-b", &branch]);
            std::fs::write(repo.join(format!("{id}.txt")), "done\n").unwrap();
            git(repo, &["add", "."]);
            git(repo, &["commit", "--quiet", "-m", "the work"]);
            let head = git(repo, &["rev-parse", "HEAD"]);
            git(repo, &["checkout", "--quiet", "main"]);

            head
        }
        None => "c".repeat(40),
    };

    daemon
        .state
        .store
        .finish_job(
            claimed.id,
            JobOutcome::Done {
                summary: "Done.".to_owned(),
                head,
                usage: None,
            },
        )
        .await
        .unwrap();

    id
}

#[tokio::test]
async fn the_list_starts_with_the_default_project() {
    let daemon = Daemon::new();

    let (status, body) = call(&daemon, "GET", "/api/projects", None).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let projects = body.as_array().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0]["id"], 1);
    assert_eq!(projects[0]["name"], "default");
    assert_eq!(projects[0]["forge"], "plain");
    assert_eq!(projects[0]["clone"], false);
    assert_eq!(projects[0]["repo"], Value::Null);
    assert_eq!(projects[0]["base_branch"], "main");
}

#[tokio::test]
async fn a_project_is_created_read_replaced_and_deleted() {
    let daemon = Daemon::new();
    let repo = tempfile::TempDir::new().unwrap();
    let repo_path = repo.path().display().to_string();

    let response = daemon
        .send(with_json(
            authed("POST", "/api/projects"),
            &json!({ "name": "  Shop ", "repo": repo_path, "base_branch": "trunk" }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()["location"], "/api/projects/2");
    let created = json_body(response).await;
    assert_eq!(created["id"], 2);
    assert_eq!(created["name"], "Shop", "the name is trimmed");
    assert_eq!(created["repo"], repo_path);
    assert_eq!(created["base_branch"], "trunk");
    assert_eq!(created["clone"], false);

    // The list holds both, in id order, and the one by id is the same.
    let (_, list) = call(&daemon, "GET", "/api/projects", None).await;
    let names: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["default", "Shop"]);
    assert_eq!(call(&daemon, "GET", "/api/projects/2", None).await.1, created);
    assert_eq!(daemon.state.project_by_id(2).unwrap().base_branch, "trunk");

    // PUT replaces the whole project: what is left out gets its default, except the name, which stays.
    let (status, replaced) = call(&daemon, "PUT", "/api/projects/2", Some(&json!({ "repo": repo_path }))).await;
    assert_eq!(status, StatusCode::OK, "{replaced}");
    assert_eq!(replaced["name"], "Shop");
    assert_eq!(replaced["base_branch"], "main");
    assert_eq!(
        daemon.state.project_by_id(2).unwrap().base_branch,
        "main",
        "the running copy was swapped"
    );

    let (status, renamed) = call(
        &daemon,
        "PUT",
        "/api/projects/2",
        Some(&json!({ "name": "Webshop", "repo": repo_path })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["name"], "Webshop");

    // The activity log has the three changes, naming the project.
    let (_, activity) = call(&daemon, "GET", "/api/activity", None).await;
    let rows: Vec<&Value> = activity["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"].as_str().unwrap().starts_with("project."))
        .collect();
    let kinds: Vec<&str> = rows.iter().rev().map(|row| row["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["project.created", "project.updated", "project.updated"]);
    assert_eq!(rows[0]["data"]["id"], 2);
    assert_eq!(rows[0]["data"]["name"], "Webshop");
    assert_eq!(rows[0]["data"]["changed"], json!(["name"]));
    assert_eq!(rows[0]["actor"], "user");

    // DELETE answers 204 and the project is gone.
    let (status, _) = call(&daemon, "DELETE", "/api/projects/2", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        call(&daemon, "GET", "/api/projects/2", None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(daemon.state.projects().len(), 1);

    let (_, activity) = call(&daemon, "GET", "/api/activity", None).await;
    assert_eq!(activity["items"][0]["kind"], "project.deleted");
    assert_eq!(activity["items"][0]["data"], json!({ "id": 2, "name": "Webshop" }));
}

#[tokio::test]
async fn an_invalid_project_is_a_400_and_a_missing_one_a_404() {
    let daemon = Daemon::new();
    let repo = tempfile::TempDir::new().unwrap();
    let repo_path = repo.path().display().to_string();
    add_project(&daemon, json!({ "name": "Shop", "repo": repo_path })).await;

    for (body, wanted) in [
        // The plain forge needs a repo; only an API forge may go without.
        (json!({ "name": "No repo" }), "project.repo"),
        (json!({ "name": "", "repo": repo_path }), "project.name"),
        (json!({ "name": "x".repeat(65), "repo": repo_path }), "project.name"),
        (json!({ "name": "Shop", "repo": repo_path }), "exists already"),
        (json!({ "name": "Rel", "repo": "app" }), "project.repo"),
        (
            json!({ "name": "Bad", "forge": "github", "slug": "o/r" }),
            "project.token",
        ),
    ] {
        let (status, error) = call(&daemon, "POST", "/api/projects", Some(&body)).await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {error}");
        assert!(error["message"].as_str().unwrap().contains(wanted), "{body}: {error}");
    }

    let (status, _) = call(&daemon, "PUT", "/api/projects/9", Some(&json!({ "repo": repo_path }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        call(&daemon, "GET", "/api/projects/9", None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&daemon, "DELETE", "/api/projects/9", None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&daemon, "GET", "/api/projects/nope", None).await.0,
        StatusCode::NOT_FOUND
    );

    // A taken name is refused on update too, and nothing changed.
    let (status, _) = call(
        &daemon,
        "PUT",
        "/api/projects/2",
        Some(&json!({ "name": "default", "repo": repo_path })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(daemon.state.project_by_id(2).unwrap().name, "Shop");
}

#[tokio::test]
async fn an_api_forge_project_with_no_repo_is_a_clone_project() {
    let daemon = Daemon::new();

    let created = add_project(&daemon, clone_project("Cloned")).await;

    assert_eq!(created["clone"], true);
    assert_eq!(created["repo"], Value::Null);
    assert_eq!(created["forge"], "github");
    assert_eq!(created["slug"], "o/r");

    // The name defaults to the slug.
    let unnamed = add_project(
        &daemon,
        json!({ "forge": "gitea", "slug": "me/site", "token": "env://T", "api": "https://codeberg.org/api/v1" }),
    )
    .await;
    assert_eq!(unnamed["name"], "me/site");
    assert_eq!(unnamed["clone"], true);

    // With a local repo the same forge is not cloned.
    let repo = tempfile::TempDir::new().unwrap();
    let local = add_project(
        &daemon,
        json!({ "name": "Local", "repo": repo.path().display().to_string(), "forge": "github", "slug": "o/l", "token": "env://T" }),
    )
    .await;
    assert_eq!(local["clone"], false);
}

#[tokio::test]
async fn a_project_with_tickets_cannot_be_deleted() {
    let daemon = Daemon::new();
    let created = add_project(&daemon, clone_project("Cloned")).await;
    let id = created["id"].as_i64().unwrap();

    let (status, ticket) = call(
        &daemon,
        "POST",
        "/api/tickets",
        Some(&json!({ "title": "Work", "project": id })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ticket}");

    let (status, error) = call(&daemon, "DELETE", &format!("/api/projects/{id}"), None).await;

    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert!(error["message"].as_str().unwrap().contains("1 ticket"), "{error}");
    assert_eq!(
        call(&daemon, "GET", &format!("/api/projects/{id}"), None).await.0,
        StatusCode::OK
    );
    assert_eq!(daemon.state.projects().len(), 2, "it still runs");

    // The default project has the tickets made without a project.
    daemon.create("Ordinary").await;
    let (status, _) = call(&daemon, "DELETE", "/api/projects/1", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn the_project_routes_need_the_token() {
    let daemon = Daemon::new();

    for (method, uri) in [
        ("GET", "/api/projects"),
        ("POST", "/api/projects"),
        ("GET", "/api/projects/1"),
        ("PUT", "/api/projects/1"),
        ("DELETE", "/api/projects/1"),
    ] {
        let response = daemon
            .send(with_json(crate::support::request(method, uri), &json!({})))
            .await;

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
}

#[tokio::test]
async fn a_ticket_belongs_to_the_project_it_is_made_in_and_to_the_default_one_when_none_is_named() {
    let daemon = Daemon::new();
    let second = add_project(&daemon, clone_project("Second")).await["id"]
        .as_i64()
        .unwrap();

    // None named: the default project, id 1.
    let plain = daemon.create("Plain").await;
    assert_eq!(plain["project"], 1);

    let (status, chosen) = call(
        &daemon,
        "POST",
        "/api/tickets",
        Some(&json!({ "title": "Chosen", "project": second })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{chosen}");
    assert_eq!(chosen["project"], second);

    // The ticket, the list and the board all carry it.
    let id = chosen["id"].as_i64().unwrap();
    assert_eq!(ticket(&daemon, id).await["project"], second);
    let (_, list) = call(&daemon, "GET", "/api/tickets", None).await;
    let projects: Vec<i64> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["project"].as_i64().unwrap())
        .collect();
    assert_eq!(projects, [1, second]);
    let (_, board) = call(&daemon, "GET", "/api/board", None).await;
    assert_eq!(board["stations"][0]["tickets"][1]["project"], second);

    // A project that does not exist is a 400 and no ticket is made.
    let (status, error) = call(
        &daemon,
        "POST",
        "/api/tickets",
        Some(&json!({ "title": "Lost", "project": 999 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(error["message"].as_str().unwrap().contains("project 999"), "{error}");
    let (_, list) = call(&daemon, "GET", "/api/tickets", None).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_ticket_has_no_project_when_the_board_has_none() {
    let daemon = Daemon::new();
    call(&daemon, "DELETE", "/api/projects/1", None).await;

    let made = daemon.create("Orphan").await;

    assert_eq!(made["project"], Value::Null);
    assert_eq!(
        daemon.state.projects().len(),
        1,
        "the daemon keeps a placeholder project"
    );
}

#[tokio::test]
async fn a_clone_project_opens_its_pr_without_pushing_anything() {
    let (api, shared) = mock_github().await;
    let daemon = Daemon::new();
    let created = add_project(&daemon, clone_project("Cloned")).await;
    let project = created["id"].as_i64().unwrap();
    daemon.state.clone().with_forge_for(project, mock_forge(&api, None));

    let id = ticket_with_finished_job(&daemon, project, None).await;
    let (status, moved) = move_to(&daemon, id, "awaiting_approval").await;

    // There is no local repository to push from: the runner pushed `kanban/<id>`, and the PR opens straight away.
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["station"], "awaiting_approval");
    assert_eq!(moved["pr"]["number"], 7);

    let opened = shared.lock().unwrap().opened.clone();
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(opened[0]["head"], format!("kanban/{id}"));
    assert_eq!(opened[0]["base"], "main");

    let (_, activity) = call(&daemon, "GET", &format!("/api/tickets/{id}/activity"), None).await;
    let kinds: Vec<&str> = activity["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"forge.pr_opened"), "{kinds:?}");
    assert!(!kinds.contains(&"forge.pr_failed"), "{kinds:?}");
}

#[tokio::test]
async fn an_api_project_with_no_repo_and_no_clone_url_refuses_to_open_a_pr() {
    // An API forge whose URL gives no clone URL (http) and no repo: the runner cannot clone it either.
    let (api, _shared) = mock_github().await;
    let daemon = Daemon::new();
    let created = add_project(
        &daemon,
        json!({ "name": "Stuck", "forge": "github", "slug": "o/r", "token": "env://TEST_GH_TOKEN", "api": api }),
    )
    .await;
    assert_eq!(created["clone"], false);
    let project = created["id"].as_i64().unwrap();
    let id = ticket_with_finished_job(&daemon, project, None).await;

    let (status, error) = move_to(&daemon, id, "awaiting_approval").await;

    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert!(error["message"].as_str().unwrap().contains("repo"), "{error}");
}

#[tokio::test]
async fn each_ticket_goes_through_its_own_projects_forge() {
    let (bare, repo) = repo_with_remote();
    let (api_local, local) = mock_github().await;
    let (api_clone, cloned) = mock_github().await;
    let daemon = Daemon::new();

    // A project with a local checkout and a clone project, each on its own mock GitHub.
    let local_id = add_project(
        &daemon,
        json!({
            "name": "Local", "repo": repo.path().display().to_string(), "forge": "github", "slug": "o/r",
            "token": "env://TEST_GH_TOKEN", "api": api_local, "reviewers": ["alice"]
        }),
    )
    .await["id"]
        .as_i64()
        .unwrap();
    let clone_id = add_project(&daemon, clone_project("Cloned")).await["id"]
        .as_i64()
        .unwrap();
    daemon
        .state
        .clone()
        .with_forge_for(local_id, mock_forge(&api_local, None));
    daemon
        .state
        .clone()
        .with_forge_for(clone_id, mock_forge(&api_clone, None));

    let local_ticket = ticket_with_finished_job(&daemon, local_id, Some(repo.path())).await;
    let clone_ticket = ticket_with_finished_job(&daemon, clone_id, None).await;

    for id in [local_ticket, clone_ticket] {
        let (status, moved) = move_to(&daemon, id, "awaiting_approval").await;
        assert_eq!(status, StatusCode::OK, "{moved}");
    }

    // Each forge saw exactly its own ticket's branch; only the local project pushed from its checkout.
    let opened = |shared: &Shared| {
        shared
            .lock()
            .unwrap()
            .opened
            .iter()
            .map(|pr| pr["head"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(opened(&local), [json!(format!("kanban/{local_ticket}"))]);
    assert_eq!(opened(&cloned), [json!(format!("kanban/{clone_ticket}"))]);
    let remote_branches = git(bare.path(), &["branch", "--list"]);
    assert!(
        remote_branches.contains(&format!("kanban/{local_ticket}")),
        "{remote_branches}"
    );
    assert!(
        !remote_branches.contains(&format!("kanban/{clone_ticket}")),
        "{remote_branches}"
    );

    // One poll round: both forges have an approving review, and each ticket is merged on its own forge.
    *local.lock().unwrap() = MockGh::with_review("alice", "APPROVED");
    *cloned.lock().unwrap() = MockGh::with_review("alice", "APPROVED");
    flow::poll_once(&daemon.state).await;

    assert_eq!(ticket(&daemon, local_ticket).await["station"], "done");
    assert_eq!(ticket(&daemon, clone_ticket).await["station"], "done");
    assert_eq!(local.lock().unwrap().merged.len(), 1);
    assert_eq!(cloned.lock().unwrap().merged.len(), 1);
}

#[tokio::test]
async fn a_webhook_is_accepted_when_any_projects_secret_verifies_it() {
    let daemon = Daemon::new();
    let first = add_project(&daemon, clone_project("First")).await["id"]
        .as_i64()
        .unwrap();
    let second = add_project(&daemon, clone_project("Second")).await["id"]
        .as_i64()
        .unwrap();
    daemon
        .state
        .clone()
        .with_forge_for(
            first,
            mock_forge("http://127.0.0.1:1", Some(("HOOK_FIRST", "secret-first"))),
        )
        .with_forge_for(
            second,
            mock_forge("http://127.0.0.1:1", Some(("HOOK_SECOND", "secret-second"))),
        );

    let body = json!({ "action": "submitted", "pull_request": { "number": 7 } });
    let text = body.to_string();

    for secret in ["secret-first", "secret-second"] {
        let response = daemon
            .send(github_webhook(
                &body,
                &hmac_sha256_hex(secret.as_bytes(), text.as_bytes()),
            ))
            .await;

        assert_eq!(response.status(), StatusCode::ACCEPTED, "{secret}");
    }

    let response = daemon
        .send(github_webhook(
            &body,
            &hmac_sha256_hex(b"secret-third", text.as_bytes()),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn solo_approval_defaults_on_unless_disabled_or_reviewers_are_configured() {
    let d = Daemon::new();
    let mut payload = clone_project("Solo");
    payload["solo_approval"] = json!(true);
    assert_eq!(
        call(&d, "POST", "/api/projects", Some(&payload)).await.0,
        StatusCode::BAD_REQUEST
    );
    payload["reviewers"] = json!([]);
    payload.as_object_mut().unwrap().remove("solo_approval");
    let created = add_project(&d, payload.clone()).await;
    assert_eq!(created["solo_approval"], true);
    let path = format!("/api/projects/{}", created["id"]);
    assert_eq!(call(&d, "GET", &path, None).await.1["solo_approval"], true);
    payload["solo_approval"] = json!(false);
    assert_eq!(call(&d, "PUT", &path, Some(&payload)).await.1["solo_approval"], false);
    assert_eq!(call(&d, "GET", &path, None).await.1["solo_approval"], false);
    assert_eq!(add_project(&d, clone_project("Team")).await["solo_approval"], false);
}

//! The Gitea forge adapter (design 10) end to end against a mock Gitea API (Forgejo/Codeberg share it): move to
//! `awaiting_approval` pushes the branch and opens the pull, the poller merges an approved pull with a green status,
//! and "requested changes" bounces the ticket to dev with the comments as findings.

use std::path::Path;
use std::process::Command as StdCommand;
use std::sync::{Arc, Mutex};

use axum::extract::State as AxumState;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use harness_useful_kanban::forge::{self, flow};
use harness_useful_kanban::project::{ApiForgeProject, ForgeKind, Project};
use harness_useful_kanban::squad::{Harness, Squad};
use harness_useful_kanban::store::JobOutcome;
use harness_useful_kanban_protocol::RuntimeKind;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::{Daemon, authed, json_body, with_json, without_body};

/// The head sha the mock answers for an opened pull; reviews must be on it to count.
const HEAD_SHA: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

/// The mock Gitea API's state: what the tests set, and what the adapter called.
#[derive(Default)]
struct MockGitea {
    reviews: Vec<Value>,
    status: String,
    comments: Vec<Value>,
    merge_status: u16,
    opened: Vec<Value>,
    merged: Vec<Value>,
    authorizations: Vec<String>,
}

impl MockGitea {
    fn with_review(author: &str, state: &str) -> Self {
        Self {
            reviews: vec![json!({ "user": { "login": author }, "state": state, "commit_id": HEAD_SHA })],
            status: "success".to_owned(),
            merge_status: 200,
            ..Self::default()
        }
    }
}

type Shared = Arc<Mutex<MockGitea>>;

/// Starts the mock Gitea API under `/api/v1` on an ephemeral port; returns its base URL and the shared state.
async fn mock_gitea() -> (String, Shared) {
    let shared: Shared = Arc::new(Mutex::new(MockGitea {
        status: "success".to_owned(),
        merge_status: 200,
        ..MockGitea::default()
    }));

    fn record_auth(shared: &Shared, headers: &axum::http::HeaderMap) {
        let value = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();

        shared.lock().unwrap().authorizations.push(value);
    }

    async fn user(AxumState(shared): AxumState<Shared>, headers: axum::http::HeaderMap) -> Json<Value> {
        record_auth(&shared, &headers);

        Json(json!({ "login": "kanban-bot" }))
    }

    async fn open_pr(
        AxumState(shared): AxumState<Shared>,
        headers: axum::http::HeaderMap,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        record_auth(&shared, &headers);
        shared.lock().unwrap().opened.push(body.clone());

        (
            StatusCode::CREATED,
            Json(json!({
                "number": 7,
                "html_url": "https://codeberg.org/o/r/pulls/7",
                "head": { "sha": HEAD_SHA, "ref": body["head"] },
            })),
        )
    }

    async fn list_prs(_state: AxumState<Shared>, _headers: axum::http::HeaderMap) -> Json<Value> {
        Json(json!([]))
    }

    async fn reviews(AxumState(shared): AxumState<Shared>, headers: axum::http::HeaderMap) -> Json<Value> {
        record_auth(&shared, &headers);

        Json(json!(shared.lock().unwrap().reviews.clone()))
    }

    async fn status(AxumState(shared): AxumState<Shared>, _headers: axum::http::HeaderMap) -> Json<Value> {
        Json(json!({ "status": shared.lock().unwrap().status.clone(), "statuses": [] }))
    }

    async fn comments(AxumState(shared): AxumState<Shared>, _headers: axum::http::HeaderMap) -> Json<Value> {
        Json(json!(shared.lock().unwrap().comments.clone()))
    }

    async fn merge(
        AxumState(shared): AxumState<Shared>,
        headers: axum::http::HeaderMap,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        record_auth(&shared, &headers);
        let mut mock = shared.lock().unwrap();
        mock.merged.push(body);

        let status = StatusCode::from_u16(mock.merge_status).unwrap();
        let body = if mock.merge_status == 200 {
            json!({ "sha": "c".repeat(40), "merged": true })
        } else {
            json!({ "message": "merge conflict" })
        };

        (status, Json(body))
    }

    let api = Router::new()
        .route("/user", get(user))
        .route("/repos/o/r/pulls", post(open_pr).get(list_prs))
        .route("/repos/o/r/pulls/{n}/reviews", get(reviews))
        .route("/repos/o/r/pulls/{n}/merge", post(merge))
        .route("/repos/o/r/commits/{sha}/status", get(status))
        .route("/repos/o/r/issues/{n}/comments", get(comments))
        .with_state(shared.clone());

    let app = Router::new().nest("/api/v1", api);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}/api/v1");

    tokio::spawn(async move { axum::serve(listener, app).await });

    (base, shared)
}

/// Runs git in `dir` as a test user; panics when git fails.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = StdCommand::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A bare remote and a repository with one commit on `main` pushed to it.
fn repo_with_remote() -> (TempDir, TempDir) {
    let bare = TempDir::new().unwrap();
    git(bare.path(), &["init", "--quiet", "--bare", "--initial-branch=main"]);

    let repo = TempDir::new().unwrap();
    git(repo.path(), &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(repo.path().join("a.txt"), "a\n").unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "--quiet", "-m", "first"]);
    git(repo.path(), &["remote", "add", "origin", bare.path().to_str().unwrap()]);
    git(repo.path(), &["push", "--quiet", "-u", "origin", "main"]);

    (bare, repo)
}

/// A daemon whose project uses the gitea forge against the mock API.
fn gitea_daemon(repo: &Path, api: &str) -> Daemon {
    let project = Project {
        repo: Some(repo.to_owned()),
        forge: ForgeKind::Gitea(ApiForgeProject {
            solo_approval: None,
            slug: "o/r".to_owned(),
            token: "env://TEST_GITEA_TOKEN".to_owned(),
            api: api.to_owned(),
            reviewers: vec!["alice".to_owned()],
            webhook_secret: Some("env://TEST_GITEA_WEBHOOK_SECRET".to_owned()),
        }),
        ..Project::default()
    };

    Daemon::configured(Squad::default(), |state| {
        state.with_project(project.clone()).with_forge(forge::build(
            &project,
            Arc::new(|name| match name {
                "TEST_GITEA_TOKEN" => Some("test-token".to_owned()),
                "TEST_GITEA_WEBHOOK_SECRET" => Some("whsec-test".to_owned()),
                _ => None,
            }),
        ))
    })
}

/// Creates a ticket, moves it to `dev`, dispatches and claims a job, makes the job's branch with one commit, and
/// finishes the job done at its head.
async fn ticket_with_finished_job(daemon: &Daemon, repo: &Path) -> i64 {
    let created = daemon.create("Do the thing").await;
    let id = created["id"].as_i64().unwrap();

    let response = daemon
        .send(with_json(
            authed("POST", &format!("/api/tickets/{id}/move")),
            &json!({ "station": "dev" }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let response = daemon
        .send(with_json(authed("POST", "/api/jobs"), &json!({ "ticket": id })))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);

    let claimed = daemon
        .state
        .store
        .claim_next(&Harness::ALL, &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .expect("a job waits");
    let branch = claimed.branch.clone().expect("a claimed job has a branch");

    git(repo, &["checkout", "--quiet", "-b", &branch]);
    std::fs::write(repo.join("done.txt"), "done\n").unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "--quiet", "-m", "the work"]);
    let head = git(repo, &["rev-parse", "HEAD"]);
    git(repo, &["checkout", "--quiet", "main"]);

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

async fn move_to(daemon: &Daemon, id: i64, station: &str) -> (StatusCode, Value) {
    let response = daemon
        .send(with_json(
            authed("POST", &format!("/api/tickets/{id}/move")),
            &json!({ "station": station }),
        ))
        .await;
    let status = response.status();

    (status, json_body(response).await)
}

async fn ticket(daemon: &Daemon, id: i64) -> Value {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/tickets/{id}"))))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    json_body(response).await
}

async fn ticket_activity(daemon: &Daemon, id: i64) -> Vec<Value> {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/tickets/{id}/activity"))))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    json_body(response).await["items"].as_array().unwrap().clone()
}

#[tokio::test]
async fn moving_to_awaiting_approval_pushes_the_branch_and_opens_a_pull_with_the_token_scheme() {
    let (bare, repo) = repo_with_remote();
    let (api, shared) = mock_gitea().await;
    let daemon = gitea_daemon(repo.path(), &api);
    let id = ticket_with_finished_job(&daemon, repo.path()).await;

    let (status, moved) = move_to(&daemon, id, "awaiting_approval").await;

    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["station"], "awaiting_approval");
    assert_eq!(moved["pr"]["number"], 7);
    assert_eq!(moved["pr"]["url"], "https://codeberg.org/o/r/pulls/7");

    // The branch was pushed before the pull was opened.
    assert!(git(bare.path(), &["branch", "--list"]).contains(&format!("kanban/{id}")));

    // The pull was opened with the ticket as title and the branch as head, on base main.
    let opened = shared.lock().unwrap().opened.clone();
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(opened[0]["head"], format!("kanban/{id}"));
    assert_eq!(opened[0]["base"], "main");
    assert_eq!(opened[0]["title"], format!("#{id} Do the thing"));

    // Gitea authenticates with `Authorization: token …`, and the resolved value never appears in logs.
    assert!(
        shared
            .lock()
            .unwrap()
            .authorizations
            .iter()
            .all(|value| value == "token test-token")
    );

    let activity = ticket_activity(&daemon, id).await;
    let row = activity
        .iter()
        .find(|row| row["kind"] == "forge.pr_opened")
        .expect("a forge.pr_opened row");
    assert_eq!(row["data"]["pr"], 7);
    assert_eq!(row["data"]["branch"], format!("kanban/{id}"));
}

#[tokio::test]
async fn the_poller_merges_an_approved_pull_with_a_green_status_and_moves_the_ticket_to_done() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_gitea().await;
    let daemon = gitea_daemon(repo.path(), &api);
    let id = ticket_with_finished_job(&daemon, repo.path()).await;
    let (status, _) = move_to(&daemon, id, "awaiting_approval").await;
    assert_eq!(status, StatusCode::OK);

    *shared.lock().unwrap() = MockGitea::with_review("alice", "approved");

    flow::poll_once(&daemon.state).await;

    let ticket = ticket(&daemon, id).await;
    assert_eq!(ticket["station"], "done", "{ticket}");

    // The forge was asked to merge with Gitea's `Do` body.
    let merged = shared.lock().unwrap().merged.clone();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0]["Do"], "merge");

    let activity = ticket_activity(&daemon, id).await;
    assert!(
        activity
            .iter()
            .any(|row| row["kind"] == "forge.merged" && row["data"]["pr"] == 7)
    );
    assert_eq!(
        daemon.state.store.pr(id).await.unwrap().expect("a prs row").state,
        "merged"
    );
}

#[tokio::test]
async fn requested_changes_bounces_the_ticket_to_dev_with_the_comments_as_findings() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_gitea().await;
    let daemon = gitea_daemon(repo.path(), &api);
    let id = ticket_with_finished_job(&daemon, repo.path()).await;
    let (status, _) = move_to(&daemon, id, "awaiting_approval").await;
    assert_eq!(status, StatusCode::OK);

    let mut mock = MockGitea::with_review("alice", "requested_changes");
    mock.comments = vec![json!({ "user": { "login": "alice" }, "body": "Needs a test." })];
    *shared.lock().unwrap() = mock;

    flow::poll_once(&daemon.state).await;

    let ticket = ticket(&daemon, id).await;
    assert_eq!(ticket["station"], "dev", "{ticket}");
    assert_eq!(ticket["round"], 1);

    let activity = ticket_activity(&daemon, id).await;
    let row = activity
        .iter()
        .find(|row| row["kind"] == "forge.changes_requested")
        .expect("a forge.changes_requested row");
    assert_eq!(row["data"]["findings"][0]["body"], "Needs a test.");
}

#[tokio::test]
async fn a_failed_status_does_not_merge_and_a_merge_conflict_goes_back_to_dev() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_gitea().await;
    let daemon = gitea_daemon(repo.path(), &api);
    let id = ticket_with_finished_job(&daemon, repo.path()).await;
    let (status, _) = move_to(&daemon, id, "awaiting_approval").await;
    assert_eq!(status, StatusCode::OK);

    // Approved but the CI status is pending: no merge.
    let mut mock = MockGitea::with_review("alice", "approved");
    mock.status = "pending".to_owned();
    *shared.lock().unwrap() = mock;

    flow::poll_once(&daemon.state).await;
    assert_eq!(ticket(&daemon, id).await["station"], "awaiting_approval");
    assert!(shared.lock().unwrap().merged.is_empty());

    // Green again, but the forge refuses the merge: back to dev.
    let mut mock = MockGitea::with_review("alice", "approved");
    mock.merge_status = 405;
    *shared.lock().unwrap() = mock;

    flow::poll_once(&daemon.state).await;
    let ticket = ticket(&daemon, id).await;
    assert_eq!(ticket["station"], "dev", "{ticket}");

    let activity = ticket_activity(&daemon, id).await;
    assert!(
        activity
            .iter()
            .any(|row| row["kind"] == "forge.merge_failed" && row["data"]["pr"] == 7)
    );
}

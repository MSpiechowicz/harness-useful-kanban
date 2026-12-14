//! The GitLab forge adapter (design 10) end to end against a mock GitLab API under `/api/v4`: move to
//! `awaiting_approval` pushes the branch and opens the merge request, the poller merges an approved MR with a green
//! pipeline, and unresolved blocking discussions bounce the ticket to dev with the notes as findings.

use std::path::Path;
use std::process::Command as StdCommand;
use std::sync::{Arc, Mutex};

use axum::extract::State as AxumState;
use axum::http::StatusCode;
use axum::{Json, Router};
use harness_useful_kanban::forge::{self, flow};
use harness_useful_kanban::project::{ApiForgeProject, ForgeKind, Project};
use harness_useful_kanban::squad::{Harness, Squad};
use harness_useful_kanban::store::JobOutcome;
use harness_useful_kanban_protocol::RuntimeKind;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::{Daemon, authed, json_body, with_json, without_body};

/// The head sha the mock answers for an opened MR; approvals are bound to it.
const HEAD_SHA: &str = "dddddddddddddddddddddddddddddddddddddddd";

/// The mock GitLab API's state: what the tests set, and what the adapter called.
#[derive(Default)]
struct MockGitLab {
    approved: bool,
    approver: String,
    blocking_unresolved: bool,
    pipeline: String,
    notes: Vec<Value>,
    merge_status: u16,
    opened: Vec<Value>,
    merged: Vec<Value>,
    private_tokens: Vec<String>,
    paths: Vec<String>,
}

impl MockGitLab {
    fn approved_by_alice() -> Self {
        Self {
            approved: true,
            approver: "alice".to_owned(),
            pipeline: "success".to_owned(),
            merge_status: 200,
            ..Self::default()
        }
    }
}

type Shared = Arc<Mutex<MockGitLab>>;

/// Starts the mock GitLab API under `/api/v4` on an ephemeral port; returns its base URL and the shared state.
/// One catch-all handler dispatches on the raw path, so the percent-encoded project path survives matching.
async fn mock_gitlab() -> (String, Shared) {
    use axum::extract::OriginalUri;
    use axum::http::Method;
    use axum::response::{IntoResponse, Response};

    let shared: Shared = Arc::new(Mutex::new(MockGitLab {
        pipeline: "success".to_owned(),
        merge_status: 200,
        ..MockGitLab::default()
    }));

    async fn handle(
        AxumState(shared): AxumState<Shared>,
        headers: axum::http::HeaderMap,
        OriginalUri(uri): OriginalUri,
        method: Method,
        body: Option<Json<Value>>,
    ) -> Response {
        let path = uri.path().to_owned();
        let token = headers
            .get("PRIVATE-TOKEN")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();

        {
            let mut mock = shared.lock().unwrap();
            mock.private_tokens.push(token);
            mock.paths.push(path.clone());
        }

        let api = path.strip_prefix("/api/v4").unwrap_or(&path);
        let mr_prefix = "/projects/group%2Fproject/merge_requests";
        let body = body.map(|Json(body)| body).unwrap_or(Value::Null);

        let (status, json): (StatusCode, Value) = match (method.as_str(), api) {
            ("GET", "/user") => (StatusCode::OK, json!({ "username": "kanban-bot" })),
            ("POST", p) if p == mr_prefix => {
                shared.lock().unwrap().opened.push(body.clone());

                (
                    StatusCode::CREATED,
                    json!({
                        "iid": 7,
                        "web_url": "https://gitlab.com/group/project/-/merge_requests/7",
                        "sha": HEAD_SHA,
                        "source_branch": body["source_branch"],
                    }),
                )
            }
            ("GET", p) if p == mr_prefix => (StatusCode::OK, json!([])),
            ("GET", p) if p == format!("{mr_prefix}/7") => {
                let mock = shared.lock().unwrap();

                (
                    StatusCode::OK,
                    json!({
                        "iid": 7,
                        "web_url": "https://gitlab.com/group/project/-/merge_requests/7",
                        "sha": HEAD_SHA,
                        "source_branch": "kanban/1",
                        "blocking_discussions_resolved": !mock.blocking_unresolved,
                    }),
                )
            }
            ("GET", p) if p == format!("{mr_prefix}/7/approvals") => {
                let mock = shared.lock().unwrap();
                let approved_by = if mock.approved {
                    json!([{ "user": { "username": mock.approver } }])
                } else {
                    json!([])
                };

                (
                    StatusCode::OK,
                    json!({ "approved": mock.approved, "approved_by": approved_by }),
                )
            }
            ("GET", p) if p == format!("{mr_prefix}/7/pipelines") => {
                let pipeline = shared.lock().unwrap().pipeline.clone();

                (StatusCode::OK, json!([{ "status": pipeline }]))
            }
            ("GET", p) if p == format!("{mr_prefix}/7/notes") => {
                let notes = shared.lock().unwrap().notes.clone();

                (StatusCode::OK, json!(notes))
            }
            ("PUT", p) if p == format!("{mr_prefix}/7/merge") => {
                let (status, ok) = {
                    let mut mock = shared.lock().unwrap();
                    mock.merged.push(body.clone());
                    (mock.merge_status, mock.merge_status == 200)
                };

                (
                    StatusCode::from_u16(status).unwrap(),
                    if ok {
                        json!({ "state": "merged", "merge_commit_sha": "e".repeat(40) })
                    } else {
                        json!({ "message": "405 Method Not Allowed" })
                    },
                )
            }
            _ => (
                StatusCode::NOT_FOUND,
                json!({ "message": format!("no mock for {method} {api}") }),
            ),
        };

        (status, Json(json)).into_response()
    }

    let app = Router::new()
        .route("/api/v4/{*path}", axum::routing::any(handle))
        .route("/api/v4", axum::routing::any(handle))
        .with_state(shared.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}/api/v4");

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

/// A daemon whose project uses the gitlab forge against the mock API; slug nests to exercise the encoding.
fn gitlab_daemon(repo: &Path, api: &str) -> Daemon {
    let project = Project {
        repo: Some(repo.to_owned()),
        forge: ForgeKind::GitLab(ApiForgeProject {
            solo_approval: None,
            slug: "group/project".to_owned(),
            token: "env://TEST_GITLAB_TOKEN".to_owned(),
            api: api.to_owned(),
            reviewers: vec!["alice".to_owned()],
            webhook_secret: Some("env://TEST_GITLAB_WEBHOOK_SECRET".to_owned()),
        }),
        ..Project::default()
    };

    Daemon::configured(Squad::default(), |state| {
        state.with_project(project.clone()).with_forge(forge::build(
            &project,
            Arc::new(|name| match name {
                "TEST_GITLAB_TOKEN" => Some("test-token".to_owned()),
                "TEST_GITLAB_WEBHOOK_SECRET" => Some("whsec-test".to_owned()),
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
async fn moving_to_awaiting_approval_pushes_the_branch_and_opens_a_merge_request() {
    let (bare, repo) = repo_with_remote();
    let (api, shared) = mock_gitlab().await;
    let daemon = gitlab_daemon(repo.path(), &api);
    let id = ticket_with_finished_job(&daemon, repo.path()).await;

    let (status, moved) = move_to(&daemon, id, "awaiting_approval").await;

    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["station"], "awaiting_approval");
    assert_eq!(moved["pr"]["number"], 7);
    assert_eq!(
        moved["pr"]["url"],
        "https://gitlab.com/group/project/-/merge_requests/7"
    );

    // The branch was pushed, and the MR was opened with the encoded project path.
    assert!(git(bare.path(), &["branch", "--list"]).contains(&format!("kanban/{id}")));

    let (paths, opened, tokens) = {
        let mock = shared.lock().unwrap();
        (mock.paths.clone(), mock.opened.clone(), mock.private_tokens.clone())
    };
    assert!(paths.iter().all(|p| p.contains("group%2Fproject")), "{paths:?}");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["source_branch"], format!("kanban/{id}"));
    assert_eq!(opened[0]["target_branch"], "main");
    assert_eq!(opened[0]["title"], format!("#{id} Do the thing"));

    // GitLab authenticates with the PRIVATE-TOKEN header.
    assert!(tokens.iter().all(|t| t == "test-token"));

    let activity = ticket_activity(&daemon, id).await;
    assert!(
        activity
            .iter()
            .any(|row| row["kind"] == "forge.pr_opened" && row["data"]["pr"] == 7)
    );
}

#[tokio::test]
async fn the_poller_merges_an_approved_mr_with_a_green_pipeline_and_moves_the_ticket_to_done() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_gitlab().await;
    let daemon = gitlab_daemon(repo.path(), &api);
    let id = ticket_with_finished_job(&daemon, repo.path()).await;
    let (status, _) = move_to(&daemon, id, "awaiting_approval").await;
    assert_eq!(status, StatusCode::OK);

    *shared.lock().unwrap() = MockGitLab::approved_by_alice();

    flow::poll_once(&daemon.state).await;

    let ticket = ticket(&daemon, id).await;
    assert_eq!(ticket["station"], "done", "{ticket}");

    assert_eq!(shared.lock().unwrap().merged.len(), 1);

    let activity = ticket_activity(&daemon, id).await;
    assert!(
        activity
            .iter()
            .any(|row| row["kind"] == "forge.merged" && row["data"]["commit"] == "e".repeat(40))
    );
    assert_eq!(
        daemon.state.store.pr(id).await.unwrap().expect("a prs row").state,
        "merged"
    );
}

#[tokio::test]
async fn unresolved_blocking_discussions_bounce_the_ticket_to_dev_with_the_notes_as_findings() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_gitlab().await;
    let daemon = gitlab_daemon(repo.path(), &api);
    let id = ticket_with_finished_job(&daemon, repo.path()).await;
    let (status, _) = move_to(&daemon, id, "awaiting_approval").await;
    assert_eq!(status, StatusCode::OK);

    let mut mock = MockGitLab::approved_by_alice();
    mock.blocking_unresolved = true;
    mock.notes = vec![
        json!({ "user": { "username": "alice" }, "body": "Fix the naming.", "system": false }),
        json!({ "user": { "username": "kanban-bot" }, "body": "merged", "system": true }),
    ];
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
    assert_eq!(
        row["data"]["findings"][0]["body"], "Fix the naming.",
        "system notes are not findings"
    );
    assert!(shared.lock().unwrap().merged.is_empty());
}

#[tokio::test]
async fn a_failing_pipeline_does_not_merge_and_a_refused_merge_goes_back_to_dev() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_gitlab().await;
    let daemon = gitlab_daemon(repo.path(), &api);
    let id = ticket_with_finished_job(&daemon, repo.path()).await;
    let (status, _) = move_to(&daemon, id, "awaiting_approval").await;
    assert_eq!(status, StatusCode::OK);

    // Approved but the pipeline failed: no merge.
    let mut mock = MockGitLab::approved_by_alice();
    mock.pipeline = "failed".to_owned();
    *shared.lock().unwrap() = mock;

    flow::poll_once(&daemon.state).await;
    assert_eq!(ticket(&daemon, id).await["station"], "awaiting_approval");
    assert!(shared.lock().unwrap().merged.is_empty());

    // Green pipeline, but the forge refuses the merge: back to dev.
    let mut mock = MockGitLab::approved_by_alice();
    mock.merge_status = 405;
    *shared.lock().unwrap() = mock;

    flow::poll_once(&daemon.state).await;
    assert_eq!(ticket(&daemon, id).await["station"], "dev");

    let activity = ticket_activity(&daemon, id).await;
    assert!(
        activity
            .iter()
            .any(|row| row["kind"] == "forge.merge_failed" && row["data"]["pr"] == 7)
    );
}

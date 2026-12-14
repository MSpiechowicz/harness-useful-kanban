//! The GitHub forge adapter (design 10) end to end: a mock GitHub API on a loopback port, a real git repository
//! with a bare remote, and the flow — move to `awaiting_approval` pushes the branch and opens the PR, the poller
//! merges an approved PR, "request changes" bounces the ticket to dev, and a move to `merge` follows the same rules.

use std::path::Path;
use std::process::Command as StdCommand;
use std::sync::{Arc, Mutex};

use axum::extract::State as AxumState;
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use harness_useful_kanban::forge::{self, flow};
use harness_useful_kanban::project::{ApiForgeProject, ForgeKind, Project};
use harness_useful_kanban::squad::{Harness, Squad};
use harness_useful_kanban::store::JobOutcome;
use harness_useful_kanban_protocol::RuntimeKind;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::{Daemon, authed, json_body, with_json, without_body};

/// The head sha the mock answers for an opened PR; reviews must be on it to count.
pub(crate) const HEAD_SHA: &str = "ffffffffffffffffffffffffffffffffffffffff";

/// The mock GitHub API's state: what the tests set, and what the adapter called.
#[derive(Default)]
pub(crate) struct MockGh {
    pub reviews: Vec<Value>,
    pub check_runs: Vec<Value>,
    pub head: Option<String>,
    pub closed: Option<bool>,
    pub retries: usize,
    pub job_log: String,
    pub no_status: bool,
    pub status: String,
    pub comments: Vec<Value>,
    pub merge_status: u16,
    pub opened: Vec<Value>,
    pub merged: Vec<Value>,
    pub authorizations: Vec<String>,
}

impl MockGh {
    pub(crate) fn with_review(author: &str, state: &str) -> Self {
        Self {
            reviews: vec![json!({ "user": { "login": author }, "state": state, "commit_id": HEAD_SHA })],
            status: "success".to_owned(),
            merge_status: 200,
            ..Self::default()
        }
    }
}

pub(crate) type Shared = Arc<Mutex<MockGh>>;

/// Starts the mock GitHub API on an ephemeral port; returns its base URL and the shared state.
pub(crate) async fn mock_github() -> (String, Shared) {
    let shared: Shared = Arc::new(Mutex::new(MockGh {
        status: "success".to_owned(),
        merge_status: 200,
        ..MockGh::default()
    }));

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
                "html_url": "https://github.com/o/r/pull/7",
                "head": { "sha": HEAD_SHA },
            })),
        )
    }

    async fn pull(AxumState(shared): AxumState<Shared>) -> Json<Value> {
        let mock = shared.lock().unwrap();
        Json(
            json!({"state":if mock.closed.is_some() {"closed"} else {"open"},"merged":mock.closed,"merge_commit_sha":"a".repeat(40),"head":{"ref":"kanban/1","sha":mock.head.as_deref().unwrap_or(HEAD_SHA)},"base":{"ref":"main","sha":HEAD_SHA}}),
        )
    }

    async fn retry(AxumState(shared): AxumState<Shared>) -> StatusCode {
        shared.lock().unwrap().retries += 1;
        StatusCode::CREATED
    }

    async fn reviews(AxumState(shared): AxumState<Shared>, headers: axum::http::HeaderMap) -> Json<Value> {
        record_auth(&shared, &headers);

        Json(json!(shared.lock().unwrap().reviews.clone()))
    }

    async fn check_runs(AxumState(shared): AxumState<Shared>, _headers: axum::http::HeaderMap) -> Json<Value> {
        let mock = shared.lock().unwrap();

        Json(json!({ "total_count": mock.check_runs.len(), "check_runs": mock.check_runs.clone() }))
    }

    async fn status(AxumState(shared): AxumState<Shared>, _headers: axum::http::HeaderMap) -> Json<Value> {
        let mock = shared.lock().unwrap();
        Json(json!({ "state": mock.status, "total_count":usize::from(!mock.no_status),"statuses":[] }))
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
            json!({ "sha": "m".repeat(40), "merged": true })
        } else {
            json!({ "message": "Merge conflict" })
        };

        (status, Json(body))
    }

    fn record_auth(shared: &Shared, headers: &axum::http::HeaderMap) {
        let value = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();

        shared.lock().unwrap().authorizations.push(value);
    }

    let app = Router::new()
        .route("/user", get(user))
        .route("/repos/o/r/pulls", post(open_pr))
        .route("/repos/o/r/pulls/{n}", get(pull))
        .route("/repos/o/r/actions/jobs/42/rerun", post(retry))
        .route(
            "/repos/o/r/actions/jobs/42/logs",
            get(|| async { axum::response::Redirect::temporary("/download") }),
        )
        .route(
            "/download",
            get(|AxumState(shared): AxumState<Shared>| async move { shared.lock().unwrap().job_log.clone() }),
        )
        .route(
            "/repos/o/r/check-runs/42/annotations",
            get(|| async {
                Json(json!([{"path":".github","start_line":29,"message":"Process completed with exit code 101."}]))
            }),
        )
        .route("/repos/o/r/pulls/{n}/reviews", get(reviews))
        .route("/repos/o/r/pulls/{n}/merge", put(merge))
        .route("/repos/o/r/commits/{sha}/check-runs", get(check_runs))
        .route("/repos/o/r/commits/{sha}/status", get(status))
        .route("/repos/o/r/issues/{n}/comments", get(comments))
        .with_state(shared.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let api = format!("http://{addr}");

    tokio::spawn(async move { axum::serve(listener, app).await });

    (api, shared)
}

/// Runs git in `dir` as a test user; panics when git fails.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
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
pub(crate) fn repo_with_remote() -> (TempDir, TempDir) {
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

/// A daemon whose project uses the github forge against the mock API; the token resolves from a fake environment.
pub(crate) fn github_daemon(repo: &Path, api: &str) -> Daemon {
    configured_github(repo, api, false)
}

fn configured_github(repo: &Path, api: &str, solo: bool) -> Daemon {
    let project = Project {
        repo: Some(repo.to_owned()),
        forge: ForgeKind::GitHub(ApiForgeProject {
            solo_approval: Some(solo),
            slug: "o/r".to_owned(),
            token: "env://TEST_GH_TOKEN".to_owned(),
            api: api.to_owned(),
            reviewers: if solo { vec![] } else { vec!["alice".to_owned()] },
            webhook_secret: Some("env://TEST_GH_WEBHOOK_SECRET".to_owned()),
        }),
        ..Project::default()
    };

    Daemon::configured(Squad::default(), |state| {
        state.with_project(project.clone()).with_forge(forge::build(
            &project,
            Arc::new(|name| match name {
                "TEST_GH_TOKEN" => Some("test-token".to_owned()),
                "TEST_GH_WEBHOOK_SECRET" => Some("whsec-test".to_owned()),
                _ => None,
            }),
        ))
    })
}

/// Creates a ticket, moves it to `dev`, dispatches a job and claims it, makes the job's branch with one commit in
/// the repo, and finishes the job done at its head.
pub(crate) async fn ticket_with_finished_job(daemon: &Daemon, repo: &Path) -> (i64, String) {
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
    assert_eq!(branch, format!("kanban/{id}"));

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
                head: head.clone(),
                usage: None,
            },
        )
        .await
        .unwrap();

    (id, head)
}

pub(crate) async fn move_to(daemon: &Daemon, id: i64, station: &str) -> (StatusCode, Value) {
    let response = daemon
        .send(with_json(
            authed("POST", &format!("/api/tickets/{id}/move")),
            &json!({ "station": station }),
        ))
        .await;
    let status = response.status();

    (status, json_body(response).await)
}

async fn ticket_activity(daemon: &Daemon, id: i64) -> Vec<Value> {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/tickets/{id}/activity"))))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    json_body(response).await["items"].as_array().unwrap().clone()
}

pub(crate) async fn ticket(daemon: &Daemon, id: i64) -> Value {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/tickets/{id}"))))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    json_body(response).await
}

/// Moves the ticket to `awaiting_approval`, which opens the PR on the mock.
pub(crate) async fn open_the_pr(daemon: &Daemon, id: i64) -> Value {
    let (status, moved) = move_to(daemon, id, "awaiting_approval").await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["station"], "awaiting_approval");

    moved
}

#[tokio::test]
async fn moving_to_awaiting_approval_pushes_the_branch_and_opens_a_pr_with_the_pm_report() {
    let (bare, repo) = repo_with_remote();
    let (api, shared) = mock_github().await;
    let daemon = github_daemon(repo.path(), &api);
    let (id, _head) = ticket_with_finished_job(&daemon, repo.path()).await;

    let moved = open_the_pr(&daemon, id).await;

    // The branch was pushed to the remote before the PR was opened.
    let remote_branches = git(bare.path(), &["branch", "--list"]);
    assert!(remote_branches.contains(&format!("kanban/{id}")), "{remote_branches}");

    // The PR was opened with the ticket as title and the branch as head, on base main.
    let opened = shared.lock().unwrap().opened.clone();
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(opened[0]["head"], format!("kanban/{id}"));
    assert_eq!(opened[0]["base"], "main");
    assert_eq!(opened[0]["title"], format!("#{id} Do the thing"));
    assert!(opened[0]["body"].as_str().unwrap().contains("Branch `kanban/"));

    // Every call carried the resolved token.
    assert!(
        shared
            .lock()
            .unwrap()
            .authorizations
            .iter()
            .all(|value| value == "Bearer test-token")
    );

    // The activity tells the story and the ticket shows the PR.
    let activity = ticket_activity(&daemon, id).await;
    let opened_row = activity
        .iter()
        .find(|row| row["kind"] == "forge.pr_opened")
        .expect("a forge.pr_opened row");
    assert_eq!(opened_row["actor"], "daemon");
    assert_eq!(opened_row["data"]["pr"], 7);
    assert_eq!(opened_row["data"]["url"], "https://github.com/o/r/pull/7");
    assert_eq!(opened_row["data"]["branch"], format!("kanban/{id}"));

    let ticket = ticket(&daemon, id).await;
    assert_eq!(ticket["pr"]["number"], 7);
    assert_eq!(ticket["pr"]["url"], "https://github.com/o/r/pull/7");
    assert_eq!(moved["pr"]["number"], 7);

    // The prs row is open.
    let row = daemon.state.store.pr(id).await.unwrap().expect("a prs row");
    assert_eq!(row.state, "open");
    assert_eq!(row.head, HEAD_SHA);
}

#[tokio::test]
async fn moving_to_awaiting_approval_without_a_finished_branch_is_a_409_and_opens_nothing() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_github().await;
    let daemon = github_daemon(repo.path(), &api);
    let created = daemon.create("No work yet").await;
    let id = created["id"].as_i64().unwrap();

    let (status, body) = move_to(&daemon, id, "awaiting_approval").await;

    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["message"].as_str().unwrap().contains("no finished job"), "{body}");
    assert!(shared.lock().unwrap().opened.is_empty());
}

#[tokio::test]
async fn the_poller_merges_an_approved_pr_with_green_checks_and_moves_the_ticket_to_done() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_github().await;
    let daemon = github_daemon(repo.path(), &api);
    let (id, _head) = ticket_with_finished_job(&daemon, repo.path()).await;
    open_the_pr(&daemon, id).await;

    *shared.lock().unwrap() = MockGh::with_review("alice", "APPROVED");

    flow::poll_once(&daemon.state).await;

    let ticket = ticket(&daemon, id).await;
    assert_eq!(ticket["station"], "done", "{ticket}");

    // The forge was asked to merge with the merge method.
    let merged = shared.lock().unwrap().merged.clone();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0]["merge_method"], "merge");

    let activity = ticket_activity(&daemon, id).await;
    let merged_row = activity
        .iter()
        .find(|row| row["kind"] == "forge.merged")
        .expect("a forge.merged row");
    assert_eq!(merged_row["data"]["pr"], 7);
    assert_eq!(merged_row["data"]["commit"], "m".repeat(40));

    let row = daemon.state.store.pr(id).await.unwrap().expect("a prs row");
    assert_eq!(row.state, "merged");
}

#[tokio::test]
async fn an_approval_from_a_non_reviewer_or_from_the_bot_does_not_merge() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_github().await;
    let daemon = github_daemon(repo.path(), &api);
    let (id, _head) = ticket_with_finished_job(&daemon, repo.path()).await;
    open_the_pr(&daemon, id).await;

    for author in ["mallory", "kanban-bot"] {
        *shared.lock().unwrap() = MockGh::with_review(author, "APPROVED");

        flow::poll_once(&daemon.state).await;

        let ticket = ticket(&daemon, id).await;
        assert_eq!(ticket["station"], "awaiting_approval", "{author} must not approve");
        assert!(shared.lock().unwrap().merged.is_empty());
    }
}

#[tokio::test]
async fn pending_checks_do_not_merge_even_when_approved() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_github().await;
    let daemon = github_daemon(repo.path(), &api);
    let (id, _head) = ticket_with_finished_job(&daemon, repo.path()).await;
    open_the_pr(&daemon, id).await;

    let mut mock = MockGh::with_review("alice", "APPROVED");
    mock.check_runs = vec![json!({ "id": 8, "name": "build", "status": "in_progress", "conclusion": null })];
    *shared.lock().unwrap() = mock;

    flow::poll_once(&daemon.state).await;

    let ticket = ticket(&daemon, id).await;
    assert_eq!(ticket["station"], "awaiting_approval");
    assert!(shared.lock().unwrap().merged.is_empty());
}

#[tokio::test]
async fn changes_requested_bounces_the_ticket_to_dev_in_a_new_round_with_the_comments_as_findings() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_github().await;
    let daemon = github_daemon(repo.path(), &api);
    let (id, _head) = ticket_with_finished_job(&daemon, repo.path()).await;
    open_the_pr(&daemon, id).await;

    let mut mock = MockGh::with_review("alice", "CHANGES_REQUESTED");
    mock.comments = vec![json!({ "user": { "login": "alice" }, "body": "Please add a test." })];
    *shared.lock().unwrap() = mock;

    flow::poll_once(&daemon.state).await;

    let ticket = ticket(&daemon, id).await;
    assert_eq!(ticket["station"], "dev", "{ticket}");
    assert_eq!(ticket["round"], 1, "the bounce starts a new round");

    let activity = ticket_activity(&daemon, id).await;
    let row = activity
        .iter()
        .find(|row| row["kind"] == "forge.changes_requested")
        .expect("a forge.changes_requested row");
    assert_eq!(row["data"]["pr"], 7);
    assert_eq!(row["data"]["findings"][0]["body"], "Please add a test.");
    assert!(shared.lock().unwrap().merged.is_empty());
}

#[tokio::test]
async fn moving_to_merge_requires_an_open_pr_and_merges_it_when_approved() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_github().await;
    let daemon = github_daemon(repo.path(), &api);
    let (id, _head) = ticket_with_finished_job(&daemon, repo.path()).await;

    // No PR yet: 409 before the ticket moves.
    let (status, body) = move_to(&daemon, id, "merge").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["message"].as_str().unwrap().contains("no pull request"), "{body}");
    assert_eq!(ticket(&daemon, id).await["station"], "dev");

    open_the_pr(&daemon, id).await;

    // Open but not approved: 409, ticket stays at awaiting_approval.
    *shared.lock().unwrap() = MockGh::default();
    let (status, body) = move_to(&daemon, id, "merge").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["message"].as_str().unwrap().contains("not approved"), "{body}");
    assert_eq!(ticket(&daemon, id).await["station"], "awaiting_approval");

    // Approved with green checks: merged through the API, ticket done.
    *shared.lock().unwrap() = MockGh::with_review("alice", "APPROVED");
    let (status, moved) = move_to(&daemon, id, "merge").await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["station"], "done");
    assert_eq!(shared.lock().unwrap().merged.len(), 1);

    let activity = ticket_activity(&daemon, id).await;
    assert!(activity.iter().any(|row| row["kind"] == "forge.merged"));
}

#[tokio::test]
async fn a_forge_side_merge_conflict_sends_the_ticket_back_to_dev() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_github().await;
    let daemon = github_daemon(repo.path(), &api);
    let (id, _head) = ticket_with_finished_job(&daemon, repo.path()).await;
    open_the_pr(&daemon, id).await;

    let mut mock = MockGh::with_review("alice", "APPROVED");
    mock.merge_status = 409;
    *shared.lock().unwrap() = mock;

    let (status, moved) = move_to(&daemon, id, "merge").await;

    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["station"], "dev", "a conflict goes back to dev");

    let activity = ticket_activity(&daemon, id).await;
    let row = activity
        .iter()
        .find(|row| row["kind"] == "forge.merge_failed")
        .expect("a forge.merge_failed row");
    assert_eq!(row["data"]["pr"], 7);
}

#[tokio::test]
async fn the_pm_move_over_mcp_opens_the_pr_the_same_way() {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_github().await;
    let daemon = github_daemon(repo.path(), &api);
    let (id, _head) = ticket_with_finished_job(&daemon, repo.path()).await;

    let rpc = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "ticket_move", "arguments": { "id": id, "station": "awaiting_approval" } }
    });
    let response = daemon
        .send(with_json(
            authed("POST", "/mcp").header("Accept", "application/json, text/event-stream"),
            &rpc,
        ))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let reply = json_body(response).await;
    assert_eq!(reply["result"]["isError"], false, "{reply}");

    let ticket = ticket(&daemon, id).await;
    assert_eq!(ticket["station"], "awaiting_approval");
    assert_eq!(ticket["pr"]["number"], 7);
    assert_eq!(shared.lock().unwrap().opened.len(), 1);
}

async fn pr_action(d: &Daemon, body: Value) -> (StatusCode, Value) {
    let r = d.send(with_json(authed("POST", "/api/tickets/1/pr"), &body)).await;
    (r.status(), json_body(r).await)
}

#[tokio::test]
async fn solo_merge_requires_opt_in_green_checks_and_the_reviewed_sha() {
    for solo in [false, true] {
        let (_bare, repo) = repo_with_remote();
        let (api, mock) = mock_github().await;
        let d = configured_github(repo.path(), &api, solo);
        let (id, _) = ticket_with_finished_job(&d, repo.path()).await;
        open_the_pr(&d, id).await;
        let approve = json!({"action":"approve","head":HEAD_SHA});
        if !solo {
            assert_eq!(pr_action(&d, approve).await.0, StatusCode::FORBIDDEN);
            continue;
        }
        assert_eq!(
            pr_action(&d, json!({"action":"approve","head":"stale"})).await.0,
            StatusCode::CONFLICT
        );
        for state in ["failure", "pending"] {
            mock.lock().unwrap().status = state.into();
            assert_eq!(pr_action(&d, approve.clone()).await.0, StatusCode::CONFLICT);
        }
        mock.lock().unwrap().status = "success".into();
        mock.lock().unwrap().no_status = true;
        assert_eq!(pr_action(&d, approve.clone()).await.0, StatusCode::CONFLICT);
        mock.lock().unwrap().no_status = false;
        mock.lock().unwrap().reviews = MockGh::with_review("lee", "CHANGES_REQUESTED").reviews;
        assert_eq!(pr_action(&d, approve.clone()).await.0, StatusCode::CONFLICT);
        mock.lock().unwrap().reviews.clear();
        assert!(mock.lock().unwrap().merged.is_empty());
        let (code, result) = pr_action(&d, approve).await;
        assert_eq!(code, StatusCode::OK, "{result}");
        assert_eq!(result["station"], "done");
        assert_eq!(mock.lock().unwrap().merged[0]["sha"], HEAD_SHA);
    }
}

#[tokio::test]
async fn failed_checks_support_a_targeted_retry_and_one_isolated_repair() {
    let (bare, repo) = repo_with_remote();
    let (api, mock) = mock_github().await;
    let d = github_daemon(repo.path(), &api);
    let (id, head) = ticket_with_finished_job(&d, repo.path()).await;
    open_the_pr(&d, id).await;
    {
        let mut m = mock.lock().unwrap();
        m.head = Some(head.clone());
        m.check_runs = vec![
            json!({"id":42,"name":"Windows","status":"completed","conclusion":"failure","app":{"slug":"github-actions"},"details_url":"https://github.com/o/r/actions/runs/4/job/42"}),
        ];
    }
    let status = json_body(d.send(without_body(authed("GET", "/api/tickets/1/pr"))).await).await;
    assert_eq!(status["state"], "failed", "{status}");
    assert_eq!(status["failures"][0]["job"], 42);
    for (job, code) in [(12, StatusCode::CONFLICT), (42, StatusCode::OK)] {
        assert_eq!(
            pr_action(&d, json!({"action":"retry","head":head,"job":job})).await.0,
            code
        );
    }
    assert_eq!(mock.lock().unwrap().retries, 1);
    let fix = json!({"action":"fix","head":head,"details":""});
    let (code, refused) = pr_action(&d, fix.clone()).await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert!(refused["message"].as_str().unwrap().contains("No actionable error"));
    mock.lock().unwrap().job_log="setup\n2026-12-14T16:21:47Z \x1b[31merror:\x1b[0m variable does not need to be mutable\n --> crates\\runner\\src\\codex_auth.rs:61:9\nhelp: remove this mut\n##[error]Process completed with exit code 101.".into();
    let (code, t) = pr_action(&d, fix.clone()).await;
    assert_eq!(code, StatusCode::OK, "{t}");
    assert_eq!(t["station"], "awaiting_approval");
    assert_eq!(t["job"]["role"], "backend");
    assert_eq!(pr_action(&d, fix).await.0, StatusCode::CONFLICT);
    use crate::runner::{connect, hello, next, send, until_state};
    let mut client = connect(d.listen().await).await;
    send(&mut client, &hello(1, &["claude"], &["process"])).await;
    assert_eq!(next(&mut client).await.unwrap()["type"], "welcome");
    let start = next(&mut client).await.unwrap();
    assert_eq!(start["branch"], "kanban/1");
    let prompt = start["agent"]["prompt"].as_str().unwrap();
    assert!(prompt.contains("Windows"));
    assert!(prompt.contains("error: variable does not need to be mutable"));
    assert!(prompt.contains("codex_auth.rs:61:9"));
    assert!(!prompt.contains("exit code 101"));
    assert!(start["mcp_token"].as_str().unwrap_or_default().is_empty());
    let job = start["job_id"].as_i64().unwrap();
    git(repo.path(), &["checkout", "--quiet", "kanban/1"]);
    git(repo.path(), &["commit", "--allow-empty", "--quiet", "-m", "repair"]);
    let fixed = git(repo.path(), &["rev-parse", "HEAD"]);
    git(repo.path(), &["checkout", "--quiet", "main"]);
    send(
        &mut client,
        &json!({"type":"done","job_id":job,"branch":"kanban/1","head":fixed,"summary":"Repaired"}),
    )
    .await;
    until_state(&d, job, "done").await;
    assert_eq!(git(bare.path(), &["rev-parse", "kanban/1"]), fixed);
    assert_eq!(d.state.store.pr(id).await.unwrap().unwrap().head, fixed);
    assert_eq!(ticket(&d, id).await["station"], "awaiting_approval");
}

#[tokio::test]
async fn external_merge_finishes_solo_ticket_without_merging_again() {
    for manual in [true, false] {
        let (_bare, repo) = repo_with_remote();
        let (api, mock) = mock_github().await;
        let d = configured_github(repo.path(), &api, true);
        let (id, _) = ticket_with_finished_job(&d, repo.path()).await;
        open_the_pr(&d, id).await;
        mock.lock().unwrap().closed = Some(false);
        flow::poll_once(&d.state).await;
        assert_eq!(ticket(&d, id).await["station"], "awaiting_approval");
        mock.lock().unwrap().closed = Some(true);
        if manual {
            assert_eq!(move_to(&d, id, "merge").await.0, StatusCode::OK);
        } else {
            flow::poll_once(&d.state).await;
        }
        assert_eq!(ticket(&d, id).await["station"], "done");
        assert_eq!(d.state.store.pr(id).await.unwrap().unwrap().state, "merged");
        assert!(mock.lock().unwrap().merged.is_empty());
    }
}

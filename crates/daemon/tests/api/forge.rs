//! The plain-git forge (design 10): approving a ticket on the board (moving it to `merge`) makes the daemon merge
//! the ticket's branch into the remote's base branch and push it — over real git repositories in temporary folders.

use std::path::Path;
use std::process::Command as StdCommand;

use axum::http::StatusCode;
use harness_useful_kanban::project::Project;
use harness_useful_kanban::squad::{Harness, Squad};
use harness_useful_kanban::store::JobOutcome;
use harness_useful_kanban_protocol::RuntimeKind;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::{Daemon, authed, json_body, with_json, without_body};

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

/// A daemon whose `[project] repo` is `repo`, merging into `origin/main`.
fn daemon_with_repo(repo: &Path) -> Daemon {
    Daemon::configured(Squad::default(), |state| {
        state.with_project(Project {
            repo: Some(repo.to_owned()),
            base_ref: "main".to_owned(),
            ..Project::default()
        })
    })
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

async fn ticket_activity(daemon: &Daemon, id: i64) -> Vec<Value> {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/tickets/{id}/activity"))))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    json_body(response).await["items"].as_array().unwrap().clone()
}

async fn ticket(daemon: &Daemon, id: i64) -> Value {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/tickets/{id}"))))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    json_body(response).await
}

/// Creates a ticket, moves it to `dev`, dispatches a job and claims it (which sets its branch `kanban/<id>`), makes
/// that branch in the repo with one commit — the agent's work — and finishes the job done at its head.
async fn ticket_with_finished_job(daemon: &Daemon, repo: &Path) -> (i64, String) {
    let created = daemon.create("Do the thing").await;
    let id = created["id"].as_i64().unwrap();

    let (status, _) = move_to(daemon, id, "dev").await;
    assert_eq!(status, StatusCode::OK);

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

    // The agent's commit on the job's branch.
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

#[tokio::test]
async fn approving_a_ticket_merges_its_branch_into_the_remote_base_branch_and_moves_it_to_done() {
    let (bare, repo) = repo_with_remote();
    let daemon = daemon_with_repo(repo.path());
    let local_main = git(repo.path(), &["rev-parse", "main"]);
    let (id, head) = ticket_with_finished_job(&daemon, repo.path()).await;

    let (status, moved) = move_to(&daemon, id, "merge").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(moved["station"], "done");

    // The remote's main has the merge with the branch's commit; the local checkout is untouched.
    let remote_log = git(bare.path(), &["log", "--format=%s", "main"]);
    assert!(remote_log.contains("the work"), "{remote_log}");
    assert_eq!(git(repo.path(), &["rev-parse", "main"]), local_main);

    // The activity tells the story: moved to merge, merged by the daemon, moved to done.
    let activity = ticket_activity(&daemon, id).await;
    let kinds: Vec<&str> = activity.iter().map(|row| row["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"forge.merged"), "{kinds:?}");

    let merged = activity
        .iter()
        .find(|row| row["kind"] == "forge.merged")
        .expect("a forge.merged row");
    assert_eq!(merged["actor"], "daemon");
    assert_eq!(merged["station"], "merge");
    assert_eq!(merged["data"]["branch"], format!("kanban/{id}"));
    assert_eq!(merged["data"]["head"], head);
    assert_eq!(merged["data"]["remote"], "origin");
    assert_eq!(merged["data"]["base_branch"], "main");
    assert_eq!(merged["data"]["commit"].as_str().unwrap().len(), 40);

    // The newest move is into done.
    let last_move = activity.iter().find(|row| row["kind"] == "ticket.moved").unwrap();
    assert_eq!(last_move["data"]["to"], "done");
}

#[tokio::test]
async fn a_merge_conflict_sends_the_ticket_back_to_dev_and_pushes_nothing() {
    let (bare, repo) = repo_with_remote();
    let daemon = daemon_with_repo(repo.path());
    let (id, _) = ticket_with_finished_job(&daemon, repo.path()).await;

    // Someone pushes a conflicting change to the remote's main after the branch was made.
    std::fs::write(repo.path().join("done.txt"), "conflicting\n").unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "--quiet", "-m", "remote moves"]);
    git(repo.path(), &["push", "--quiet", "origin", "main"]);
    let remote_main = git(bare.path(), &["rev-parse", "main"]);

    let (status, moved) = move_to(&daemon, id, "merge").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(moved["station"], "dev", "a conflict goes back to dev");
    assert_eq!(
        git(bare.path(), &["rev-parse", "main"]),
        remote_main,
        "nothing was pushed"
    );

    let activity = ticket_activity(&daemon, id).await;
    let failed = activity
        .iter()
        .find(|row| row["kind"] == "forge.merge_failed")
        .expect("a forge.merge_failed row");
    assert_eq!(failed["actor"], "daemon");
    assert_eq!(failed["data"]["branch"], format!("kanban/{id}"));
    assert!(
        failed["data"]["error"].as_str().unwrap().contains("kanban/"),
        "{}",
        failed["data"]["error"]
    );

    // And the ticket can be approved again once the conflict is dealt with.
    let (status, _) = move_to(&daemon, id, "merge").await;
    assert_eq!(status, StatusCode::OK, "the same conflict is reported again");
    assert_eq!(ticket(&daemon, id).await["station"], "dev");
}

#[tokio::test]
async fn moving_to_merge_without_a_project_repo_is_a_conflict_and_the_ticket_does_not_move() {
    let daemon = Daemon::new();
    let created = daemon.create("No repo configured").await;
    let id = created["id"].as_i64().unwrap();

    let (status, body) = move_to(&daemon, id, "merge").await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["message"].as_str().unwrap().contains("[project] repo"), "{body}");
    assert_eq!(ticket(&daemon, id).await["station"], "backlog");
}

#[tokio::test]
async fn moving_to_merge_without_a_finished_branch_is_a_conflict_and_the_ticket_does_not_move() {
    let (_bare, repo) = repo_with_remote();
    let daemon = daemon_with_repo(repo.path());
    let created = daemon.create("Nothing finished").await;
    let id = created["id"].as_i64().unwrap();

    let (status, body) = move_to(&daemon, id, "merge").await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["message"].as_str().unwrap().contains("no finished job"), "{body}");
    assert_eq!(ticket(&daemon, id).await["station"], "backlog");
}

#[tokio::test]
async fn moving_a_missing_ticket_to_merge_is_not_found() {
    let (_bare, repo) = repo_with_remote();
    let daemon = daemon_with_repo(repo.path());

    let (status, _) = move_to(&daemon, 99, "merge").await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

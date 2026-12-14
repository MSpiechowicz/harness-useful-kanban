//! The forge webhook endpoint (design 10): `POST /webhooks/<forge>` verifies the forge's signature over the raw body
//! and wakes the poller at once, so an approval is seen immediately instead of on the next 10 s poll. The endpoint
//! takes no board token — the signature is the credential — but refuses a foreign `Origin`.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode};
use harness_useful_kanban::forge;
use harness_useful_kanban::project::{ApiForgeProject, ForgeKind, Project};
use harness_useful_kanban::squad::Squad;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::forge_github::{
    MockGh, github_daemon, mock_github, open_the_pr, repo_with_remote, ticket, ticket_with_finished_job,
};
use crate::support::{Daemon, request};

/// The webhook secret the test daemons resolve `env://…_WEBHOOK_SECRET` to.
const SECRET: &str = "whsec-test";

/// `hex(HMAC-SHA256(key, body))`, computed independently of the daemon's own helper.
pub(crate) fn hmac_sha256_hex(key: &[u8], body: &[u8]) -> String {
    let mut key = if key.len() > 64 {
        Sha256::digest(key).to_vec()
    } else {
        key.to_vec()
    };
    key.resize(64, 0);

    let inner_pad: Vec<u8> = key.iter().map(|byte| byte ^ 0x36).collect();
    let outer_pad: Vec<u8> = key.iter().map(|byte| byte ^ 0x5c).collect();

    let mut inner = Sha256::new();
    inner.update(&inner_pad);
    inner.update(body);

    let mut outer = Sha256::new();
    outer.update(&outer_pad);
    outer.update(inner.finalize());

    outer.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A signed `POST /webhooks/github` with a `pull_request_review` payload.
pub(crate) fn github_webhook(body: &Value, signature: &str) -> Request<Body> {
    request("POST", "/webhooks/github")
        .header("content-type", "application/json")
        .header("X-GitHub-Event", "pull_request_review")
        .header("X-Hub-Signature-256", format!("sha256={signature}"))
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn signed_github_webhook(body: &Value) -> Request<Body> {
    github_webhook(body, &hmac_sha256_hex(SECRET.as_bytes(), body.to_string().as_bytes()))
}

/// A ticket at `awaiting_approval` with PR #7 open on the mock, against the github daemon.
async fn daemon_with_open_pr() -> (Daemon, crate::forge_github::Shared, i64) {
    let (_bare, repo) = repo_with_remote();
    let (api, shared) = mock_github().await;
    let daemon = github_daemon(repo.path(), &api);
    let (id, _head) = ticket_with_finished_job(&daemon, repo.path()).await;
    open_the_pr(&daemon, id).await;

    (daemon, shared, id)
}

#[tokio::test]
async fn a_verified_webhook_wakes_the_poller_and_merges_an_approved_pr() {
    let (daemon, shared, id) = daemon_with_open_pr().await;
    *shared.lock().unwrap() = MockGh::with_review("alice", "APPROVED");

    let body = json!({ "action": "submitted", "pull_request": { "number": 7 } });
    let response = daemon.send(signed_github_webhook(&body)).await;

    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(ticket(&daemon, id).await["station"], "done");
    assert_eq!(
        shared.lock().unwrap().merged.len(),
        1,
        "the webhook made the poller merge"
    );
}

#[tokio::test]
async fn a_wrong_or_missing_signature_is_refused_and_nothing_is_polled() {
    let (daemon, shared, id) = daemon_with_open_pr().await;
    *shared.lock().unwrap() = MockGh::with_review("alice", "APPROVED");

    let body = json!({ "action": "submitted", "pull_request": { "number": 7 } });

    // A signature over a different body.
    let forged = github_webhook(&body, &hmac_sha256_hex(SECRET.as_bytes(), b"other body"));
    let response = daemon.send(forged).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // No signature header at all.
    let unsigned = request("POST", "/webhooks/github")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = daemon.send(unsigned).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // The board token does not unlock a webhook either.
    let with_token = crate::support::authed("POST", "/webhooks/github")
        .header(
            "X-Hub-Signature-256",
            format!("sha256={}", hmac_sha256_hex(SECRET.as_bytes(), b"x")),
        )
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = daemon.send(with_token).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    assert_eq!(ticket(&daemon, id).await["station"], "awaiting_approval");
    assert!(shared.lock().unwrap().merged.is_empty());
}

#[tokio::test]
async fn a_webhook_for_a_forge_the_daemon_does_not_use_is_not_found() {
    let (daemon, _shared, _id) = daemon_with_open_pr().await;

    for forge in ["gitlab", "gitea", "plain", "bitbucket"] {
        let request = request("POST", &format!("/webhooks/{forge}"))
            .body(Body::from("{}"))
            .unwrap();
        let response = daemon.send(request).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{forge}");
    }
}

#[tokio::test]
async fn a_webhook_with_a_foreign_origin_is_refused_even_with_a_valid_signature() {
    let (daemon, _shared, _id) = daemon_with_open_pr().await;

    let body = json!({ "pull_request": { "number": 7 } });
    let signature = hmac_sha256_hex(SECRET.as_bytes(), body.to_string().as_bytes());
    let request = request("POST", "/webhooks/github")
        .header("content-type", "application/json")
        .header("X-Hub-Signature-256", format!("sha256={signature}"))
        .header("Origin", "http://evil.example")
        .body(Body::from(body.to_string()))
        .unwrap();

    let response = daemon.send(request).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn without_a_webhook_secret_the_endpoint_is_closed() {
    let (_bare, repo) = repo_with_remote();
    let (api, _shared) = mock_github().await;

    let project = Project {
        repo: Some(repo.path().to_owned()),
        forge: ForgeKind::GitHub(ApiForgeProject {
            solo_approval: None,
            slug: "o/r".to_owned(),
            token: "env://TEST_GH_TOKEN".to_owned(),
            api,
            reviewers: vec!["alice".to_owned()],
            webhook_secret: None,
        }),
        ..Project::default()
    };
    let daemon = Daemon::configured(Squad::default(), |state| {
        state.with_project(project.clone()).with_forge(forge::build(
            &project,
            Arc::new(|name| (name == "TEST_GH_TOKEN").then(|| "test-token".to_owned())),
        ))
    });

    let body = json!({ "pull_request": { "number": 7 } });
    let signature = hmac_sha256_hex(SECRET.as_bytes(), body.to_string().as_bytes());
    let response = daemon.send(github_webhook(&body, &signature)).await;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_gitea_and_gitlab_signatures_verify_the_same_way() {
    let env = Arc::new(|name: &str| match name {
        "HOOK" => Some(SECRET.to_owned()),
        _ => None,
    });

    let gitea = forge::build(
        &Project {
            forge: ForgeKind::Gitea(ApiForgeProject {
                solo_approval: None,
                slug: "o/r".to_owned(),
                token: "env://T".to_owned(),
                api: "http://127.0.0.1:1".to_owned(),
                reviewers: Vec::new(),
                webhook_secret: Some("env://HOOK".to_owned()),
            }),
            ..Project::default()
        },
        env.clone(),
    );

    let body = br#"{"action": "reviewed", "pull_request": {"number": 7}}"#;
    let signature = hmac_sha256_hex(SECRET.as_bytes(), body);

    let mut headers = HeaderMap::new();
    headers.insert("X-Gitea-Signature", HeaderValue::from_str(&signature).unwrap());
    let event = gitea.verify_webhook(&headers, body).await.unwrap();
    assert_eq!(event.pr_number, Some(7));

    let mut wrong = HeaderMap::new();
    wrong.insert("X-Gitea-Signature", HeaderValue::from_static("00"));
    assert!(gitea.verify_webhook(&wrong, body).await.is_err());

    let gitlab = forge::build(
        &Project {
            forge: ForgeKind::GitLab(ApiForgeProject {
                solo_approval: None,
                slug: "g/p".to_owned(),
                token: "env://T".to_owned(),
                api: "http://127.0.0.1:1".to_owned(),
                reviewers: Vec::new(),
                webhook_secret: Some("env://HOOK".to_owned()),
            }),
            ..Project::default()
        },
        env,
    );

    let body = br#"{"object_attributes": {"iid": 12}}"#;
    let mut headers = HeaderMap::new();
    headers.insert("X-Gitlab-Token", HeaderValue::from_static(SECRET));
    let event = gitlab.verify_webhook(&headers, body).await.unwrap();
    assert_eq!(event.pr_number, Some(12));

    let mut wrong = HeaderMap::new();
    wrong.insert("X-Gitlab-Token", HeaderValue::from_static("nope"));
    assert!(gitlab.verify_webhook(&wrong, body).await.is_err());
}

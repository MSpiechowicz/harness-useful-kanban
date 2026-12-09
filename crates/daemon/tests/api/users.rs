//! Multi-user sign-in (design 12): a username and password alongside the daemon token — `POST /api/session`
//! takes either, `GET /api/session` tells who the session is, and `/api/users` lists users (any sign-in) and
//! creates them (bearer token only).

use axum::http::StatusCode;
use axum::http::header::{COOKIE, SET_COOKIE};
use serde_json::{Value, json};

use crate::support::{Daemon, TOKEN, authed, json_body, request, with_json, without_body};

/// Signs in with a password and returns the session cookie (`harness_kanban=<id>`).
async fn sign_in_password(daemon: &Daemon, username: &str, password: &str) -> (StatusCode, String) {
    let response = daemon
        .send(with_json(
            request("POST", "/api/session"),
            &json!({ "username": username, "password": password }),
        ))
        .await;
    let status = response.status();
    let cookie = response
        .headers()
        .get(SET_COOKIE)
        .map(|value| value.to_str().unwrap().split(';').next().unwrap().to_owned())
        .unwrap_or_default();

    (status, cookie)
}

/// A request carrying the session cookie, like the board sends (with the CSRF header on changes).
fn with_cookie(builder: axum::http::request::Builder, cookie: &str, csrf: bool) -> axum::http::request::Builder {
    let builder = builder.header(COOKIE, cookie);

    if csrf {
        builder.header("X-Harness-Kanban", "1")
    } else {
        builder
    }
}

#[tokio::test]
async fn a_user_signs_in_with_a_password_and_the_session_names_them() {
    let daemon = Daemon::new();
    daemon.state.store.create_user("alice", "correct horse").await.unwrap();

    let (status, cookie) = sign_in_password(&daemon, "alice", "correct horse").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(cookie.starts_with("harness_kanban="));

    // The session works like a token session on /api, CSRF header included.
    let response = daemon
        .send(with_json(
            with_cookie(request("POST", "/api/tickets"), &cookie, true),
            &json!({ "title": "Via password" }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);

    // And it names the user.
    let response = daemon
        .send(without_body(with_cookie(
            request("GET", "/api/session"),
            &cookie,
            false,
        )))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["user"]["username"], "alice");
    assert_eq!(body["user"]["id"], 1);
}

#[tokio::test]
async fn a_wrong_password_or_an_unknown_user_is_a_401_alike() {
    let daemon = Daemon::new();
    daemon.state.store.create_user("alice", "correct horse").await.unwrap();

    for body in [
        json!({ "username": "alice", "password": "wrong" }),
        json!({ "username": "mallory", "password": "correct horse" }),
    ] {
        let response = daemon.send(with_json(request("POST", "/api/session"), &body)).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{body}");
    }
}

#[tokio::test]
async fn a_token_session_names_no_user() {
    let daemon = Daemon::new();
    let cookie = format!("harness_kanban={}", daemon.sign_in().await);

    let response = daemon
        .send(without_body(with_cookie(
            request("GET", "/api/session"),
            &cookie,
            false,
        )))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_body(response).await["user"], Value::Null);
}

#[tokio::test]
async fn a_cookie_change_without_the_csrf_header_is_forbidden_but_reads_work() {
    let daemon = Daemon::new();
    daemon.state.store.create_user("alice", "pw").await.unwrap();
    let (_, cookie) = sign_in_password(&daemon, "alice", "pw").await;

    let response = daemon
        .send(with_json(
            with_cookie(request("POST", "/api/tickets"), &cookie, false),
            &json!({ "title": "No CSRF" }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = daemon
        .send(without_body(with_cookie(request("GET", "/api/board"), &cookie, false)))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn users_are_listed_for_any_sign_in_and_created_only_by_the_bearer_token() {
    let daemon = Daemon::new();
    daemon.state.store.create_user("alice", "pw").await.unwrap();

    // Listing needs a sign-in, any one.
    let response = daemon.send(without_body(request("GET", "/api/users"))).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = daemon.send(without_body(authed("GET", "/api/users"))).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body.as_array().unwrap().len(), 1);
    assert_eq!(body[0]["username"], "alice");
    assert!(
        body[0].get("password_hash").is_none(),
        "the hash never leaves the daemon"
    );

    // Creating needs the bearer token: a cookie session gets 403.
    let cookie = format!("harness_kanban={}", daemon.sign_in().await);
    let response = daemon
        .send(with_json(
            with_cookie(request("POST", "/api/users"), &cookie, true),
            &json!({ "username": "bob", "password": "pw2" }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    // With the bearer token it works.
    let response = daemon
        .send(with_json(
            authed("POST", "/api/users"),
            &json!({ "username": "bob", "password": "pw2" }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(json_body(response).await["user"]["username"], "bob");

    // A taken username is a 409, an invalid one a 400, an empty password a 400.
    for (body, expected) in [
        (json!({ "username": "bob", "password": "x" }), StatusCode::CONFLICT),
        (json!({ "username": "-bad", "password": "x" }), StatusCode::BAD_REQUEST),
        (json!({ "username": "carol", "password": "" }), StatusCode::BAD_REQUEST),
    ] {
        let response = daemon.send(with_json(authed("POST", "/api/users"), &body)).await;
        assert_eq!(response.status(), expected, "{body}");
    }

    // The new user can sign in with the password.
    let (status, _) = sign_in_password(&daemon, "bob", "pw2").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn the_bearer_token_still_signs_in_alongside_passwords() {
    let daemon = Daemon::new();
    let response = daemon
        .send(with_json(request("POST", "/api/session"), &json!({ "token": TOKEN })))
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = daemon
        .send(with_json(request("POST", "/api/session"), &json!({ "token": "wrong" })))
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = daemon.send(without_body(authed("GET", "/api/board"))).await;
    assert_eq!(response.status(), StatusCode::OK);
}

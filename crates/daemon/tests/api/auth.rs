//! Who gets in: the token, the cookie, the CSRF header and the `Host` check.

use axum::http::header::{COOKIE, HOST, SET_COOKIE, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, StatusCode};
use serde_json::json;

use crate::support::{Daemon, TOKEN, authed, json_body, request, with_json, without_body};

/// Every route of the API with a method that exists on it.
const ROUTES: [(&str, &str); 15] = [
    ("DELETE", "/api/session"),
    ("GET", "/api/version"),
    ("GET", "/api/board"),
    ("GET", "/api/tickets"),
    ("POST", "/api/tickets"),
    ("GET", "/api/tickets/1"),
    ("POST", "/api/tickets/1/move"),
    ("GET", "/api/tickets/1/activity"),
    ("GET", "/api/tickets/1/comments"),
    ("POST", "/api/tickets/1/comments"),
    ("GET", "/api/activity"),
    ("GET", "/api/preferences"),
    ("GET", "/api/events"),
    ("POST", "/api/attachments"),
    ("GET", "/api/attachments/1"),
];

fn cookie_of(headers: &HeaderMap) -> String {
    headers.get(SET_COOKIE).unwrap().to_str().unwrap().to_owned()
}

#[tokio::test]
async fn every_route_refuses_a_request_without_the_token() {
    let daemon = Daemon::new();

    for (method, uri) in ROUTES {
        let response = daemon.send(without_body(request(method, uri))).await;

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method} {uri}");
        assert_eq!(response.headers().get(WWW_AUTHENTICATE).unwrap(), "Bearer");
        assert_eq!(json_body(response).await["error"], "unauthorized");
    }

    // Also the PUT that shares a path with a GET, and a path that is no route.
    let put = daemon.send(without_body(request("PUT", "/api/preferences"))).await;
    assert_eq!(put.status(), StatusCode::UNAUTHORIZED);

    let unknown = daemon.send(without_body(request("GET", "/api/nope"))).await;
    assert_eq!(unknown.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_wrong_token_is_refused_whatever_carries_it() {
    let daemon = Daemon::new();

    let bearer = request("GET", "/api/board").header("authorization", "Bearer nope");
    assert_eq!(daemon.send(without_body(bearer)).await.status(), 401);

    let cookie = request("GET", "/api/board").header(COOKIE, "harness_kanban=nope");
    assert_eq!(daemon.send(without_body(cookie)).await.status(), 401);

    // A wrong bearer header is not rescued by a good cookie: the header alone decides.
    let session = daemon.sign_in().await;
    let both = request("GET", "/api/board")
        .header("authorization", "Bearer nope")
        .header(COOKIE, format!("harness_kanban={session}"));
    assert_eq!(daemon.send(without_body(both)).await.status(), 401);
}

#[tokio::test]
async fn the_bearer_token_and_the_session_cookie_both_work() {
    let daemon = Daemon::new();

    let bearer = daemon.send(without_body(authed("GET", "/api/board"))).await;
    assert_eq!(bearer.status(), StatusCode::OK);

    let session = daemon.sign_in().await;
    let cookie = request("GET", "/api/board").header(COOKIE, format!("other=1; harness_kanban={session}"));
    assert_eq!(daemon.send(without_body(cookie)).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn the_cookie_never_holds_the_token_and_the_two_credentials_are_not_interchangeable() {
    let daemon = Daemon::new();
    let session = daemon.sign_in().await;

    assert_ne!(session, TOKEN);
    assert_eq!(session.len(), 64);
    assert!(session.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_ne!(daemon.sign_in().await, session, "every sign-in makes a new session");

    // A session id is not a bearer token.
    let bearer = request("GET", "/api/board").header("authorization", format!("Bearer {session}"));
    assert_eq!(
        daemon.send(without_body(bearer)).await.status(),
        StatusCode::UNAUTHORIZED
    );

    // The token is not a session id.
    let cookie = request("GET", "/api/board").header(COOKIE, format!("harness_kanban={TOKEN}"));
    assert_eq!(
        daemon.send(without_body(cookie)).await.status(),
        StatusCode::UNAUTHORIZED
    );

    // Only the hash of the id is stored.
    let conn = rusqlite::Connection::open(daemon.dir.path().join("kanban.sqlite3")).unwrap();
    let stored: Vec<String> = conn
        .prepare("SELECT id_hash FROM sessions")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(stored.len(), 2);
    assert!(!stored.contains(&session));
}

#[tokio::test]
async fn an_expired_session_is_refused_and_pruned_at_the_next_sign_in() {
    let daemon = Daemon::new();
    let session = daemon.sign_in().await;
    let get = || without_body(request("GET", "/api/board").header(COOKIE, format!("harness_kanban={session}")));

    assert_eq!(daemon.send(get()).await.status(), StatusCode::OK);

    let conn = rusqlite::Connection::open(daemon.dir.path().join("kanban.sqlite3")).unwrap();
    conn.execute("UPDATE sessions SET expires_at = 1", []).unwrap();

    assert_eq!(daemon.send(get()).await.status(), StatusCode::UNAUTHORIZED);

    daemon.sign_in().await;
    let left: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 1);
}

#[tokio::test]
async fn a_session_survives_reopening_the_store() {
    let daemon = Daemon::new();
    let session = daemon.sign_in().await;

    let store = harness_useful_kanban::store::Store::open(
        &daemon.dir.path().join("kanban.sqlite3"),
        harness_useful_kanban::events::EventHub::new(),
        harness_useful_kanban::squad::Squad::default(),
        harness_useful_kanban::project::Project::default(),
    )
    .unwrap();
    let state = harness_useful_kanban::AppState::new(
        store,
        TOKEN.to_owned(),
        "127.0.0.1:4327".parse().unwrap(),
        harness_useful_kanban::events::Shutdown::new(),
    );
    let restarted = tower::ServiceExt::oneshot(
        harness_useful_kanban::app(state),
        without_body(request("GET", "/api/board").header(COOKIE, format!("harness_kanban={session}"))),
    )
    .await
    .unwrap();

    assert_eq!(restarted.status(), StatusCode::OK);
}

#[tokio::test]
async fn signing_in_sets_a_strict_http_only_cookie_for_the_right_token_only() {
    let daemon = Daemon::new();

    let wrong = daemon
        .send(with_json(request("POST", "/api/session"), &json!({ "token": "nope" })))
        .await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert!(wrong.headers().get(SET_COOKIE).is_none());

    let right = daemon
        .send(with_json(request("POST", "/api/session"), &json!({ "token": TOKEN })))
        .await;
    assert_eq!(right.status(), StatusCode::NO_CONTENT);

    let cookie = cookie_of(right.headers());
    let attributes: Vec<&str> = cookie.split("; ").collect();
    assert!(attributes[0].starts_with("harness_kanban="));
    assert!(!cookie.contains(TOKEN));
    assert!(attributes.contains(&"Max-Age=2592000"));
    assert!(attributes.contains(&"HttpOnly"));
    assert!(attributes.contains(&"SameSite=Strict"));
    assert!(attributes.contains(&"Path=/"));
}

#[tokio::test]
async fn a_cookie_signed_in_change_needs_the_csrf_header() {
    let daemon = Daemon::new();
    let session = daemon.sign_in().await;
    let create = |extra: Option<&'static str>| {
        let mut builder = request("POST", "/api/tickets").header(COOKIE, format!("harness_kanban={session}"));

        if let Some(value) = extra {
            builder = builder.header("x-harness-kanban", value);
        }

        with_json(builder, &json!({ "title": "From the browser" }))
    };

    assert_eq!(daemon.send(create(None)).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(daemon.send(create(Some("0"))).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(daemon.send(create(Some("1"))).await.status(), StatusCode::CREATED);

    // A comment is a change like any other.
    let comment = |header: bool| {
        let mut builder =
            request("POST", "/api/tickets/1/comments").header(COOKIE, format!("harness_kanban={session}"));

        if header {
            builder = builder.header("x-harness-kanban", "1");
        }

        with_json(builder, &json!({ "body": "From the browser" }))
    };

    assert_eq!(daemon.send(comment(false)).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(daemon.send(comment(true)).await.status(), StatusCode::CREATED);

    // Reading needs no header, and neither does a program sending the bearer token.
    let read = request("GET", "/api/board").header(COOKIE, format!("harness_kanban={session}"));
    assert_eq!(daemon.send(without_body(read)).await.status(), StatusCode::OK);

    let bearer = with_json(authed("POST", "/api/tickets"), &json!({ "title": "From a script" }));
    assert_eq!(daemon.send(bearer).await.status(), StatusCode::CREATED);

    // The CSRF check does not hide a bad token: this is a 401, not a 403.
    let stale = with_json(
        request("POST", "/api/tickets").header(COOKIE, "harness_kanban=nope"),
        &json!({ "title": "x" }),
    );
    assert_eq!(daemon.send(stale).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn signing_out_revokes_the_session_and_clears_the_cookie() {
    let daemon = Daemon::new();
    let session = daemon.sign_in().await;
    let sign_out = |header: bool| {
        let mut builder = request("DELETE", "/api/session").header(COOKIE, format!("harness_kanban={session}"));

        if header {
            builder = builder.header("x-harness-kanban", "1");
        }

        without_body(builder)
    };

    assert_eq!(daemon.send(sign_out(false)).await.status(), StatusCode::FORBIDDEN);

    let response = daemon.send(sign_out(true)).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(cookie_of(response.headers()).contains("Max-Age=0"));

    // The same cookie no longer signs in.
    let read = request("GET", "/api/board").header(COOKIE, format!("harness_kanban={session}"));
    assert_eq!(daemon.send(without_body(read)).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_foreign_host_is_refused_even_with_the_token() {
    let daemon = Daemon::new();

    for host in [
        "evil.example",
        "evil.example:4327",
        "localhost.evil.example",
        "localhost:abc",
    ] {
        for uri in ["/api/board", "/"] {
            let mut request = without_body(authed("GET", uri));
            request.headers_mut().insert(HOST, host.parse().unwrap());

            let response = daemon.send(request).await;

            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{host} {uri}");
            assert_eq!(json_body(response).await["error"], "forbidden");
        }
    }

    let mut hostless = without_body(authed("GET", "/api/board"));
    hostless.headers_mut().remove(HOST);
    assert_eq!(daemon.send(hostless).await.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn loopback_names_are_accepted_with_or_without_a_port() {
    let daemon = Daemon::new();

    for host in [
        "localhost",
        "LOCALHOST:4327",
        "127.0.0.1",
        "127.0.0.1:4327",
        "[::1]",
        "[::1]:4327",
    ] {
        let mut request = without_body(authed("GET", "/api/board"));
        request.headers_mut().insert(HOST, host.parse().unwrap());

        assert_eq!(daemon.send(request).await.status(), StatusCode::OK, "{host}");
    }
}

#[tokio::test]
async fn every_response_carries_the_security_headers() {
    let daemon = Daemon::new();

    let responses = [
        daemon.send(without_body(request("GET", "/api/board"))).await,
        daemon.send(without_body(authed("GET", "/api/board"))).await,
        daemon.send(without_body(request("GET", "/"))).await,
        daemon.send(without_body(request("GET", "/api/nope"))).await,
    ];

    for response in responses {
        let headers = response.headers();

        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(headers["referrer-policy"], "no-referrer");
        assert_eq!(headers["cross-origin-opener-policy"], "same-origin");
        assert_eq!(
            headers["content-security-policy"],
            "default-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
        );
    }
}

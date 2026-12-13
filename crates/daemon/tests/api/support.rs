//! A daemon over a temporary database, and helpers to talk to it.

use std::net::SocketAddr;

use axum::Router;
use axum::body::Body;
use axum::http::header::SET_COOKIE;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use axum::http::request::Builder;
use axum::http::{Request, Response};
use harness_useful_kanban::AppState;
use harness_useful_kanban::events::{EventHub, Shutdown};
use harness_useful_kanban::squad::Squad;
use harness_useful_kanban::store::Store;
use http_body_util::BodyExt;
use serde_json::Value;
use tempfile::TempDir;
use tower::ServiceExt;

pub const TOKEN: &str = "5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e";

pub struct Daemon {
    pub app: Router,
    pub state: AppState,
    pub dir: TempDir,
}

impl Daemon {
    pub fn new() -> Self {
        Self::with_squad(Squad::default())
    }

    /// A daemon whose roles run on `squad`.
    pub fn with_squad(squad: Squad) -> Self {
        Self::configured(squad, |state| state)
    }

    /// A daemon whose roles run on `squad`, with `tweak` applied to its state (a project, a hello timeout).
    pub fn configured(squad: Squad, tweak: impl FnOnce(AppState) -> AppState) -> Self {
        let dir = TempDir::new().unwrap();
        let store = Store::open(
            &dir.path().join("kanban.sqlite3"),
            EventHub::new(),
            squad,
            harness_useful_kanban::project::Project::default(),
        )
        .unwrap();

        // The daemon runs with the projects its database holds, as `serve` starts it.
        let projects = harness_useful_kanban::project::Project::load_all(
            &harness_useful_kanban::db::open(&dir.path().join("kanban.sqlite3")).unwrap(),
        )
        .unwrap();
        let state = tweak(
            AppState::new(
                store,
                TOKEN.to_owned(),
                "127.0.0.1:4327".parse().unwrap(),
                Shutdown::new(),
            )
            .with_projects(projects)
            .with_data_dir(dir.path().to_path_buf())
            .with_database(harness_useful_kanban::db::Backend::Local(
                dir.path().join("kanban.sqlite3"),
            )),
        );

        Self {
            app: harness_useful_kanban::app(state.clone()),
            state,
            dir,
        }
    }

    /// Serves the daemon on a real loopback port, for a client that needs a socket (a WebSocket).
    pub async fn listen(&self) -> SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = self.app.clone();

        tokio::spawn(async move { axum::serve(listener, app).await });

        addr
    }

    pub async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.app.clone().oneshot(request).await.unwrap()
    }

    /// Signs in with the token and returns the session id from the cookie.
    pub async fn sign_in(&self) -> String {
        let response = self
            .send(with_json(
                request("POST", "/api/session"),
                &serde_json::json!({ "token": TOKEN }),
            ))
            .await;
        assert_eq!(response.status(), 204);

        let cookie = response.headers().get(SET_COOKIE).unwrap().to_str().unwrap();

        cookie
            .split(';')
            .next()
            .unwrap()
            .strip_prefix("harness_kanban=")
            .unwrap()
            .to_owned()
    }

    /// Creates a ticket through the API and returns its JSON.
    pub async fn create(&self, title: &str) -> Value {
        let response = self
            .send(with_json(
                authed("POST", "/api/tickets"),
                &serde_json::json!({ "title": title }),
            ))
            .await;
        assert_eq!(response.status(), 201);

        json_body(response).await
    }
}

/// A request to the daemon as a browser on the same machine would send it, without credentials.
pub fn request(method: &str, uri: &str) -> Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(HOST, "localhost:4327")
}

/// As [`request`], with the bearer token.
pub fn authed(method: &str, uri: &str) -> Builder {
    request(method, uri).header(AUTHORIZATION, format!("Bearer {TOKEN}"))
}

pub fn without_body(builder: Builder) -> Request<Body> {
    builder.body(Body::empty()).unwrap()
}

pub fn with_json(builder: Builder, body: &Value) -> Request<Body> {
    builder
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

pub async fn json_body(response: Response<Body>) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();

    serde_json::from_slice(&bytes).unwrap()
}

pub async fn text_body(response: Response<Body>) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();

    String::from_utf8(bytes.to_vec()).unwrap()
}

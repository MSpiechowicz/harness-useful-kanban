//! The runner socket at `/runner`: who may connect, the handshake, which jobs a runner is given, what it reports back,
//! cancellation, and what happens to its jobs when it goes away. Driven through a real listener and a WebSocket client.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

use axum::http::StatusCode;
use axum::http::header::{COOKIE, HOST, ORIGIN};
use futures_util::{SinkExt, StreamExt};
use harness_useful_kanban::model::Job;
use harness_useful_kanban::project::Project;
use harness_useful_kanban::squad::{Harness, RoleConfig, Squad};
use harness_useful_kanban_protocol::{AgentConfig, DaemonMessage, Effort, JobStart, McpServer, Role, Runtime};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::support::{Daemon, TOKEN, authed, json_body, request, with_json, without_body};

pub(crate) const WAIT: Duration = Duration::from_secs(5);

/// Long enough to be sure nothing is coming, short enough to keep the suite fast.
const QUIET: Duration = Duration::from_millis(400);

pub(crate) type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// A daemon with a project, whose developer runs claude `opus` at `high` effort.
fn daemon() -> Daemon {
    Daemon::configured(
        Squad {
            backend: RoleConfig {
                model: Some("opus".to_owned()),
                effort: Some(Effort::High),
                ..RoleConfig::default()
            },
            ..Squad::default()
        },
        |state| {
            state.with_project(Project {
                repo: Some("/work/app".into()),
                base_ref: "main".to_owned(),
                ..Project::default()
            })
        },
    )
}

async fn connect_with(addr: SocketAddr, token: Option<&str>) -> Result<Client, Error> {
    let mut request = format!("ws://{addr}/runner").into_client_request().unwrap();

    if let Some(token) = token {
        request.headers_mut().insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
    }

    Ok(connect_async(request).await?.0)
}

pub(crate) async fn connect(addr: SocketAddr) -> Client {
    connect_with(addr, Some(TOKEN)).await.unwrap()
}

pub(crate) fn hello(major: u32, clis: &[&str], runtimes: &[&str]) -> Value {
    json!({
        "type": "hello",
        "protocol": { "major": major, "minor": 0 },
        "runner_version": "0.0.0-test",
        "capabilities": {
            "clis": clis.iter().map(|name| json!({ "name": name, "version": "1", "logged_in": true })).collect::<Vec<_>>(),
            "labels": [],
            "slots": 1,
            "runtimes": runtimes
        }
    })
}

pub(crate) async fn send(client: &mut Client, message: &Value) {
    client.send(Message::text(message.to_string())).await.unwrap();
}

/// The next text message of the daemon, or `None` when the socket closed.
pub(crate) async fn next(client: &mut Client) -> Option<Value> {
    loop {
        match timeout(WAIT, client.next()).await.expect("the daemon went quiet")? {
            Ok(Message::Text(text)) => return Some(serde_json::from_str(text.as_str()).unwrap()),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// True when nothing arrives for [`QUIET`].
pub(crate) async fn is_quiet(client: &mut Client) -> bool {
    timeout(QUIET, next(client)).await.is_err()
}

/// A connected, welcomed runner that offers claude and plain processes.
async fn runner(addr: SocketAddr) -> Client {
    let mut client = connect(addr).await;
    send(&mut client, &hello(1, &["claude"], &["process"])).await;

    assert_eq!(next(&mut client).await.unwrap()["type"], "welcome");

    client
}

pub(crate) async fn ticket_at(daemon: &Daemon, station: &str) -> i64 {
    let id = daemon.create("A ticket").await["id"].as_i64().unwrap();
    let response = daemon
        .send(with_json(
            authed("POST", &format!("/api/tickets/{id}/move")),
            &json!({ "station": station }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    id
}

pub(crate) async fn dispatch(daemon: &Daemon, ticket: i64) -> Job {
    daemon
        .state
        .store
        .dispatch_job(harness_useful_kanban::store::Actor::User, ticket, None)
        .await
        .unwrap()
}

pub(crate) async fn job(daemon: &Daemon, id: i64) -> Value {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/jobs/{id}"))))
        .await;

    json_body(response).await
}

/// Waits until the job is in `state`.
pub(crate) async fn until_state(daemon: &Daemon, id: i64, state: &str) -> Value {
    let found = timeout(WAIT, async {
        loop {
            let job = job(daemon, id).await;

            if job["state"] == state {
                return job;
            }

            sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    found.unwrap_or_else(|_| panic!("job {id} did not reach {state}"))
}

async fn activity(daemon: &Daemon, ticket: i64) -> Vec<Value> {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/tickets/{ticket}/activity"))))
        .await;
    let mut items = json_body(response).await["items"].as_array().unwrap().clone();
    items.reverse();

    items
}

#[tokio::test]
async fn the_socket_needs_the_bearer_token_and_no_origin_and_a_known_host() {
    let daemon = daemon();
    let upgrade = |builder: axum::http::request::Builder| {
        let builder = builder.header("connection", "upgrade").header("upgrade", "websocket");

        without_body(builder)
    };

    let none = daemon.send(upgrade(request("GET", "/runner"))).await;
    assert_eq!(none.status(), StatusCode::UNAUTHORIZED);

    let wrong = daemon
        .send(upgrade(
            request("GET", "/runner").header("authorization", "Bearer nope"),
        ))
        .await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    // A session cookie never counts here.
    let session = daemon.sign_in().await;
    let cookie = daemon
        .send(upgrade(
            request("GET", "/runner").header(COOKIE, format!("harness_kanban={session}")),
        ))
        .await;
    assert_eq!(cookie.status(), StatusCode::UNAUTHORIZED);

    // Any Origin is refused, the daemon's own included, and the token does not help.
    for origin in ["http://localhost:4327", "http://evil.example", "null"] {
        let response = daemon
            .send(upgrade(authed("GET", "/runner").header(ORIGIN, origin)))
            .await;

        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{origin}");
    }

    let mut foreign = upgrade(authed("GET", "/runner"));
    foreign.headers_mut().insert(HOST, "evil.example".parse().unwrap());
    assert_eq!(daemon.send(foreign).await.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_bearer_token_upgrades_the_connection_and_another_one_does_not() {
    let daemon = daemon();
    let addr = daemon.listen().await;

    let mut request = format!("ws://{addr}/runner").into_client_request().unwrap();
    request.headers_mut().insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
    );
    let (_, response) = connect_async(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);

    for token in [None, Some("wrong")] {
        match connect_with(addr, token).await {
            Err(Error::Http(response)) => assert_eq!(response.status(), StatusCode::UNAUTHORIZED),
            other => panic!("expected a 401, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn protocol_1_x_is_welcomed_with_the_version_both_sides_speak() {
    let daemon = daemon();
    let mut client = connect(daemon.listen().await).await;

    let mut offer = hello(1, &["claude"], &["process"]);
    offer["protocol"]["minor"] = json!(7);
    send(&mut client, &offer).await;

    let welcome = next(&mut client).await.unwrap();

    assert_eq!(welcome["type"], "welcome");
    assert_eq!(welcome["protocol"], json!({ "major": 1, "minor": 1 }));
    assert_eq!(welcome["daemon_version"], harness_useful_kanban::VERSION);
}

#[tokio::test]
async fn protocol_2_0_is_refused_naming_both_versions_and_the_socket_closes() {
    let daemon = daemon();
    let mut client = connect(daemon.listen().await).await;

    send(&mut client, &hello(2, &["claude"], &["process"])).await;

    let refusal = next(&mut client).await.unwrap();
    assert_eq!(refusal["type"], "refusal");
    assert_eq!(refusal["runner_protocol"], json!({ "major": 2, "minor": 0 }));
    assert_eq!(refusal["daemon_accepts"], json!({ "major": 1, "minor": 1 }));

    let message = refusal["message"].as_str().unwrap();
    assert!(message.contains("2.0") && message.contains("1.1"), "{message}");

    assert!(next(&mut client).await.is_none(), "the daemon closes after the refusal");
}

#[tokio::test]
async fn a_connection_that_does_not_say_hello_in_time_is_closed() {
    let daemon = Daemon::configured(Squad::default(), |mut state| {
        state.hello_timeout = Duration::from_millis(300);

        state
    });
    let mut client = connect(daemon.listen().await).await;

    assert!(next(&mut client).await.is_none());
}

#[tokio::test]
async fn the_default_hello_timeout_is_ten_seconds() {
    assert_eq!(harness_useful_kanban::runner::HELLO_TIMEOUT, Duration::from_secs(10));
    assert_eq!(daemon().state.hello_timeout, Duration::from_secs(10));
}

#[tokio::test]
async fn a_first_message_that_is_not_hello_closes_the_connection() {
    let daemon = daemon();

    for first in [
        json!({ "type": "done", "job_id": 1, "branch": "b", "head": "h", "summary": "s" }),
        json!({ "nonsense": true }),
    ] {
        let mut client = connect(daemon.listen().await).await;
        send(&mut client, &first).await;

        assert!(next(&mut client).await.is_none(), "{first}");
    }
}

#[tokio::test]
async fn a_runner_is_given_a_dispatched_job_with_everything_it_needs() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let mut live = daemon.state.store.subscribe();
    let ticket = ticket_at(&daemon, "dev").await;
    live.recv().await.unwrap(); // ticket.created
    live.recv().await.unwrap(); // ticket.moved

    dispatch(&daemon, ticket).await;
    let start = next(&mut client).await.unwrap();

    // The scoped MCP token is random, so it is checked on its own; everything else must match exactly.
    let token = start["mcp_token"]
        .as_str()
        .expect("a claimed job carries a token")
        .to_owned();
    assert_eq!(token.len(), 64, "32 random bytes as hex: {token}");
    let mut without_token = start.clone();
    without_token.as_object_mut().unwrap().remove("mcp_token");

    assert_eq!(
        without_token,
        json!({
            "type": "start",
            "job_id": 1,
            "key": "#1/dev/r1",
            "ticket": { "id": 1, "title": "A ticket", "description": "" },
            "role": "backend",
            "harness": "claude",
            "model": "opus",
            "effort": "high",
            "runtime": { "kind": "process" },
            "repo": "/work/app",
            "base_ref": "main",
            "branch": "kanban/1",
            "limits": { "timeout_secs": 1800 }  // the role's limits; the daemon no longer hardcodes them
        })
    );
    // What the runner is sent is what the protocol crate reads, token included.
    let parsed: DaemonMessage = serde_json::from_value(start).unwrap();
    assert!(matches!(
        parsed,
        DaemonMessage::Start(boxed) if matches!(&*boxed, JobStart {
            role: Role::Backend,
            runtime: Runtime::Process,
            mcp_token,
            ..
        } if *mcp_token == token)
    ));

    let kinds: Vec<String> = activity(&daemon, ticket)
        .await
        .iter()
        .map(|row| row["kind"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kinds, ["ticket.created", "ticket.moved", "job.queued", "job.started"]);

    let started = activity(&daemon, ticket).await.pop().unwrap();
    assert_eq!(started["actor"], "runner");
    assert_eq!(started["data"]["job"]["seat"], "backend-1");
    assert_eq!(started["data"]["job"]["branch"], "kanban/1");
    assert_eq!(started["data"]["job"]["effort"], "high");
    assert_eq!(started["data"]["job"]["runtime"], "process");
}

#[tokio::test]
async fn a_job_queued_before_the_runner_connects_is_given_to_it_on_welcome() {
    let daemon = daemon();
    let addr = daemon.listen().await;
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;

    let mut client = runner(addr).await;

    assert_eq!(next(&mut client).await.unwrap()["type"], "start");
}

#[tokio::test]
async fn the_roles_agent_config_travels_in_job_start_and_stays_with_the_queued_job() {
    let agent = AgentConfig {
        permission_mode: Some("dontAsk".to_owned()),
        allowed_tools: vec!["Bash(cargo test:*)".to_owned()],
        disallowed_tools: vec!["Bash(git push:*)".to_owned()],
        claude_md: true,
        prompt: Some("Run the tests.".to_owned()),
        mcp_servers: BTreeMap::from([(
            "memory".to_owned(),
            McpServer::Stdio {
                command: "harness-memory".to_owned(),
                args: vec!["mcp".to_owned()],
                env: BTreeMap::from([("DB".to_owned(), "team".to_owned())]),
            },
        )]),
    };
    let daemon = Daemon::configured(
        Squad {
            backend: RoleConfig {
                agent: agent.clone(),
                ..RoleConfig::default()
            },
            ..Squad::default()
        },
        |state| {
            state.with_project(Project {
                repo: Some("/work/app".into()),
                base_ref: "main".to_owned(),
                ..Project::default()
            })
        },
    );
    let addr = daemon.listen().await;
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;

    let mut client = runner(addr).await;
    let start = next(&mut client).await.unwrap();

    assert_eq!(
        start["agent"],
        json!({
            "permission_mode": "dontAsk",
            "allowed_tools": ["Bash(cargo test:*)"],
            "disallowed_tools": ["Bash(git push:*)"],
            "claude_md": true,
            "prompt": "Run the tests.",
            "mcp_servers": {
                "memory": {
                    "type": "stdio",
                    "command": "harness-memory",
                    "args": ["mcp"],
                    "env": { "DB": "team" }
                }
            }
        })
    );

    // What the runner is sent is what the protocol crate reads, and the job row keeps the snapshot.
    let parsed: DaemonMessage = serde_json::from_value(start.clone()).unwrap();
    let DaemonMessage::Start(parsed_start) = parsed else {
        panic!("not a start");
    };
    assert_eq!(parsed_start.agent, agent);

    let response = daemon
        .send(without_body(authed(
            "GET",
            &format!("/api/jobs/{}", parsed_start.job_id),
        )))
        .await;
    let job = json_body(response).await;
    assert_eq!(job["agent"], start["agent"]);
}

#[tokio::test]
async fn a_runner_is_not_given_a_job_whose_harness_or_runtime_it_does_not_offer() {
    let daemon = Daemon::configured(
        Squad {
            backend: RoleConfig {
                harness: Harness::Codex,
                ..RoleConfig::default()
            },
            tester: RoleConfig {
                runtime: Runtime::Docker {
                    image: "rust:1".to_owned(),
                },
                ..RoleConfig::default()
            },
            ..Squad::default()
        },
        |state| {
            state.with_project(Project {
                repo: Some("/work/app".into()),
                ..Project::default()
            })
        },
    );
    let mut client = runner(daemon.listen().await).await;

    let codex = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    let docker = dispatch(&daemon, ticket_at(&daemon, "test").await).await;
    assert!(is_quiet(&mut client).await);
    assert_eq!(job(&daemon, codex.id).await["state"], "queued");
    assert_eq!(job(&daemon, docker.id).await["state"], "queued");

    // A job it can run, queued behind them, is not held up.
    let designer = dispatch(&daemon, ticket_at(&daemon, "design").await).await;
    let start = next(&mut client).await.unwrap();

    assert_eq!(start["job_id"], designer.id);
    assert_eq!(job(&daemon, codex.id).await["state"], "queued");
}

#[tokio::test]
async fn a_runner_that_offers_docker_is_given_a_docker_job_with_its_image() {
    let daemon = Daemon::configured(
        Squad {
            backend: RoleConfig {
                runtime: Runtime::Docker {
                    image: "rust:1".to_owned(),
                },
                ..RoleConfig::default()
            },
            ..Squad::default()
        },
        |state| {
            state.with_project(Project {
                repo: Some("/work/app".into()),
                ..Project::default()
            })
        },
    );
    let mut client = connect(daemon.listen().await).await;
    send(&mut client, &hello(1, &["claude"], &["process", "docker"])).await;
    next(&mut client).await.unwrap();

    dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    let start = next(&mut client).await.unwrap();

    assert_eq!(start["runtime"], json!({ "kind": "docker", "image": "rust:1" }));
}

#[tokio::test]
async fn a_hello_without_runtimes_offers_process() {
    let daemon = daemon();
    let mut client = connect(daemon.listen().await).await;
    let mut offer = hello(1, &["claude"], &[]);
    offer["capabilities"].as_object_mut().unwrap().remove("runtimes");
    send(&mut client, &offer).await;
    next(&mut client).await.unwrap();

    dispatch(&daemon, ticket_at(&daemon, "dev").await).await;

    assert_eq!(next(&mut client).await.unwrap()["type"], "start");
}

#[tokio::test]
async fn without_a_project_repo_the_job_fails_when_a_runner_takes_it() {
    let daemon = Daemon::new();
    let mut client = runner(daemon.listen().await).await;
    let ticket = ticket_at(&daemon, "dev").await;

    let queued = dispatch(&daemon, ticket).await;
    let failed = until_state(&daemon, queued.id, "failed").await;

    assert_eq!(failed["result"], "set [project] repo in the config");
    assert!(is_quiet(&mut client).await, "no start is sent");

    let last = activity(&daemon, ticket).await.pop().unwrap();
    assert_eq!(last["kind"], "job.failed");
    assert_eq!(last["actor"], "daemon");
}

/// Adds a project through the API and returns its id.
async fn add_project(daemon: &Daemon, body: Value) -> i64 {
    let response = daemon.send(with_json(authed("POST", "/api/projects"), &body)).await;
    assert_eq!(response.status(), StatusCode::CREATED);

    json_body(response).await["id"].as_i64().unwrap()
}

/// A ticket in `project`, moved to dev.
async fn ticket_in(daemon: &Daemon, project: i64) -> i64 {
    let response = daemon
        .send(with_json(
            authed("POST", "/api/tickets"),
            &json!({ "title": "A ticket", "project": project }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let id = json_body(response).await["id"].as_i64().unwrap();

    let response = daemon
        .send(with_json(
            authed("POST", &format!("/api/tickets/{id}/move")),
            &json!({ "station": "dev" }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    id
}

#[tokio::test]
async fn a_job_of_a_clone_project_starts_with_the_clone_and_no_local_repo() {
    let daemon = Daemon::new();
    let project = add_project(
        &daemon,
        json!({
            "name": "Cloned", "forge": "github", "slug": "Me/App", "token": "env://GH_TOKEN",
            "base_branch": "trunk", "base_ref": "ignored-for-clones"
        }),
    )
    .await;
    let mut client = runner(daemon.listen().await).await;
    let ticket = ticket_in(&daemon, project).await;
    dispatch(&daemon, ticket).await;

    let start = next(&mut client).await.unwrap();

    assert_eq!(start["type"], "start");
    assert_eq!(start["repo"], "");
    assert_eq!(start["base_ref"], "trunk", "the job starts from the base branch");
    assert_eq!(
        start["clone"],
        json!({
            "url": "https://github.com/Me/App.git",
            "key": "github.com/me/app",
            "base_branch": "trunk",
            "token": "env://GH_TOKEN",
            "token_user": "x-access-token",
            "push": true
        })
    );
    assert_eq!(start["branch"], format!("kanban/{ticket}"));

    // What the runner is sent is what the protocol crate reads.
    let parsed: DaemonMessage = serde_json::from_value(start).unwrap();
    assert!(matches!(
        parsed,
        DaemonMessage::Start(boxed) if boxed.clone.as_ref().is_some_and(|clone| clone.push && clone.key == "github.com/me/app")
    ));
}

#[tokio::test]
async fn jobs_work_in_their_tickets_own_project() {
    let daemon = Daemon::new();
    let local = add_project(
        &daemon,
        json!({ "name": "Local", "repo": std::env::temp_dir().display().to_string(), "base_ref": "dev-base" }),
    )
    .await;
    let cloned = add_project(
        &daemon,
        json!({ "name": "Cloned", "forge": "gitea", "slug": "o/r", "token": "env://T", "api": "https://codeberg.org/api/v1" }),
    )
    .await;
    let mut client = runner(daemon.listen().await).await;

    let first = ticket_in(&daemon, local).await;
    dispatch(&daemon, first).await;
    let start = next(&mut client).await.unwrap();
    assert_eq!(start["repo"], std::env::temp_dir().display().to_string());
    assert_eq!(start["base_ref"], "dev-base");
    assert!(start.get("clone").is_none(), "a local project sends no clone: {start}");

    // The one runner slot frees when the job ends, and the next ticket's project is the clone one.
    send(
        &mut client,
        &json!({ "type": "done", "job_id": start["job_id"], "branch": "kanban/1", "head": "abc", "summary": "ok" }),
    )
    .await;
    until_state(&daemon, start["job_id"].as_i64().unwrap(), "done").await;

    let second = ticket_in(&daemon, cloned).await;
    dispatch(&daemon, second).await;
    let start = next(&mut client).await.unwrap();
    assert_eq!(start["repo"], "");
    assert_eq!(start["clone"]["url"], "https://codeberg.org/o/r.git");
    assert_eq!(start["clone"]["token_user"], "kanban");
}

#[tokio::test]
async fn an_api_project_with_no_repo_and_no_clone_url_fails_the_job_with_a_message_that_says_why() {
    let daemon = Daemon::new();
    let project = add_project(
        &daemon,
        json!({ "name": "Odd", "forge": "gitea", "slug": "o/r", "token": "env://T", "api": "http://gitea.local/api/v1" }),
    )
    .await;
    let mut client = runner(daemon.listen().await).await;
    let ticket = ticket_in(&daemon, project).await;

    let queued = dispatch(&daemon, ticket).await;
    let failed = until_state(&daemon, queued.id, "failed").await;

    assert_eq!(failed["result"], harness_useful_kanban::runner::NO_CLONE_URL);
    assert!(is_quiet(&mut client).await, "no start is sent");
}

#[tokio::test]
async fn events_of_a_job_the_runner_owns_are_stored_and_others_are_dropped() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let first = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    next(&mut client).await.unwrap();
    // Queued behind the first: the runner has no free slot for it.
    let waiting = dispatch(&daemon, ticket_at(&daemon, "design").await).await;

    let mut notices = daemon.state.store.subscribe_job_events();
    send(
        &mut client,
        &json!({ "type": "event", "job_id": first.id, "event": { "type": "tool", "name": "Bash", "detail": "git status" } }),
    )
    .await;
    send(
        &mut client,
        &json!({ "type": "event", "job_id": waiting.id, "event": { "type": "message", "text": "not yours" } }),
    )
    .await;
    send(
        &mut client,
        &json!({ "type": "event", "job_id": 99, "event": { "type": "message", "text": "nobody's" } }),
    )
    .await;
    send(
        &mut client,
        &json!({ "type": "event", "job_id": first.id, "event": { "type": "message", "text": "hello" } }),
    )
    .await;

    // The two events of the owned job arrive in order; nothing of the others came between.
    let one = timeout(WAIT, notices.recv()).await.unwrap().unwrap();
    let two = timeout(WAIT, notices.recv()).await.unwrap().unwrap();
    assert_eq!((one.row.kind.as_str(), two.row.kind.as_str()), ("tool", "message"));
    assert_eq!(one.ticket_id, 1);

    let response = daemon
        .send(without_body(authed("GET", &format!("/api/jobs/{}/events", first.id))))
        .await;
    let page = json_body(response).await;

    assert_eq!(page["next_after"], Value::Null);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        page["items"][0]["data"],
        json!({ "type": "tool", "name": "Bash", "detail": "git status" })
    );
    assert_eq!(page["items"][0]["job_id"], first.id);

    let other = daemon
        .send(without_body(authed("GET", &format!("/api/jobs/{}/events", waiting.id))))
        .await;
    assert_eq!(json_body(other).await["items"], json!([]));
}

#[tokio::test]
async fn done_finishes_the_job_with_its_summary_and_head_and_frees_the_slot() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let first = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    next(&mut client).await.unwrap();
    let second = dispatch(&daemon, ticket_at(&daemon, "design").await).await;
    assert!(is_quiet(&mut client).await, "one slot: the second job waits");

    send(
        &mut client,
        &json!({ "type": "done", "job_id": first.id, "branch": "kanban/1", "head": "abc123", "summary": "Added the form" }),
    )
    .await;

    let done = until_state(&daemon, first.id, "done").await;
    assert_eq!(done["result"], "Added the form");
    assert_eq!(done["head"], "abc123");
    assert_eq!(done["branch"], "kanban/1");

    let start = next(&mut client).await.unwrap();
    assert_eq!(start["job_id"], second.id, "the freed slot takes the next job");
}

#[tokio::test]
async fn error_fails_the_job_with_the_runners_message() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let queued = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    next(&mut client).await.unwrap();

    send(
        &mut client,
        &json!({ "type": "error", "job_id": queued.id, "message": "this runner does not offer docker" }),
    )
    .await;

    let failed = until_state(&daemon, queued.id, "failed").await;
    assert_eq!(failed["result"], "this runner does not offer docker");
    assert_eq!(failed["head"], Value::Null);
}

#[tokio::test]
async fn cancelling_a_running_job_tells_its_runner_and_its_late_reports_are_dropped() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let ticket = ticket_at(&daemon, "dev").await;
    let queued = dispatch(&daemon, ticket).await;
    next(&mut client).await.unwrap();

    let response = daemon
        .send(with_json(
            authed("POST", &format!("/api/jobs/{}/cancel", queued.id)),
            &json!({}),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    assert_eq!(
        next(&mut client).await.unwrap(),
        json!({ "type": "cancel", "job_id": queued.id })
    );

    // What the runner sent before it saw the cancel changes nothing.
    send(
        &mut client,
        &json!({ "type": "event", "job_id": queued.id, "event": { "type": "message", "text": "late" } }),
    )
    .await;
    send(
        &mut client,
        &json!({ "type": "done", "job_id": queued.id, "branch": "kanban/1", "head": "abc", "summary": "late" }),
    )
    .await;
    sleep(QUIET).await;

    assert_eq!(job(&daemon, queued.id).await["state"], "cancelled");
    let events = daemon.state.store.job_events(queued.id, None, 10).await.unwrap();
    assert!(events.items.is_empty());
}

#[tokio::test]
async fn moving_the_ticket_away_cancels_the_job_and_tells_the_runner() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let ticket = ticket_at(&daemon, "dev").await;
    let queued = dispatch(&daemon, ticket).await;
    next(&mut client).await.unwrap();

    let response = daemon
        .send(with_json(
            authed("POST", &format!("/api/tickets/{ticket}/move")),
            &json!({ "station": "backlog" }),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    assert_eq!(next(&mut client).await.unwrap()["type"], "cancel");
    assert_eq!(job(&daemon, queued.id).await["state"], "cancelled");
}

#[tokio::test]
async fn closing_the_socket_fails_the_running_job_as_the_daemons_doing() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let ticket = ticket_at(&daemon, "dev").await;
    let running = dispatch(&daemon, ticket).await;
    next(&mut client).await.unwrap();

    drop(client);

    let failed = until_state(&daemon, running.id, "failed").await;
    assert_eq!(failed["result"], "runner disconnected");

    let last = activity(&daemon, ticket).await.pop().unwrap();
    assert_eq!(last["kind"], "job.failed");
    assert_eq!(last["actor"], "daemon");
}

#[tokio::test]
async fn the_done_frames_usage_lands_on_the_job_and_in_the_activity_log() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let ticket = ticket_at(&daemon, "dev").await;
    let running = dispatch(&daemon, ticket).await;
    next(&mut client).await.unwrap();

    send(
        &mut client,
        &json!({
            "type": "done", "job_id": running.id, "branch": "kanban/1", "head": "abc", "summary": "ok",
            "usage": { "input_tokens": 10, "output_tokens": 2, "cost_usd": 0.25, "turns": 3, "duration_ms": 1200 }
        }),
    )
    .await;
    until_state(&daemon, running.id, "done").await;

    // The job row carries it (design 12: cost is tracked).
    let done_job = job(&daemon, running.id).await;
    assert_eq!(
        done_job["usage"],
        json!({ "input_tokens": 10, "output_tokens": 2, "cost_usd": 0.25, "turns": 3, "duration_ms": 1200 })
    );

    // And the activity row's embedded job, so the ticket timeline shows it.
    let rows = activity(&daemon, ticket).await;
    let done = rows
        .iter()
        .find(|row| row["kind"] == "job.done")
        .expect("a job.done row");
    assert_eq!(done["data"]["job"]["usage"]["cost_usd"], 0.25);
    assert_eq!(done["data"]["job"]["usage"]["duration_ms"], 1200);

    // A done frame without usage (an older runner) leaves it out.
    let second_ticket = ticket_at(&daemon, "dev").await;
    let second = dispatch(&daemon, second_ticket).await;
    next(&mut client).await.unwrap();
    send(
        &mut client,
        &json!({ "type": "done", "job_id": second.id, "branch": "kanban/2", "head": "def", "summary": "ok" }),
    )
    .await;
    until_state(&daemon, second.id, "done").await;
    assert!(job(&daemon, second.id).await.get("usage").is_none());
}

#[tokio::test]
async fn the_runners_id_is_recorded_on_the_jobs_it_takes() {
    let daemon = daemon();
    let mut client = connect(daemon.listen().await).await;
    let mut with_id = hello(1, &["claude"], &["process"]);
    with_id["id"] = json!("gpu-box");
    send(&mut client, &with_id).await;
    assert_eq!(next(&mut client).await.unwrap()["type"], "welcome");

    let ticket = ticket_at(&daemon, "dev").await;
    let claimed = dispatch(&daemon, ticket).await;
    let start = next(&mut client).await.unwrap();
    assert_eq!(start["type"], "start");

    // The job row names the runner, and so does the job.started activity row's embedded job (design 12, "where").
    let claimed_job = job(&daemon, claimed.id).await;
    assert_eq!(claimed_job["runner"], "gpu-box");
    let rows = activity(&daemon, ticket).await;
    let started = rows
        .iter()
        .find(|row| row["kind"] == "job.started")
        .expect("a job.started row");
    assert_eq!(started["data"]["job"]["runner"], "gpu-box");

    // A hello without an id (an older runner) records none. The first job ends first, freeing the only seat.
    send(
        &mut client,
        &json!({ "type": "done", "job_id": claimed.id, "branch": "kanban/1", "head": "abc", "summary": "ok" }),
    )
    .await;
    until_state(&daemon, claimed.id, "done").await;
    drop(client);

    let mut plain = connect(daemon.listen().await).await;
    send(&mut plain, &hello(1, &["claude"], &["process"])).await;
    assert_eq!(next(&mut plain).await.unwrap()["type"], "welcome");
    let second = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    next(&mut plain).await.unwrap();
    assert!(job(&daemon, second.id).await.get("runner").is_none());
}

#[tokio::test]
async fn a_hello_with_an_invalid_id_is_refused() {
    let daemon = daemon();
    let mut client = connect(daemon.listen().await).await;
    let mut bad = hello(1, &["claude"], &["process"]);
    bad["id"] = json!("-nope");
    send(&mut client, &bad).await;

    assert!(next(&mut client).await.is_none(), "the connection ends");
}

#[tokio::test]
async fn a_job_that_already_ended_is_not_failed_by_the_disconnect() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let running = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    next(&mut client).await.unwrap();
    send(
        &mut client,
        &json!({ "type": "done", "job_id": running.id, "branch": "kanban/1", "head": "abc", "summary": "ok" }),
    )
    .await;
    until_state(&daemon, running.id, "done").await;

    drop(client);
    sleep(QUIET).await;

    assert_eq!(job(&daemon, running.id).await["state"], "done");
}

#[tokio::test]
async fn a_message_over_256_kib_ends_the_connection() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let running = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    next(&mut client).await.unwrap();

    let text = "x".repeat(300 * 1024);
    let _ = client
        .send(Message::text(
            json!({ "type": "event", "job_id": running.id, "event": { "type": "message", "text": text } }).to_string(),
        ))
        .await;

    until_state(&daemon, running.id, "failed").await;
}

#[tokio::test]
async fn a_message_of_a_type_the_daemon_does_not_know_is_ignored() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let running = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    next(&mut client).await.unwrap();

    send(&mut client, &json!({ "type": "from_the_future", "x": 1 })).await;
    send(
        &mut client,
        &json!({ "type": "done", "job_id": running.id, "branch": "kanban/1", "head": "abc", "summary": "ok" }),
    )
    .await;

    until_state(&daemon, running.id, "done").await;
}

#[tokio::test]
async fn an_event_of_a_kind_the_daemon_does_not_know_is_dropped_and_the_connection_stays() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let running = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    next(&mut client).await.unwrap();

    send(
        &mut client,
        &json!({ "type": "event", "job_id": running.id, "event": { "type": "from_the_future", "x": 1 } }),
    )
    .await;
    send(
        &mut client,
        &json!({ "type": "event", "job_id": running.id, "event": { "type": "message", "text": "still here" } }),
    )
    .await;
    send(
        &mut client,
        &json!({ "type": "done", "job_id": running.id, "branch": "kanban/1", "head": "abc", "summary": "ok" }),
    )
    .await;

    until_state(&daemon, running.id, "done").await;

    let response = daemon
        .send(without_body(authed("GET", &format!("/api/jobs/{}/events", running.id))))
        .await;
    let page = json_body(response).await;

    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["kind"], "message");
}

#[tokio::test]
async fn a_runtime_the_daemon_does_not_know_is_ignored_and_the_known_ones_stay() {
    let daemon = daemon();
    let mut client = connect(daemon.listen().await).await;

    send(&mut client, &hello(1, &["claude"], &["wasm", "process"])).await;

    assert_eq!(next(&mut client).await.unwrap()["type"], "welcome");

    dispatch(&daemon, ticket_at(&daemon, "dev").await).await;

    assert_eq!(next(&mut client).await.unwrap()["type"], "start");
}

#[tokio::test]
async fn a_known_message_with_a_broken_shape_ends_the_connection() {
    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    let running = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    next(&mut client).await.unwrap();

    send(&mut client, &json!({ "type": "done", "job_id": "one" })).await;

    until_state(&daemon, running.id, "failed").await;
}

#[tokio::test]
async fn a_start_frame_carries_the_roles_secret_references_for_the_runner_to_resolve() {
    let mut squad = Squad {
        backend: RoleConfig {
            model: Some("opus".to_owned()),
            effort: Some(Effort::High),
            ..RoleConfig::default()
        },
        ..Squad::default()
    };
    squad.backend.env = BTreeMap::from([("DATABASE_URL".to_owned(), "op://Dev/app-db/url".to_owned())]);
    let daemon = Daemon::configured(squad, |state| {
        state.with_project(Project {
            repo: Some("/work/app".into()),
            base_ref: "main".to_owned(),
            ..Project::default()
        })
    });
    let mut client = runner(daemon.listen().await).await;
    let ticket = ticket_at(&daemon, "dev").await;

    dispatch(&daemon, ticket).await;
    let start = next(&mut client).await.unwrap();

    // References only, never values, travel in the frame (design 9).
    assert_eq!(start["env"], json!({ "DATABASE_URL": "op://Dev/app-db/url" }));

    let parsed: DaemonMessage = serde_json::from_value(start).unwrap();
    let DaemonMessage::Start(boxed) = parsed else {
        panic!("expected a start frame");
    };
    assert_eq!(
        boxed.env.get("DATABASE_URL").map(String::as_str),
        Some("op://Dev/app-db/url")
    );
}

#[tokio::test]
async fn an_answer_restarts_a_parked_pm_with_the_same_job_and_a_fresh_briefing() {
    use harness_useful_kanban::store::Actor;

    let daemon = daemon();
    let mut client = runner(daemon.listen().await).await;
    daemon.create("Plan the database").await;
    let store = &daemon.state.store;
    let job = store.dispatch_job(Actor::User, 1, Some(Role::Pm)).await.unwrap();
    let start = next(&mut client).await.unwrap();
    assert!(
        start["ticket"]["description"]
            .as_str()
            .unwrap()
            .contains("Trigger: intake")
    );

    store
        .ask_job(Actor::Job(job.id), job.id, "Which database?".into())
        .await
        .unwrap();
    send(
        &mut client,
        &json!({"type":"done","job_id":job.id,"branch":start["branch"],"head":"abc","summary":"Asked"}),
    )
    .await;
    assert!(is_quiet(&mut client).await);
    store
        .answer_question(Actor::User, 1, "SQLite".into(), None)
        .await
        .unwrap();

    let resumed = next(&mut client).await.unwrap();
    assert_eq!(resumed["job_id"], job.id);
    assert_ne!(resumed["mcp_token"], start["mcp_token"]);
    let prompt = resumed["ticket"]["description"].as_str().unwrap();
    assert!(prompt.contains("Which database?") && prompt.contains("SQLite"));
    assert!(store.comments(1, None, 10).await.unwrap().items.is_empty());
}

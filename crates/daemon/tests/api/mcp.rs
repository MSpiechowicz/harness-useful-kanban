//! The MCP server at `/mcp`: who may call it, the handshake, the tools, and what a call leaves on the live board.

use std::time::Duration;

use axum::http::header::{ACCEPT, ALLOW, AUTHORIZATION, COOKIE, HOST, WWW_AUTHENTICATE};
use axum::http::request::Builder;
use axum::http::{Request, StatusCode};
use harness_useful_kanban::store::{Actor, MAX_COMMENTS_PER_JOB, StoreError};
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::support::{Daemon, authed, json_body, request, with_json, without_body};

const ACCEPT_BOTH: &str = "application/json, text/event-stream";

/// A JSON-RPC request.
fn rpc(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
}

/// A request to `/mcp` with the bearer token and the `Accept` header MCP requires.
fn mcp(body: &Value) -> Request<axum::body::Body> {
    with_json(authed("POST", "/mcp").header(ACCEPT, ACCEPT_BOTH), body)
}

/// Sends a JSON-RPC request and returns the whole reply (`result` or `error`).
async fn send(daemon: &Daemon, method: &str, params: Value) -> Value {
    let response = daemon.send(mcp(&rpc(method, params))).await;
    assert_eq!(response.status(), StatusCode::OK);

    json_body(response).await
}

/// Calls a tool and returns its `result`, which holds `content` and `isError`.
async fn call(daemon: &Daemon, tool: &str, arguments: Value) -> Value {
    let reply = send(daemon, "tools/call", json!({ "name": tool, "arguments": arguments })).await;

    reply["result"].clone()
}

/// The text of a tool result's one content block.
fn text(result: &Value) -> &str {
    assert_eq!(result["content"].as_array().unwrap().len(), 1);

    result["content"][0]["text"].as_str().unwrap()
}

/// A successful tool result's text, parsed as JSON.
pub(crate) fn parsed(result: &Value) -> Value {
    assert_eq!(result["isError"], false, "{result}");

    serde_json::from_str(text(result)).unwrap()
}

fn assert_refused(result: &Value, message: &str) {
    assert_eq!(result["isError"], true, "{result}");
    assert_eq!(text(result), message);
}

async fn activity_rows(daemon: &Daemon) -> Vec<Value> {
    let response = daemon.send(without_body(authed("GET", "/api/activity"))).await;

    json_body(response).await["items"].as_array().unwrap().clone()
}

/// Moves a ticket through the train one step at a time until it is in `station` — the PM's MCP moves are checked
/// against the flow, so tests walk forward instead of jumping.
async fn walk_to(daemon: &Daemon, id: i64, station: &str) {
    let train = [
        "spec",
        "design",
        "dev",
        "test",
        "review",
        "security_review",
        "awaiting_approval",
        "merge",
        "done",
    ];
    let mut at = parsed(&call(daemon, "ticket_get", json!({ "id": id })).await)["station"]
        .as_str()
        .unwrap()
        .to_owned();

    for step in train {
        if at == station {
            return;
        }

        call(daemon, "ticket_move", json!({ "id": id, "station": step })).await;
        at = step.to_owned();
    }

    assert_eq!(at, station);
}

fn mcp_with(builder: Builder) -> Request<axum::body::Body> {
    with_json(builder.header(ACCEPT, ACCEPT_BOTH), &rpc("ping", json!({})))
}

#[tokio::test]
async fn a_store_failure_is_a_json_rpc_internal_error() {
    let daemon = Daemon::new();

    // Break the database behind the daemon's back: the store's next call fails with a SQL error, which is not
    // the caller's to fix, so the tool answers with a JSON-RPC internal error and logs the cause.
    let raw = rusqlite::Connection::open(daemon.dir.path().join("kanban.sqlite3")).unwrap();
    raw.execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE tickets;")
        .unwrap();
    drop(raw);

    let response = daemon
        .send(mcp(&rpc(
            "tools/call",
            json!({ "name": "ticket_list", "arguments": {} }),
        )))
        .await;
    let body = json_body(response).await;

    assert_eq!(body["error"]["code"], -32603, "{body}");
    assert_eq!(body["error"]["message"], "something went wrong in the daemon", "{body}");
}

#[tokio::test]
async fn a_call_without_the_token_is_refused() {
    let daemon = Daemon::new();

    let none = daemon.send(mcp_with(request("POST", "/mcp"))).await;
    assert_eq!(none.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(none.headers().get(WWW_AUTHENTICATE).unwrap(), "Bearer");

    let wrong = daemon
        .send(mcp_with(request("POST", "/mcp").header("authorization", "Bearer nope")))
        .await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.headers().get(WWW_AUTHENTICATE).unwrap(), "Bearer");

    let basic = daemon
        .send(mcp_with(
            request("POST", "/mcp").header("authorization", "Basic Zm9vOmJhcg=="),
        ))
        .await;
    assert_eq!(basic.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_session_cookie_is_not_enough() {
    let daemon = Daemon::new();
    let session = daemon.sign_in().await;
    let cookie = format!("harness_kanban={session}");

    let plain = daemon
        .send(mcp_with(request("POST", "/mcp").header(COOKIE, &cookie)))
        .await;
    assert_eq!(plain.status(), StatusCode::UNAUTHORIZED);

    let with_csrf = daemon
        .send(mcp_with(
            request("POST", "/mcp")
                .header(COOKIE, &cookie)
                .header("x-harness-kanban", "1"),
        ))
        .await;
    assert_eq!(with_csrf.status(), StatusCode::UNAUTHORIZED);

    // The same cookie still works on the API.
    let api = daemon
        .send(without_body(request("GET", "/api/board").header(COOKIE, &cookie)))
        .await;
    assert_eq!(api.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_session_cookie_is_refused_on_mcp_sub_paths_too() {
    let daemon = Daemon::new();
    let session = daemon.sign_in().await;
    let cookie = format!("harness_kanban={session}");

    // A cookie never authenticates anything under /mcp/, with or without the CSRF header — only the bearer does.
    for (method, uri) in [("POST", "/mcp/deeper"), ("GET", "/mcp/deeper")] {
        let with_csrf = daemon
            .send(mcp_with(
                request(method, uri)
                    .header(COOKIE, &cookie)
                    .header("x-harness-kanban", "1"),
            ))
            .await;

        assert_eq!(with_csrf.status(), StatusCode::UNAUTHORIZED, "{method} {uri}");
        assert_eq!(json_body(with_csrf).await["error"], "unauthorized", "{method} {uri}");
    }

    // The bearer on a sub-path is judged by it alone (and the path itself is no route: 404, not the board).
    let bearer = daemon
        .send(mcp_with(authed("POST", "/mcp/deeper").header(COOKIE, &cookie)))
        .await;
    assert_eq!(bearer.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_body(bearer).await["error"], "not_found");
}

#[tokio::test]
async fn a_foreign_host_or_origin_is_refused() {
    let daemon = Daemon::new();

    // `authed` already sets a `Host`, so build this request from scratch.
    let rebinding = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header(HOST, "evil.example:4327")
        .header("authorization", format!("Bearer {}", crate::support::TOKEN))
        .header(ACCEPT, ACCEPT_BOTH)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(rpc("ping", json!({})).to_string()))
        .unwrap();
    assert_eq!(daemon.send(rebinding).await.status(), StatusCode::FORBIDDEN);

    for origin in [
        "http://evil.example",
        "https://localhost.evil.example",
        "http://localhost@evil.example",
        "null",
        "localhost",
        "chrome-extension://localhost",
        "evil://localhost",
        "://localhost",
        // This machine, but not the port the daemon listens on: another local app is not an MCP client of this daemon.
        "http://localhost:5173",
        "http://[::1]:1",
        "http://localhost:4328",
        "http://localhost",  // the default port 80, not 4327
        "https://localhost", // 443, not 4327
    ] {
        let response = daemon
            .send(mcp_with(authed("POST", "/mcp").header("origin", origin)))
            .await;

        assert_eq!(response.status(), StatusCode::FORBIDDEN, "Origin: {origin}");
        assert_eq!(json_body(response).await["error"], "forbidden");
    }
}

#[tokio::test]
async fn an_origin_on_this_machine_on_the_listen_port_and_no_origin_at_all_are_fine() {
    let daemon = Daemon::new();

    for origin in [
        None,
        Some("http://127.0.0.1:4327"),
        Some("http://localhost:4327"),
        Some("http://[::1]:4327"),
        Some("HTTPS://LOCALHOST:4327"),
    ] {
        let mut builder = authed("POST", "/mcp");

        if let Some(origin) = origin {
            builder = builder.header("origin", origin);
        }

        let response = daemon.send(mcp_with(builder)).await;

        assert_eq!(response.status(), StatusCode::OK, "Origin: {origin:?}");
    }
}

#[tokio::test]
async fn get_and_delete_are_not_allowed_and_never_serve_the_board() {
    let daemon = Daemon::new();

    for method in ["GET", "DELETE"] {
        let response = daemon
            .send(without_body(authed(method, "/mcp").header(ACCEPT, "text/event-stream")))
            .await;

        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED, "{method}");
        assert_eq!(response.headers().get(ALLOW).unwrap(), "POST");
        // rmcp's plain-text refusal is answered in the daemon's JSON error shape.
        assert_eq!(json_body(response).await["error"], "method_not_allowed");
    }

    // Without the token they are refused like any other call, not answered with the board's page.
    let anonymous = daemon.send(without_body(request("GET", "/mcp"))).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

    // Nothing else lives under /mcp.
    let below = daemon.send(without_body(authed("GET", "/mcp/more"))).await;
    assert_eq!(below.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_body(below).await["error"], "not_found");
}

#[tokio::test]
async fn a_call_must_accept_json_and_event_streams() {
    let daemon = Daemon::new();

    let response = daemon
        .send(with_json(
            authed("POST", "/mcp").header(ACCEPT, "application/json"),
            &rpc("ping", json!({})),
        ))
        .await;

    assert_eq!(response.status(), StatusCode::NOT_ACCEPTABLE);
    assert_eq!(json_body(response).await["error"], "not_acceptable");
}

#[tokio::test]
async fn a_body_not_declared_as_json_is_refused_in_the_api_shape() {
    let daemon = Daemon::new();

    let response = daemon
        .send(
            authed("POST", "/mcp")
                .header(ACCEPT, ACCEPT_BOTH)
                .header("content-type", "text/plain")
                .body(axum::body::Body::from(rpc("ping", json!({})).to_string()))
                .unwrap(),
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(json_body(response).await["error"], "unsupported_media_type");
}

#[tokio::test]
async fn a_body_over_the_limit_is_refused() {
    let daemon = Daemon::new();
    let big = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": { "pad": "x".repeat(65 * 1024) } });

    let response = daemon.send(mcp(&big)).await;

    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json_body(response).await["error"], "payload_too_large");
}

#[tokio::test]
async fn a_chunked_body_over_the_limit_is_refused_and_a_small_chunked_one_is_answered() {
    use futures_util::stream;

    let daemon = Daemon::new();
    let chunked = |chunks: usize| {
        let chunk = vec![b'x'; 1024];
        authed("POST", "/mcp")
            .header(ACCEPT, ACCEPT_BOTH)
            .header("content-type", "application/json")
            .header("transfer-encoding", "chunked")
            .body(axum::body::Body::from_stream(stream::iter(
                (0..chunks).map(move |_| Ok::<_, std::io::Error>(chunk.clone())),
            )))
            .unwrap()
    };

    // 100 KiB in 1 KiB chunks, no content-length: over the 64 KiB limit, refused in the API's error shape.
    let response = daemon.send(chunked(100)).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json_body(response).await["error"], "payload_too_large");

    // A chunked body under the limit is answered like any other.
    let ping = rpc("ping", json!({})).to_string();
    let small = authed("POST", "/mcp")
        .header(ACCEPT, ACCEPT_BOTH)
        .header("content-type", "application/json")
        .header("transfer-encoding", "chunked")
        .body(axum::body::Body::from_stream(stream::iter(vec![
            Ok::<_, std::io::Error>(ping.into_bytes()),
        ])))
        .unwrap();
    let response = daemon.send(small).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(json_body(response).await["result"].is_object());
}

#[tokio::test]
async fn malformed_json_is_a_parse_error() {
    let daemon = Daemon::new();
    let request = authed("POST", "/mcp")
        .header(ACCEPT, ACCEPT_BOTH)
        .header("content-type", "application/json")
        .body(axum::body::Body::from("{nope"))
        .unwrap();

    let response = daemon.send(request).await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(json_body(response).await["error"]["code"], -32700);
}

#[tokio::test]
async fn the_handshake_names_the_server_and_needs_no_session() {
    let daemon = Daemon::new();

    let response = daemon
        .send(mcp(&rpc(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" },
            }),
        )))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get("mcp-session-id").is_none());
    assert_eq!(response.headers().get("content-type").unwrap(), "application/json");

    let result = json_body(response).await["result"].clone();
    assert_eq!(result["protocolVersion"], "2025-06-18");
    assert!(result["capabilities"]["tools"].is_object());
    assert_eq!(result["serverInfo"]["name"], "harness-useful-kanban");
    assert_eq!(result["serverInfo"]["version"], harness_useful_kanban::VERSION);

    let initialized = daemon
        .send(mcp(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })))
        .await;
    assert_eq!(initialized.status(), StatusCode::ACCEPTED);

    assert_eq!(send(&daemon, "ping", json!({})).await["result"], json!({}));
}

#[tokio::test]
async fn an_unknown_future_protocol_version_is_answered_with_one_the_server_has() {
    let daemon = Daemon::new();

    let reply = send(
        &daemon,
        "initialize",
        json!({
            "protocolVersion": "2099-01-01",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" },
        }),
    )
    .await;

    let version = reply["result"]["protocolVersion"].as_str().unwrap();
    assert_ne!(version, "2099-01-01");
    assert!(version.starts_with("20"));
}

#[tokio::test]
async fn the_server_offers_the_board_and_pm_tools() {
    let daemon = Daemon::new();

    let reply = send(&daemon, "tools/list", json!({})).await;
    let tools = reply["result"]["tools"].as_array().unwrap();

    let mut names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "activity_list",
            "board_list",
            "job_cancel",
            "job_dispatch",
            "job_list",
            "pm_answer",
            "pm_dispatch",
            "pm_move",
            "pm_note",
            "pm_route",
            "pm_spec",
            "project_list",
            "secret_list",
            "secret_request",
            "task_answer",
            "task_ask",
            "task_comment",
            "task_done",
            "task_get",
            "task_update",
            "ticket_attachment",
            "ticket_comment",
            "ticket_create",
            "ticket_get",
            "ticket_list",
            "ticket_move",
            "ticket_route",
            "ticket_spec"
        ]
    );

    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object", "{}", tool["name"]);
    }

    let by_name = |name: &str| tools.iter().find(|tool| tool["name"] == name).unwrap();
    assert_eq!(by_name("board_list")["annotations"]["readOnlyHint"], true);
    assert_eq!(by_name("ticket_get")["annotations"]["readOnlyHint"], true);
    assert_eq!(by_name("activity_list")["annotations"]["readOnlyHint"], true);
    assert_eq!(by_name("task_get")["annotations"]["readOnlyHint"], true);
    assert_eq!(by_name("secret_list")["annotations"]["readOnlyHint"], true);
    assert_eq!(by_name("ticket_list")["annotations"]["readOnlyHint"], true);
    assert_eq!(by_name("job_list")["annotations"]["readOnlyHint"], true);
    assert_eq!(by_name("project_list")["annotations"]["readOnlyHint"], true);
    assert_eq!(by_name("ticket_attachment")["annotations"]["readOnlyHint"], true);
    assert_eq!(by_name("ticket_move")["annotations"]["idempotentHint"], true);
    assert_eq!(by_name("ticket_route")["annotations"]["idempotentHint"], true);
    assert_eq!(by_name("ticket_spec")["annotations"]["idempotentHint"], true);
    // Creating a ticket and moving one are not destructive, so they say so and clients need not confirm them.
    assert_eq!(by_name("ticket_create")["annotations"]["destructiveHint"], false);
    assert_eq!(by_name("ticket_move")["annotations"]["destructiveHint"], false);
    // The other changing tools keep the MCP default (destructive unless told otherwise).
    assert_ne!(by_name("job_dispatch")["annotations"]["destructiveHint"], false);
    assert_ne!(by_name("ticket_spec")["annotations"]["destructiveHint"], false);

    let stations = by_name("ticket_move")["inputSchema"]["properties"]["station"]["enum"]
        .as_array()
        .unwrap();
    assert_eq!(stations.len(), 11);
    assert_eq!(stations[0], "backlog");
    assert_eq!(stations[9], "done");
    assert_eq!(stations[10], "cancelled");

    let route_items = by_name("ticket_route")["inputSchema"]["properties"]["stations"]["items"]["enum"]
        .as_array()
        .unwrap();
    assert_eq!(route_items.len(), 11);
    assert_eq!(route_items[0], "backlog");
    assert_eq!(route_items[10], "cancelled");
}

#[tokio::test]
async fn a_job_is_dispatched_over_mcp_as_mcp() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;
    walk_to(&daemon, 1, "dev").await;

    let job = parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await);
    assert_eq!(job["id"], 1);
    assert_eq!(job["key"], "#1/dev/r1");
    assert_eq!(job["role"], "backend");
    assert_eq!(job["state"], "queued");

    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "job.queued");
    assert_eq!(rows[0]["actor"], "mcp");

    // The card shows it on the board tool.
    let board = parsed(&call(&daemon, "board_list", json!({})).await);
    assert_eq!(board["stations"][3]["tickets"][0]["job"]["key"], "#1/dev/r1");

    // The route also says why a queued job waits; the tool shows the job itself.
    let mut rest = json_body(daemon.send(without_body(authed("GET", "/api/jobs/1"))).await).await;
    rest.as_object_mut().unwrap().remove("waiting");
    assert_eq!(rest, job);
}

#[tokio::test]
async fn a_job_the_board_refuses_is_a_tool_error() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;

    assert_refused(
        &call(&daemon, "job_dispatch", json!({ "ticket": 42 })).await,
        "ticket 42 was not found",
    );

    let backlog = call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await;
    assert_eq!(backlog["isError"], true);
    assert!(
        text(&backlog).contains("Backlog station has no role"),
        "{}",
        text(&backlog)
    );

    walk_to(&daemon, 1, "test").await;
    parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await);

    let open = call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await;
    assert_eq!(open["isError"], true);
    assert!(
        text(&open).contains("already has the open job #1/test/r1"),
        "{}",
        text(&open)
    );

    let missing = call(&daemon, "job_dispatch", json!({})).await;
    assert_eq!(missing["isError"], true);
    assert!(text(&missing).contains("missing field `ticket`"));
}

#[tokio::test]
async fn job_dispatch_picks_the_role_that_serves_the_station() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;
    walk_to(&daemon, 1, "dev").await;

    // Dev defaults to the backend; the frontend can be picked explicitly — both work the dev station.
    let frontend = parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 1, "role": "frontend" })).await);
    assert_eq!(frontend["role"], "frontend");
    assert_eq!(frontend["key"], "#1/dev/r1");

    // A role that does not serve the station is refused.
    let daemon2 = Daemon::new();
    daemon2.create("Ticket").await;
    walk_to(&daemon2, 1, "dev").await;
    let refused = call(&daemon2, "job_dispatch", json!({ "ticket": 1, "role": "reviewer" })).await;
    assert_refused(&refused, "the reviewer role does not work the Dev station");
    let unknown = call(&daemon2, "job_dispatch", json!({ "ticket": 1, "role": "chef" })).await;
    assert!(text(&unknown).starts_with("unknown role `chef`"), "{}", text(&unknown));

    // Spec defaults to the planner; the scout can be picked for research-only work.
    let daemon3 = Daemon::new();
    daemon3.create("Ticket").await;
    walk_to(&daemon3, 1, "spec").await;
    let scout = parsed(&call(&daemon3, "job_dispatch", json!({ "ticket": 1, "role": "scout" })).await);
    assert_eq!(scout["role"], "scout");
    assert_eq!(scout["station"], "spec");

    let daemon4 = Daemon::new();
    daemon4.create("Ticket").await;
    walk_to(&daemon4, 1, "spec").await;
    let planner = parsed(&call(&daemon4, "job_dispatch", json!({ "ticket": 1 })).await);
    assert_eq!(planner["role"], "planner");

    // Security review has its own role.
    let daemon5 = Daemon::new();
    daemon5.create("Ticket").await;
    walk_to(&daemon5, 1, "security_review").await;
    let security = parsed(&call(&daemon5, "job_dispatch", json!({ "ticket": 1 })).await);
    assert_eq!(security["role"], "security_reviewer");
}

#[tokio::test]
async fn job_list_pages_the_jobs_like_the_rest_route() {
    let daemon = Daemon::new();
    daemon.create("A").await;
    daemon.create("B").await;
    walk_to(&daemon, 1, "dev").await;
    walk_to(&daemon, 2, "dev").await;
    parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await);
    parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 2 })).await);

    // All jobs, newest first — the same page the REST route returns.
    let all = parsed(&call(&daemon, "job_list", json!({})).await);
    let ids: Vec<i64> = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|job| job["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [2, 1]);
    assert_eq!(all["next_before"], Value::Null);

    let mut rest = json_body(daemon.send(without_body(authed("GET", "/api/jobs"))).await).await;

    for job in rest["items"].as_array_mut().unwrap() {
        job.as_object_mut().unwrap().remove("waiting");
    }

    assert_eq!(all, rest);

    // Filter by ticket and by state; page with before/limit.
    let one = parsed(&call(&daemon, "job_list", json!({ "ticket": 1 })).await);
    assert_eq!(one["items"].as_array().unwrap().len(), 1);
    assert_eq!(one["items"][0]["ticket_id"], 1);

    let queued = parsed(&call(&daemon, "job_list", json!({ "state": "queued", "limit": 1 })).await);
    assert_eq!(queued["items"].as_array().unwrap().len(), 1);
    assert_eq!(queued["next_before"], 2);
    let next = parsed(&call(&daemon, "job_list", json!({ "state": "queued", "before": 2 })).await);
    assert_eq!(next["items"][0]["id"], 1);
    assert_eq!(next["next_before"], Value::Null);

    // An unknown state is refused listing the six; a bad limit is refused.
    let bad = call(&daemon, "job_list", json!({ "state": "limbo" })).await;
    assert!(text(&bad).starts_with("unknown job state `limbo`"), "{}", text(&bad));
    assert_refused(
        &call(&daemon, "job_list", json!({ "limit": 0 })).await,
        "the limit must be at least 1",
    );
}

#[tokio::test]
async fn job_cancel_cancels_a_job_as_mcp_and_refuses_a_finished_one() {
    let (daemon, job) = daemon_with_running_job().await;

    let cancelled = parsed(&call(&daemon, "job_cancel", json!({ "job": job })).await);
    assert_eq!(cancelled["state"], "cancelled");

    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "job.cancelled");
    assert_eq!(rows[0]["actor"], "mcp");

    // Cancelling again is a no-op that logs nothing; a missing job is a tool error.
    let before = activity_rows(&daemon).await;
    let again = parsed(&call(&daemon, "job_cancel", json!({ "job": job })).await);
    assert_eq!(again["state"], "cancelled");
    assert_eq!(activity_rows(&daemon).await, before);
    assert_refused(
        &call(&daemon, "job_cancel", json!({ "job": 42 })).await,
        "job 42 was not found",
    );

    // A finished job cannot be cancelled.
    let (daemon2, job2) = daemon_with_running_job().await;
    parsed(
        &call(
            &daemon2,
            "task_done",
            json!({ "job": job2, "summary": "x", "head": "0123456789abcdef0123456789abcdef01234567" }),
        )
        .await,
    );
    let refused = call(&daemon2, "job_cancel", json!({ "job": job2 })).await;
    assert_eq!(refused["isError"], true);
    assert!(
        text(&refused).contains("is done and cannot be cancelled"),
        "{}",
        text(&refused)
    );
}

#[tokio::test]
async fn a_ticket_is_created_read_moved_and_listed() {
    let daemon = Daemon::new();

    let created = parsed(
        &call(
            &daemon,
            "ticket_create",
            json!({ "title": "  Fix the bug  ", "description": "It breaks." }),
        )
        .await,
    );
    assert_eq!(created["id"], 1);
    assert_eq!(created["title"], "Fix the bug");
    assert_eq!(created["description"], "It breaks.");
    assert_eq!(created["station"], "backlog");
    assert_eq!(created["round"], 0);

    let read = parsed(&call(&daemon, "ticket_get", json!({ "id": 1 })).await);
    assert_eq!(read, created);

    walk_to(&daemon, 1, "awaiting_approval").await;
    let moved = parsed(&call(&daemon, "ticket_get", json!({ "id": 1 })).await);
    assert_eq!(moved["station"], "awaiting_approval");

    let board = parsed(&call(&daemon, "board_list", json!({})).await);
    let stations = board["stations"].as_array().unwrap();
    assert_eq!(stations.len(), 11);
    assert_eq!(stations[7]["id"], "awaiting_approval");
    assert_eq!(stations[7]["tickets"][0]["id"], 1);
    // The creation plus the seven steps of the walk.
    assert_eq!(board["cursor"], 8);

    // The REST API shows the same ticket.
    let rest = json_body(daemon.send(without_body(authed("GET", "/api/tickets/1"))).await).await;
    assert_eq!(rest, moved);
}

#[tokio::test]
async fn a_description_is_optional() {
    let daemon = Daemon::new();

    let created = parsed(&call(&daemon, "ticket_create", json!({ "title": "Bare" })).await);

    assert_eq!(created["description"], "");
}

#[tokio::test]
async fn bad_ticket_input_is_a_tool_error_with_the_rest_messages() {
    let daemon = Daemon::new();
    let title_message = "the title must be 1 to 200 characters";

    assert_refused(
        &call(&daemon, "ticket_create", json!({ "title": "" })).await,
        title_message,
    );
    assert_refused(
        &call(&daemon, "ticket_create", json!({ "title": "  \t " })).await,
        title_message,
    );
    assert_refused(
        &call(&daemon, "ticket_create", json!({ "title": "x".repeat(201) })).await,
        title_message,
    );
    assert_refused(
        &call(
            &daemon,
            "ticket_create",
            json!({ "title": "ok", "description": "x".repeat(20_001) }),
        )
        .await,
        "the description must be at most 20000 characters",
    );

    // The limits themselves are fine.
    let longest = parsed(
        &call(
            &daemon,
            "ticket_create",
            json!({ "title": "t".repeat(200), "description": "d".repeat(20_000) }),
        )
        .await,
    );
    assert_eq!(longest["id"], 1, "the refused calls created nothing");
    assert_eq!(activity_rows(&daemon).await.len(), 1);
}

#[tokio::test]
async fn a_missing_ticket_is_a_tool_error() {
    let daemon = Daemon::new();

    assert_refused(
        &call(&daemon, "ticket_get", json!({ "id": 42 })).await,
        "ticket 42 was not found",
    );
    assert_refused(
        &call(&daemon, "ticket_move", json!({ "id": 42, "station": "dev" })).await,
        "ticket 42 was not found",
    );
    assert_refused(
        &call(&daemon, "activity_list", json!({ "ticket": 42 })).await,
        "ticket 42 was not found",
    );
}

#[tokio::test]
async fn an_unknown_station_is_a_tool_error_that_lists_the_stations() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;

    let result = call(&daemon, "ticket_move", json!({ "id": 1, "station": "limbo" })).await;

    assert_eq!(result["isError"], true);
    assert!(text(&result).starts_with("unknown station `limbo`; the stations are backlog, spec,"));
    let ticket = json_body(daemon.send(without_body(authed("GET", "/api/tickets/1"))).await).await;
    assert_eq!(ticket["station"], "backlog");
    assert_eq!(activity_rows(&daemon).await.len(), 1);
}

#[tokio::test]
async fn arguments_that_do_not_fit_the_schema_are_a_tool_error() {
    let daemon = Daemon::new();

    let wrong_type = call(&daemon, "ticket_create", json!({ "title": 5 })).await;
    assert_eq!(wrong_type["isError"], true);
    assert!(text(&wrong_type).starts_with("failed to deserialize parameters"));

    let missing = call(&daemon, "ticket_get", json!({})).await;
    assert_eq!(missing["isError"], true);
    assert!(text(&missing).contains("missing field `id`"));

    // A tool that takes no arguments also works when none are sent.
    let reply = send(&daemon, "tools/call", json!({ "name": "board_list" })).await;
    assert_eq!(reply["result"]["isError"], false);
}

#[tokio::test]
async fn an_unknown_tool_is_a_protocol_error() {
    let daemon = Daemon::new();

    let reply = send(
        &daemon,
        "tools/call",
        json!({ "name": "ticket_delete", "arguments": {} }),
    )
    .await;

    assert_eq!(reply["error"]["code"], -32602);
    assert_eq!(reply["error"]["message"], "tool not found");
    assert!(reply.get("result").is_none());
}

#[tokio::test]
async fn the_activity_list_pages_like_the_rest_api() {
    let daemon = Daemon::new();
    for number in 0..5 {
        daemon.create(&format!("Ticket {number}")).await;
    }

    let first = parsed(&call(&daemon, "activity_list", json!({ "limit": 2 })).await);
    let ids: Vec<i64> = first["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [5, 4]);
    assert_eq!(first["next_before"], 4);

    let next = parsed(&call(&daemon, "activity_list", json!({ "limit": 2, "before": 4 })).await);
    assert_eq!(next["items"][0]["id"], 3);

    let one = parsed(&call(&daemon, "activity_list", json!({ "ticket": 2 })).await);
    assert_eq!(one["items"].as_array().unwrap().len(), 1);
    assert_eq!(one["items"][0]["ticket_id"], 2);
    assert_eq!(one["next_before"], Value::Null);

    assert_refused(
        &call(&daemon, "activity_list", json!({ "limit": 0 })).await,
        "the limit must be at least 1",
    );

    let capped = parsed(&call(&daemon, "activity_list", json!({ "limit": 1000 })).await);
    assert_eq!(capped["items"].as_array().unwrap().len(), 5);
}

#[tokio::test]
async fn a_change_over_mcp_is_logged_as_mcp_and_a_change_over_rest_as_the_user() {
    let daemon = Daemon::new();

    daemon.create("From the board").await;
    call(&daemon, "ticket_create", json!({ "title": "From an agent" })).await;
    call(&daemon, "ticket_move", json!({ "id": 2, "station": "spec" })).await;
    daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "dev" }),
        ))
        .await;

    let rows = activity_rows(&daemon).await;
    let seen: Vec<(&str, &str, i64)> = rows
        .iter()
        .rev()
        .map(|row| {
            (
                row["actor"].as_str().unwrap(),
                row["kind"].as_str().unwrap(),
                row["ticket_id"].as_i64().unwrap(),
            )
        })
        .collect();

    assert_eq!(
        seen,
        [
            ("user", "ticket.created", 1),
            ("mcp", "ticket.created", 2),
            ("mcp", "ticket.moved", 2),
            ("user", "ticket.moved", 1),
        ]
    );
    assert_eq!(rows[1]["data"], json!({ "from": "backlog", "to": "spec" }));
}

#[tokio::test]
async fn moving_to_the_current_station_returns_the_ticket_and_logs_nothing() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;

    let same = parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "backlog" })).await);

    assert_eq!(same["station"], "backlog");
    assert_eq!(activity_rows(&daemon).await.len(), 1);
}

#[tokio::test]
async fn a_change_over_mcp_reaches_the_live_board() {
    let daemon = Daemon::new();
    let mut events = daemon.state.store.subscribe();

    call(&daemon, "ticket_create", json!({ "title": "Live" })).await;
    walk_to(&daemon, 1, "dev").await;

    let created = timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap();
    assert_eq!(created.activity.kind, "ticket.created");
    assert_eq!(created.activity.actor, "mcp");
    assert_eq!(created.ticket.as_ref().unwrap().title, "Live");

    // The walk publishes one move per step; the last lands in dev.
    let mut moved = None;

    for _ in 0..3 {
        let event = timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap();
        assert_eq!(event.activity.kind, "ticket.moved");
        assert_eq!(event.activity.actor, "mcp");
        moved = Some(event);
    }

    assert_eq!(moved.unwrap().ticket.as_ref().unwrap().station.as_str(), "dev");
}

#[tokio::test]
async fn ticket_spec_writes_the_spec_and_acceptance_and_logs_them() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;

    let ticket = parsed(
        &call(
            &daemon,
            "ticket_spec",
            json!({ "id": 1, "spec": "Login with email.", "acceptance": "Works with SSO." }),
        )
        .await,
    );
    assert_eq!(ticket["spec"], "Login with email.");
    assert_eq!(ticket["acceptance"], "Works with SSO.");

    // ticket_get and the REST API show them.
    let fetched = parsed(&call(&daemon, "ticket_get", json!({ "id": 1 })).await);
    assert_eq!(fetched["spec"], "Login with email.");
    let rest = json_body(daemon.send(without_body(authed("GET", "/api/tickets/1"))).await).await;
    assert_eq!(rest["acceptance"], "Works with SSO.");

    // Only the fields given change on a second call.
    let updated = parsed(
        &call(
            &daemon,
            "ticket_spec",
            json!({ "id": 1, "acceptance": "Also without SSO." }),
        )
        .await,
    );
    assert_eq!(updated["spec"], "Login with email.");
    assert_eq!(updated["acceptance"], "Also without SSO.");

    // Newest first: the second write logs only the acceptance, the first logs both.
    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "ticket.spec");
    assert_eq!(rows[0]["actor"], "mcp");
    assert_eq!(rows[0]["data"], json!({ "acceptance": "Also without SSO." }));
    assert_eq!(
        rows[1]["data"],
        json!({ "spec": "Login with email.", "acceptance": "Works with SSO." })
    );
}

#[tokio::test]
async fn ticket_spec_without_a_field_is_refused_and_a_missing_ticket_is_a_tool_error() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;

    assert_refused(
        &call(&daemon, "ticket_spec", json!({ "id": 1 })).await,
        "nothing to write: give `spec` and/or `acceptance`",
    );
    assert_refused(
        &call(&daemon, "ticket_spec", json!({ "id": 42, "spec": "x" })).await,
        "ticket 42 was not found",
    );
    assert_eq!(
        activity_rows(&daemon).await.len(),
        1,
        "the refused calls logged nothing"
    );
}

#[tokio::test]
async fn ticket_move_moves_the_ticket_as_mcp() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;

    let ticket = parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "spec" })).await);
    assert_eq!(ticket["station"], "spec");

    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "ticket.moved");
    assert_eq!(rows[0]["actor"], "mcp");
    assert_eq!(rows[0]["data"], json!({ "from": "backlog", "to": "spec" }));

    let bad = call(&daemon, "ticket_move", json!({ "id": 1, "station": "limbo" })).await;
    assert_eq!(bad["isError"], true);
    assert!(text(&bad).starts_with("unknown station `limbo`"));
}

#[tokio::test]
async fn ticket_route_sets_the_route_the_later_moves_follow_as_mcp() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;
    walk_to(&daemon, 1, "dev").await;

    // The PM bypasses test and review for a small fix: the route starts at the current station and follows the train.
    let ticket = parsed(
        &call(
            &daemon,
            "ticket_route",
            json!({ "id": 1, "stations": ["dev", "awaiting_approval", "merge", "done"] }),
        )
        .await,
    );
    assert_eq!(ticket["route"], json!(["dev", "awaiting_approval", "merge", "done"]));

    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "ticket.routed");
    assert_eq!(rows[0]["actor"], "mcp");
    assert_eq!(
        rows[0]["data"],
        json!({ "route": ["dev", "awaiting_approval", "merge", "done"] })
    );

    // A route out of train order, or not starting at the ticket's station, is refused.
    let bad = call(&daemon, "ticket_route", json!({ "id": 1, "stations": ["dev", "spec"] })).await;
    assert_refused(&bad, "the route of #1 must start at Dev and follow the train order");
    let other = call(&daemon, "ticket_route", json!({ "id": 1, "stations": ["spec", "dev"] })).await;
    assert_refused(&other, "the route of #1 must start at Dev and follow the train order");
    let unknown = call(
        &daemon,
        "ticket_route",
        json!({ "id": 1, "stations": ["dev", "limbo"] }),
    )
    .await;
    assert!(
        text(&unknown).starts_with("unknown station `limbo`"),
        "{}",
        text(&unknown)
    );

    // Forward moves off the route are refused; on-route moves go through and consume the route.
    let off = call(&daemon, "ticket_move", json!({ "id": 1, "station": "test" })).await;
    assert_eq!(off["isError"], true);
    assert!(
        text(&off).contains("the flow does not allow #1 from Dev to Test"),
        "{}",
        text(&off)
    );

    let on = parsed(
        &call(
            &daemon,
            "ticket_move",
            json!({ "id": 1, "station": "awaiting_approval" }),
        )
        .await,
    );
    assert_eq!(on["station"], "awaiting_approval");
    assert_eq!(on["route"], json!(["awaiting_approval", "merge", "done"]));

    // Back to dev with findings is always allowed and leaves the route: it is consumed, the full train applies again.
    let rework = parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "dev" })).await);
    assert_eq!(rework["station"], "dev");
    assert_eq!(rework["route"], json!([]));
    let free = parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "test" })).await);
    assert_eq!(free["station"], "test");

    // Cancelled stays allowed on a route, and an empty route clears it.
    walk_to(&daemon, 1, "dev").await;
    call(&daemon, "ticket_route", json!({ "id": 1, "stations": ["dev", "done"] })).await;
    let cancelled = parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "cancelled" })).await);
    assert_eq!(cancelled["station"], "cancelled");

    let daemon2 = Daemon::new();
    daemon2.create("Ticket").await;
    call(
        &daemon2,
        "ticket_route",
        json!({ "id": 1, "stations": ["backlog", "dev"] }),
    )
    .await;
    let cleared = parsed(&call(&daemon2, "ticket_route", json!({ "id": 1, "stations": [] })).await);
    assert_eq!(cleared["route"], json!([]));
}

#[tokio::test]
async fn task_answer_logs_the_answer_with_the_newest_asked_question() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;
    walk_to(&daemon, 1, "dev").await;

    // A worker's running job asks a question.
    daemon
        .state
        .store
        .dispatch_job(harness_useful_kanban::store::Actor::User, 1, None)
        .await
        .unwrap();
    let claimed = daemon
        .state
        .store
        .claim_next(
            &harness_useful_kanban::squad::Harness::ALL,
            &[harness_useful_kanban_protocol::RuntimeKind::Process],
            &[],
            None,
        )
        .await
        .unwrap()
        .unwrap();
    daemon
        .state
        .store
        .append_job_event(
            claimed.id,
            harness_useful_kanban_protocol::JobEvent::Ask {
                question: "Which DB?".to_owned(),
            },
        )
        .await
        .unwrap();

    // Without `question`, the newest ask of the ticket's jobs is answered.
    let ticket = parsed(&call(&daemon, "task_answer", json!({ "ticket": 1, "answer": "Postgres." })).await);
    assert_eq!(ticket["id"], 1);

    let rows = activity_rows(&daemon).await;
    let answered = rows.iter().find(|row| row["kind"] == "task.answered").unwrap();
    assert_eq!(answered["actor"], "mcp");
    assert_eq!(
        answered["data"],
        json!({ "question": "Which DB?", "answer": "Postgres." })
    );

    // With `question` given, that one is recorded.
    call(
        &daemon,
        "task_answer",
        json!({ "ticket": 1, "answer": "SQLite for tests.", "question": "And in tests?" }),
    )
    .await;
    let rows = activity_rows(&daemon).await;
    assert_eq!(
        rows[0]["data"],
        json!({ "question": "And in tests?", "answer": "SQLite for tests." })
    );
}

#[tokio::test]
async fn task_answer_without_a_question_anywhere_is_refused() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;

    let result = call(&daemon, "task_answer", json!({ "ticket": 1, "answer": "x" })).await;
    assert_eq!(result["isError"], true);
    assert!(text(&result).contains("no question to answer"), "{}", text(&result));

    assert_refused(
        &call(&daemon, "task_answer", json!({ "ticket": 42, "answer": "x" })).await,
        "ticket 42 was not found",
    );
}

/// A daemon with a ticket in `dev` whose job is claimed (running) on the branch `kanban/1`; returns (daemon, job id).
async fn daemon_with_running_job() -> (Daemon, i64) {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;
    walk_to(&daemon, 1, "dev").await;
    let job = parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await);
    let id = job["id"].as_i64().unwrap();

    let claimed = daemon
        .state
        .store
        .claim_next(
            &harness_useful_kanban::squad::Harness::ALL,
            &[harness_useful_kanban_protocol::RuntimeKind::Process],
            &[],
            None,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, id);

    (daemon, id)
}

async fn job_events(daemon: &Daemon, job: i64) -> Vec<Value> {
    let response = daemon
        .send(without_body(authed("GET", &format!("/api/jobs/{job}/events"))))
        .await;

    json_body(response).await["items"].as_array().unwrap().clone()
}

#[tokio::test]
async fn task_get_returns_the_job_and_its_ticket_as_the_handoff_packet() {
    let (daemon, job) = daemon_with_running_job().await;
    call(&daemon, "ticket_spec", json!({ "id": 1, "spec": "Login." })).await;

    let packet = parsed(&call(&daemon, "task_get", json!({ "job": job })).await);
    assert_eq!(packet["job"]["id"], job);
    assert_eq!(packet["job"]["branch"], "kanban/1");
    assert_eq!(packet["job"]["state"], "running");
    assert_eq!(packet["ticket"]["title"], "Ticket");
    assert_eq!(packet["ticket"]["spec"], "Login.");

    assert_refused(
        &call(&daemon, "task_get", json!({ "job": 42 })).await,
        "job 42 was not found",
    );
}

#[tokio::test]
async fn task_update_and_task_ask_land_in_the_running_jobs_log() {
    let (daemon, job) = daemon_with_running_job().await;

    let row = parsed(&call(&daemon, "task_update", json!({ "job": job, "text": "halfway" })).await);
    assert_eq!(row["kind"], "progress");
    assert_eq!(row["data"]["text"], "halfway");

    let asked = parsed(&call(&daemon, "task_ask", json!({ "job": job, "question": "Which DB?" })).await);
    assert_eq!(asked["event"]["kind"], "ask");
    assert_eq!(asked["job"]["state"], "parked", "asking parks the job");
    assert!(asked["note"].as_str().unwrap().contains("asked, end your turn"));

    let events = job_events(&daemon, job).await;
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["kind"], "progress");
    assert_eq!(events[1]["kind"], "ask");
    assert_eq!(events[1]["data"]["question"], "Which DB?");

    // The PM can answer the newest ask without naming it; the answer resumes the parked job.
    call(&daemon, "task_answer", json!({ "ticket": 1, "answer": "Postgres." })).await;
    let rows = activity_rows(&daemon).await;
    let answered = rows.iter().find(|row| row["kind"] == "task.answered").unwrap();
    assert_eq!(answered["data"]["question"], "Which DB?");
    let resumed = rows.iter().find(|row| row["kind"] == "job.resumed").unwrap();
    assert_eq!(resumed["data"]["job"]["state"], "running");
}

#[tokio::test]
async fn task_ask_parks_the_job_frees_its_seat_and_task_answer_resumes_it() {
    let (daemon, job) = daemon_with_running_job().await;

    // The worker asks and is told to end its turn; the job is parked and its seat freed.
    let asked = parsed(&call(&daemon, "task_ask", json!({ "job": job, "question": "Which DB?" })).await);
    assert_eq!(asked["job"]["state"], "parked");
    assert_eq!(asked["job"]["seat"], Value::Null);
    assert!(asked["note"].as_str().unwrap().starts_with("asked, end your turn"));

    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "job.parked");
    assert_eq!(rows[0]["actor"], "mcp");
    assert_eq!(rows[0]["data"]["job"]["state"], "parked");
    assert_eq!(rows[0]["data"]["job"]["seat"], Value::Null);

    // The freed seat runs another ticket's job while this one is parked.
    daemon.create("Second").await;
    walk_to(&daemon, 2, "dev").await;
    let other = parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 2 })).await);
    let other_id = other["id"].as_i64().unwrap();
    let claimed = daemon
        .state
        .store
        .claim_next(
            &harness_useful_kanban::squad::Harness::ALL,
            &[harness_useful_kanban_protocol::RuntimeKind::Process],
            &[],
            None,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, other_id);
    assert_eq!(claimed.seat.as_deref(), Some("backend-1"));

    // The parked job still holds its ticket: no second dispatch, no update, no second ask.
    let again = call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await;
    assert!(
        text(&again).contains("already has the open job #1/dev/r1"),
        "{}",
        text(&again)
    );
    let update = call(&daemon, "task_update", json!({ "job": job, "text": "x" })).await;
    assert!(text(&update).contains("is parked, not running"), "{}", text(&update));

    // While the seat is busy, the PM's answer is refused and nothing is logged.
    let rows_before = activity_rows(&daemon).await;
    let refused = call(&daemon, "task_answer", json!({ "ticket": 1, "answer": "Postgres." })).await;
    assert_eq!(refused["isError"], true);
    assert!(
        text(&refused).contains("no backend seat is free to resume #1/dev/r1"),
        "{}",
        text(&refused)
    );
    assert_eq!(activity_rows(&daemon).await, rows_before);

    // Free the seat, and the answer lands and resumes the parked job on it.
    let cancelled = daemon
        .send(with_json(
            authed("POST", &format!("/api/jobs/{other_id}/cancel")),
            &json!({}),
        ))
        .await;
    assert_eq!(cancelled.status(), StatusCode::OK);

    parsed(&call(&daemon, "task_answer", json!({ "ticket": 1, "answer": "Postgres." })).await);
    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "job.resumed");
    assert_eq!(rows[0]["actor"], "mcp");
    assert_eq!(rows[0]["data"]["job"]["state"], "running");
    assert_eq!(rows[0]["data"]["job"]["seat"], "backend-1");
    assert_eq!(rows[1]["kind"], "task.answered");

    let packet = parsed(&call(&daemon, "task_get", json!({ "job": job })).await);
    assert_eq!(packet["job"]["state"], "running");
    assert_eq!(packet["job"]["seat"], "backend-1");
}

#[tokio::test]
async fn a_parked_job_is_not_in_the_queue_and_can_be_cancelled() {
    let (daemon, job) = daemon_with_running_job().await;
    parsed(&call(&daemon, "task_ask", json!({ "job": job, "question": "q" })).await);

    // Parked jobs resume through their own session, not the queue: nothing is claimed.
    let next = daemon
        .state
        .store
        .claim_next(
            &harness_useful_kanban::squad::Harness::ALL,
            &[harness_useful_kanban_protocol::RuntimeKind::Process],
            &[],
            None,
        )
        .await
        .unwrap();
    assert!(next.is_none());

    // A parked job cancels like a queued or running one.
    let response = daemon
        .send(with_json(
            authed("POST", &format!("/api/jobs/{job}/cancel")),
            &json!({}),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_body(response).await["state"], "cancelled");

    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "job.cancelled");
    assert_eq!(rows[0]["data"]["job"]["state"], "cancelled");
}

#[tokio::test]
async fn task_update_and_task_ask_refuse_a_job_that_is_not_running() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;
    walk_to(&daemon, 1, "dev").await;
    let job = parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await);

    // Still queued: nothing is running yet.
    let result = call(&daemon, "task_update", json!({ "job": job["id"], "text": "x" })).await;
    assert_eq!(result["isError"], true);
    assert!(text(&result).contains("not running"), "{}", text(&result));

    let asked = call(&daemon, "task_ask", json!({ "job": job["id"], "question": "q" })).await;
    assert_eq!(asked["isError"], true);

    assert_refused(
        &call(&daemon, "task_update", json!({ "job": 42, "text": "x" })).await,
        "job 42 was not found",
    );
}

#[tokio::test]
async fn an_explicit_verdict_overrides_the_closing_line() {
    let (daemon, job) = daemon_with_running_job().await;

    let done = parsed(
        &call(
            &daemon,
            "task_done",
            json!({
                "job": job, "summary": "Verdict: pass", "verdict": "changes", "head": "abc"
            }),
        )
        .await,
    );

    assert_eq!(done["verdict"], "changes");
}

#[tokio::test]
async fn task_done_finishes_the_job_as_mcp_with_the_given_head() {
    let (daemon, job) = daemon_with_running_job().await;

    let done = parsed(
        &call(
            &daemon,
            "task_done",
            json!({ "job": job, "summary": "All done.", "head": "0123456789abcdef0123456789abcdef01234567" }),
        )
        .await,
    );
    assert_eq!(done["state"], "done");
    assert_eq!(done["result"], "All done.");
    assert_eq!(done["head"], "0123456789abcdef0123456789abcdef01234567");

    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "job.done");
    assert_eq!(rows[0]["actor"], "mcp");

    // A second task_done is refused: the job is not running any more.
    let again = call(
        &daemon,
        "task_done",
        json!({ "job": job, "summary": "x", "head": "abc" }),
    )
    .await;
    assert_eq!(again["isError"], true);
    assert!(text(&again).contains("not running"), "{}", text(&again));
}

#[tokio::test]
async fn task_done_without_a_head_reads_the_branch_in_the_project_repository() {
    use std::process::Command as StdCommand;

    use harness_useful_kanban::project::Project;
    use harness_useful_kanban::squad::Squad;
    use tempfile::TempDir;

    let repo = TempDir::new().unwrap();
    let git = |args: &[&str]| {
        let output = StdCommand::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .current_dir(repo.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}");

        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(repo.path().join("a.txt"), "a\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "first"]);
    git(&["checkout", "--quiet", "-b", "kanban/1"]);
    std::fs::write(repo.path().join("b.txt"), "b\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "the work"]);
    let tip = git(&["rev-parse", "HEAD"]);
    git(&["checkout", "--quiet", "main"]);

    let daemon = Daemon::configured(Squad::default(), |state| {
        state.with_project(Project {
            repo: Some(repo.path().to_owned()),
            base_ref: "main".to_owned(),
            ..Project::default()
        })
    });
    daemon.create("Ticket").await;
    walk_to(&daemon, 1, "dev").await;
    parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await);
    daemon
        .state
        .store
        .claim_next(
            &harness_useful_kanban::squad::Harness::ALL,
            &[harness_useful_kanban_protocol::RuntimeKind::Process],
            &[],
            None,
        )
        .await
        .unwrap();

    let done = parsed(&call(&daemon, "task_done", json!({ "job": 1, "summary": "Done." })).await);
    assert_eq!(done["state"], "done");
    assert_eq!(
        done["head"], tip,
        "the head is the branch tip in the project repository"
    );
}

#[tokio::test]
async fn project_list_shows_every_project_and_which_ones_the_runner_clones() {
    let daemon = Daemon::new();
    let repo = tempfile::TempDir::new().unwrap();
    daemon
        .state
        .create_project(
            Actor::User,
            serde_json::from_value(json!({ "name": "Local", "repo": repo.path().display().to_string() })).unwrap(),
        )
        .await
        .unwrap();
    daemon
        .state
        .create_project(
            Actor::User,
            serde_json::from_value(json!({
                "name": "Cloned", "forge": "gitlab", "slug": "group/app", "token": "env://T", "base_branch": "trunk"
            }))
            .unwrap(),
        )
        .await
        .unwrap();

    let list = parsed(&call(&daemon, "project_list", json!({})).await);

    assert_eq!(
        list,
        json!([
            { "id": 1, "name": "default", "forge": "plain", "base_branch": "main", "clone": false },
            {
                "id": 2, "name": "Local", "forge": "plain", "base_branch": "main", "clone": false,
                "repo": repo.path().display().to_string()
            },
            {
                "id": 3, "name": "Cloned", "forge": "gitlab", "slug": "group/app", "base_branch": "trunk",
                "clone": true
            }
        ])
    );
}

#[tokio::test]
async fn ticket_create_takes_a_project_and_the_tickets_carry_it() {
    let daemon = Daemon::new();
    daemon
        .state
        .create_project(
            Actor::User,
            serde_json::from_value(json!({
                "name": "Cloned", "forge": "github", "slug": "o/r", "token": "env://T"
            }))
            .unwrap(),
        )
        .await
        .unwrap();

    // Left out: the default project.
    let plain = parsed(&call(&daemon, "ticket_create", json!({ "title": "Plain" })).await);
    assert_eq!(plain["project"], 1);

    let chosen = parsed(&call(&daemon, "ticket_create", json!({ "title": "Chosen", "project": 2 })).await);
    assert_eq!(chosen["project"], 2);
    assert_eq!(
        parsed(&call(&daemon, "ticket_get", json!({ "id": 2 })).await)["project"],
        2
    );

    let listed = parsed(&call(&daemon, "ticket_list", json!({})).await);
    let projects: Vec<&Value> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|ticket| &ticket["project"])
        .collect();
    assert_eq!(projects, [&json!(1), &json!(2)]);

    // An unknown project is refused and no ticket is made.
    assert_refused(
        &call(&daemon, "ticket_create", json!({ "title": "Lost", "project": 99 })).await,
        "project 99 does not exist; see project_list",
    );
    assert_eq!(
        parsed(&call(&daemon, "ticket_list", json!({})).await)["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn task_done_without_a_head_on_a_clone_project_asks_for_one() {
    let daemon = Daemon::new();
    daemon
        .state
        .create_project(
            Actor::User,
            serde_json::from_value(json!({
                "name": "Cloned", "forge": "github", "slug": "o/r", "token": "env://T"
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    parsed(&call(&daemon, "ticket_create", json!({ "title": "T", "project": 2 })).await);
    walk_to(&daemon, 1, "dev").await;
    parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await);
    daemon
        .state
        .store
        .claim_next(
            &harness_useful_kanban::squad::Harness::ALL,
            &[harness_useful_kanban_protocol::RuntimeKind::Process],
            &[],
            None,
        )
        .await
        .unwrap();

    let refused = call(&daemon, "task_done", json!({ "job": 1, "summary": "Done." })).await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(text(&refused).contains("give `head`"), "{}", text(&refused));

    // With a head the job finishes as always.
    let done = parsed(
        &call(
            &daemon,
            "task_done",
            json!({ "job": 1, "summary": "Done.", "head": "0123456789abcdef0123456789abcdef01234567" }),
        )
        .await,
    );
    assert_eq!(done["state"], "done");
}

#[tokio::test]
async fn secret_list_returns_the_declared_names_and_nothing_else() {
    use harness_useful_kanban::project::Project;
    use harness_useful_kanban::squad::Squad;

    let daemon = Daemon::configured(Squad::default(), |state| {
        state.with_project(Project {
            secrets: vec![
                "op://Dev/app-db/url".to_owned(),
                "vault://kv/test/stripe#key".to_owned(),
            ],
            ..Project::default()
        })
    });

    let list = parsed(&call(&daemon, "secret_list", json!({})).await);
    assert_eq!(
        list["names"],
        json!(["op://Dev/app-db/url", "vault://kv/test/stripe#key"])
    );
    // No role declares env references, so no roles are listed.
    assert_eq!(list["roles"], json!({}));

    // A daemon that declares none lists none.
    let empty = Daemon::new();
    let list = parsed(&call(&empty, "secret_list", json!({})).await);
    assert_eq!(list["names"], json!([]));
    assert_eq!(list["roles"], json!({}));
}

#[tokio::test]
async fn secret_list_also_shows_which_role_gets_which_reference() {
    let mut squad = harness_useful_kanban::squad::Squad::default();
    squad.backend.env =
        std::collections::BTreeMap::from([("DATABASE_URL".to_owned(), "op://Dev/app-db/url".to_owned())]);
    squad.tester.env =
        std::collections::BTreeMap::from([("STRIPE_KEY".to_owned(), "vault://kv/test/stripe#key".to_owned())]);
    let daemon = Daemon::with_squad(squad);

    let list = parsed(&call(&daemon, "secret_list", json!({})).await);

    // Names and references only, never values (design 9).
    assert_eq!(
        list["roles"],
        json!({
            "backend": { "DATABASE_URL": "op://Dev/app-db/url" },
            "tester": { "STRIPE_KEY": "vault://kv/test/stripe#key" }
        })
    );
}

#[tokio::test]
async fn secret_request_logs_the_name_only_as_secret_requested() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;

    let row = parsed(
        &call(
            &daemon,
            "secret_request",
            json!({ "name": "op://Dev/app-db/url", "ticket": 1 }),
        )
        .await,
    );
    assert_eq!(row["kind"], "secret.requested");
    assert_eq!(row["actor"], "mcp");
    assert_eq!(row["ticket_id"], 1);
    assert_eq!(row["data"], json!({ "name": "op://Dev/app-db/url" }));

    // Without a ticket the row is not about one.
    let row = parsed(&call(&daemon, "secret_request", json!({ "name": "vault://kv/x#y" })).await);
    assert_eq!(row["kind"], "secret.requested");
    assert_eq!(row["ticket_id"], Value::Null);

    // It shows in the activity log, newest first.
    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "secret.requested");
    assert_eq!(rows[0]["data"]["name"], "vault://kv/x#y");

    // A bad name is refused, and a missing ticket is a tool error; neither logs a row.
    let bad = call(&daemon, "secret_request", json!({ "name": "two words" })).await;
    assert_eq!(bad["isError"], true);
    assert_refused(
        &call(&daemon, "secret_request", json!({ "name": "op://x", "ticket": 42 })).await,
        "ticket 42 was not found",
    );
    assert_eq!(
        activity_rows(&daemon).await.len(),
        3,
        "only the two good requests and the creation"
    );
}

#[tokio::test]
async fn ticket_list_lists_tickets_oldest_first_and_filters_by_station() {
    let daemon = Daemon::new();
    daemon.create("First").await;
    daemon.create("Second").await;
    daemon.create("Third").await;
    walk_to(&daemon, 2, "dev").await;
    walk_to(&daemon, 3, "dev").await;

    let all = parsed(&call(&daemon, "ticket_list", json!({})).await);
    let items = all["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["title"], "First");
    assert_eq!(items[0]["station"], "backlog");
    assert_eq!(items[1]["station"], "dev");

    let dev = parsed(&call(&daemon, "ticket_list", json!({ "station": "dev" })).await);
    let items = dev["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["title"], "Second");
    assert_eq!(items[1]["title"], "Third");

    // The same list the REST route returns.
    let rest = json_body(
        daemon
            .send(without_body(authed("GET", "/api/tickets?station=dev")))
            .await,
    )
    .await;
    assert_eq!(rest, dev);

    let bad = call(&daemon, "ticket_list", json!({ "station": "limbo" })).await;
    assert_eq!(bad["isError"], true);
    assert!(text(&bad).starts_with("unknown station `limbo`"), "{}", text(&bad));
}

#[tokio::test]
async fn pm_moves_follow_the_flow_forward_picks_back_to_dev_and_cancel() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;

    // Forward picks are the PM's to make: skipping stations (design, security_review) is allowed.
    let jump = parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "dev" })).await);
    assert_eq!(jump["station"], "dev");

    // Backwards moves are refused …
    let back = call(&daemon, "ticket_move", json!({ "id": 1, "station": "backlog" })).await;
    assert_eq!(back["isError"], true);
    assert!(
        text(&back).contains("the flow does not allow #1 from Dev to Backlog"),
        "{}",
        text(&back)
    );

    // … except back to dev with findings, from test, review, security_review, awaiting_approval or merge.
    walk_to(&daemon, 1, "security_review").await;
    let rework = parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "dev" })).await);
    assert_eq!(rework["station"], "dev");

    // To cancelled from anywhere: an agent found the ticket already implemented or no longer relevant.
    let cancelled = parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "cancelled" })).await);
    assert_eq!(cancelled["station"], "cancelled");

    // Cancelled is terminal: nothing leaves it over MCP.
    let out = call(&daemon, "ticket_move", json!({ "id": 1, "station": "backlog" })).await;
    assert_eq!(out["isError"], true);
    assert!(text(&out).contains("the flow does not allow"), "{}", text(&out));

    // Done is terminal too (apart from cancelling, which is a forward pick to the last-but-one station).
    let daemon2 = Daemon::new();
    daemon2.create("Ticket").await;
    walk_to(&daemon2, 1, "done").await;
    let out = call(&daemon2, "ticket_move", json!({ "id": 1, "station": "dev" })).await;
    assert_eq!(out["isError"], true);

    // Manual moves on the board (REST) are not checked at all: cancelled can be moved out of by hand.
    let rest = daemon
        .send(with_json(
            authed("POST", "/api/tickets/1/move"),
            &json!({ "station": "backlog" }),
        ))
        .await;
    assert_eq!(rest.status(), StatusCode::OK);
    assert_eq!(json_body(rest).await["station"], "backlog");
}

#[tokio::test]
async fn a_pm_move_back_to_dev_starts_a_new_round_and_the_cap_is_a_tool_error() {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;
    walk_to(&daemon, 1, "test").await;

    // The rework bounce starts round r2 (stored 1) and logs it.
    let rework = parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "dev" })).await);
    assert_eq!(rework["station"], "dev");
    assert_eq!(rework["round"], 1);

    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "ticket.moved");
    assert_eq!(rows[0]["actor"], "mcp");
    assert_eq!(rows[0]["round"], 1);
    assert_eq!(rows[0]["data"], json!({ "from": "test", "to": "dev", "round": 1 }));

    // A job dispatched in the new round carries it in its key.
    let job = parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await);
    assert_eq!(job["key"], "#1/dev/r2");
    assert_eq!(job["round"], 1);

    // The second bounce reaches r3, the cap; past it the move is refused and the PM re-plans or escalates.
    parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "test" })).await);
    let second = parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "dev" })).await);
    assert_eq!(second["round"], 2);

    parsed(&call(&daemon, "ticket_move", json!({ "id": 1, "station": "test" })).await);
    let rows_before = activity_rows(&daemon).await;
    let refused = call(&daemon, "ticket_move", json!({ "id": 1, "station": "dev" })).await;
    assert_refused(
        &refused,
        "#1 is in round 3 of at most 3; the PM re-plans or escalates instead of moving it back to dev again",
    );

    // Nothing moved and nothing was logged.
    let ticket = parsed(&call(&daemon, "ticket_get", json!({ "id": 1 })).await);
    assert_eq!(ticket["station"], "test");
    assert_eq!(ticket["round"], 2);
    assert_eq!(activity_rows(&daemon).await, rows_before);
}

// ---- Job-scoped tokens (design 6): one token per job, only that job's task_* tools ----

/// A request to `/mcp` with a specific bearer token (the board token in the tests above, a job's token here).
fn mcp_as(token: &str, body: &Value) -> Request<axum::body::Body> {
    with_json(
        request("POST", "/mcp")
            .header(AUTHORIZATION, format!("Bearer {token}"))
            .header(ACCEPT, ACCEPT_BOTH),
        body,
    )
}

/// Calls a tool with `token` and returns its `result`.
pub(crate) async fn call_as(daemon: &Daemon, token: &str, tool: &str, arguments: Value) -> Value {
    let response = daemon
        .send(mcp_as(
            token,
            &rpc("tools/call", json!({ "name": tool, "arguments": arguments })),
        ))
        .await;

    assert_eq!(response.status(), StatusCode::OK);

    json_body(response).await["result"].clone()
}

/// A daemon with one running job, and that job's scoped token: `(daemon, job id, token)`.
async fn daemon_with_scoped_token() -> (Daemon, i64, String) {
    let daemon = Daemon::new();
    daemon.create("Ticket").await;
    walk_to(&daemon, 1, "dev").await;
    let job = parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 1 })).await);
    let id = job["id"].as_i64().unwrap();

    let claimed = daemon
        .state
        .store
        .claim_next(
            &harness_useful_kanban::squad::Harness::ALL,
            &[harness_useful_kanban_protocol::RuntimeKind::Process],
            &[],
            None,
        )
        .await
        .unwrap()
        .unwrap();

    assert_eq!(claimed.id, id);
    assert_eq!(claimed.mcp_token.len(), 64, "32 random bytes as hex");

    (daemon, id, claimed.mcp_token)
}

#[tokio::test]
async fn a_job_token_calls_only_its_own_jobs_task_tools() {
    let (daemon, id, token) = daemon_with_scoped_token().await;

    // Its own task tools work.
    let packet = parsed(&call_as(&daemon, &token, "task_get", json!({ "job": id })).await);
    assert_eq!(packet["job"]["id"], id);
    assert_eq!(packet["ticket"]["id"], 1);

    parsed(&call_as(&daemon, &token, "task_update", json!({ "job": id, "text": "halfway" })).await);

    // A second running job exists (on another role's seat); the token cannot touch it.
    daemon.create("Second ticket").await;
    walk_to(&daemon, 2, "test").await;
    let other = parsed(&call(&daemon, "job_dispatch", json!({ "ticket": 2 })).await)["id"]
        .as_i64()
        .unwrap();
    daemon
        .state
        .store
        .claim_next(
            &harness_useful_kanban::squad::Harness::ALL,
            &[harness_useful_kanban_protocol::RuntimeKind::Process],
            &[],
            None,
        )
        .await
        .unwrap()
        .unwrap();

    assert_refused(
        &call_as(&daemon, &token, "task_get", json!({ "job": other })).await,
        &format!("this token is scoped to job #{id} and cannot call `task_get` on job #{other}"),
    );
    assert_refused(
        &call_as(
            &daemon,
            &token,
            "task_done",
            json!({ "job": other, "summary": "sneaky" }),
        )
        .await,
        &format!("this token is scoped to job #{id} and cannot call `task_done` on job #{other}"),
    );

    // Every board-wide tool is refused, whatever its arguments.
    let board_wide = [
        ("board_list", json!({})),
        ("ticket_list", json!({})),
        ("ticket_get", json!({ "id": 1 })),
        ("ticket_create", json!({ "title": "no" })),
        ("ticket_move", json!({ "id": 1, "station": "test" })),
        ("ticket_spec", json!({ "id": 1, "spec": "no" })),
        ("ticket_route", json!({ "id": 1, "stations": ["dev"] })),
        ("task_answer", json!({ "ticket": 1, "answer": "no" })),
        ("secret_list", json!({})),
        ("secret_request", json!({ "name": "op://x/y/z" })),
        ("job_dispatch", json!({ "ticket": 1 })),
        ("job_list", json!({})),
        ("project_list", json!({})),
        ("job_cancel", json!({ "job": other })),
        ("activity_list", json!({})),
        ("ticket_comment", json!({ "id": 1, "body": "no" })),
    ];

    for (tool, arguments) in board_wide {
        let result = call_as(&daemon, &token, tool, arguments).await;

        assert_eq!(result["isError"], true, "{tool}");
        assert!(
            text(&result).contains(&format!("scoped to job #{id}")),
            "{tool}: {}",
            text(&result)
        );
    }

    // The board token still reaches all of them.
    parsed(&call(&daemon, "board_list", json!({})).await);
}

#[tokio::test]
async fn ticket_comment_comments_on_any_ticket_as_mcp() {
    let daemon = Daemon::new();
    daemon.create("Login form").await;

    let comment = parsed(&call(&daemon, "ticket_comment", json!({ "id": 1, "body": "  Heads up  " })).await);

    assert_eq!(comment["id"], 1);
    assert_eq!(comment["ticket_id"], 1);
    assert_eq!(comment["actor"], "mcp");
    assert_eq!(comment["job_id"], Value::Null);
    assert_eq!(comment["body"], "Heads up");

    // The REST API reads it back, and the log has the row.
    let listed = json_body(
        daemon
            .send(without_body(authed("GET", "/api/tickets/1/comments")))
            .await,
    )
    .await;
    assert_eq!(listed["items"][0], comment);

    let rows = activity_rows(&daemon).await;
    assert_eq!(rows[0]["kind"], "comment.created");
    assert_eq!(rows[0]["actor"], "mcp");
    assert_eq!(rows[0]["data"], json!({ "comment_id": 1 }));

    assert_refused(
        &call(&daemon, "ticket_comment", json!({ "id": 1, "body": "   " })).await,
        "the comment must be 1 to 20000 characters",
    );
    assert_refused(
        &call(&daemon, "ticket_comment", json!({ "id": 9, "body": "Hi" })).await,
        "ticket 9 was not found",
    );
}

#[tokio::test]
async fn task_comment_comments_on_the_jobs_ticket_as_the_job_and_only_while_it_runs() {
    let (daemon, id, token) = daemon_with_scoped_token().await;

    let comment = parsed(
        &call_as(
            &daemon,
            &token,
            "task_comment",
            json!({ "job": id, "body": "Found it" }),
        )
        .await,
    );

    assert_eq!(comment["ticket_id"], 1);
    assert_eq!(comment["actor"], format!("job#{id}"));
    assert_eq!(comment["job_id"], id);
    assert_eq!(comment["body"], "Found it");

    let rows = activity_rows(&daemon).await;
    let logged = rows.iter().find(|row| row["kind"] == "comment.created").unwrap();
    assert_eq!(logged["ticket_id"], 1);
    assert_eq!(logged["data"], json!({ "comment_id": comment["id"] }));

    // Another job's id is refused for this token.
    let other = id + 1;
    assert_refused(
        &call_as(&daemon, &token, "task_comment", json!({ "job": other, "body": "no" })).await,
        &format!("this token is scoped to job #{id} and cannot call `task_comment` on job #{other}"),
    );

    assert_refused(
        &call_as(&daemon, &token, "task_comment", json!({ "job": id, "body": "  " })).await,
        "the comment must be 1 to 20000 characters",
    );

    // The board token may comment through a running job too.
    parsed(&call(&daemon, "task_comment", json!({ "job": id, "body": "From the PM" })).await);

    // A job that is parked no longer runs: its token still opens /mcp, but the comment is refused.
    call_as(
        &daemon,
        &token,
        "task_ask",
        json!({ "job": id, "question": "Which DB?" }),
    )
    .await;
    let refused = call_as(&daemon, &token, "task_comment", json!({ "job": id, "body": "Late" })).await;
    assert_eq!(refused["isError"], true);
    assert!(text(&refused).ends_with("is parked, not running"), "{}", text(&refused));

    let listed = json_body(
        daemon
            .send(without_body(authed("GET", "/api/tickets/1/comments")))
            .await,
    )
    .await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn task_comment_stops_at_the_per_job_cap_and_keeps_the_earlier_comments() {
    let (daemon, id, token) = daemon_with_scoped_token().await;

    for number in 0..MAX_COMMENTS_PER_JOB {
        daemon
            .state
            .store
            .add_comment(Actor::Job(id), 1, Some(id), format!("Note {number}"))
            .await
            .unwrap();
    }

    let refused = call_as(
        &daemon,
        &token,
        "task_comment",
        json!({ "job": id, "body": "One more" }),
    )
    .await;
    assert_eq!(refused["isError"], true);
    assert!(
        text(&refused).ends_with(&format!("{MAX_COMMENTS_PER_JOB} comments, the most a job may")),
        "{}",
        text(&refused)
    );

    // Comments of the board's people are not counted against the job.
    parsed(&call(&daemon, "ticket_comment", json!({ "id": 1, "body": "From the PM" })).await);

    let comments = daemon.state.store.comments(1, None, 1000).await.unwrap().items;
    assert_eq!(comments[0].body, "Note 0");
    assert_eq!(comments.len() as i64, MAX_COMMENTS_PER_JOB + 1);
}

#[tokio::test]
async fn the_store_refuses_a_comment_for_a_job_that_is_not_running() {
    let (daemon, id, _token) = daemon_with_scoped_token().await;

    daemon.state.store.cancel_job(Actor::User, id).await.unwrap();

    let refused = daemon
        .state
        .store
        .add_comment(Actor::Job(id), 1, Some(id), "Late".to_owned())
        .await
        .unwrap_err();

    assert!(
        matches!(&refused, StoreError::Conflict(message) if message.ends_with("is cancelled, not running")),
        "{refused:?}"
    );
    assert!(daemon.state.store.comments(1, None, 10).await.unwrap().items.is_empty());
}

#[tokio::test]
async fn a_job_scoped_call_is_logged_as_the_job_not_as_mcp() {
    let (daemon, id, token) = daemon_with_scoped_token().await;

    call_as(
        &daemon,
        &token,
        "task_ask",
        json!({ "job": id, "question": "Which DB?" }),
    )
    .await;

    let rows = activity_rows(&daemon).await;
    let parked = rows.iter().find(|row| row["kind"] == "job.parked").unwrap();

    assert_eq!(parked["actor"], format!("job#{id}"));
}

#[tokio::test]
async fn a_job_token_dies_with_its_job_and_never_opens_the_rest_api_or_the_runner_socket() {
    let (daemon, id, token) = daemon_with_scoped_token().await;
    let store = &daemon.state.store;

    // While the job runs, the token works on /mcp and the store knows it.
    let response = daemon
        .send(mcp_as(
            &token,
            &rpc("tools/call", json!({ "name": "task_get", "arguments": { "job": id } })),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(store.job_token_job(&token).await.unwrap(), Some(id));

    // It never opens the REST API or the runner socket, which take the board token only.
    let response = daemon
        .send(without_body(
            request("GET", "/api/tickets").header(AUTHORIZATION, format!("Bearer {token}")),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = daemon
        .send(without_body(
            request("GET", "/runner").header(AUTHORIZATION, format!("Bearer {token}")),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // An unknown token opens nothing.
    let response = daemon
        .send(mcp_as(
            &"0".repeat(64),
            &rpc("tools/call", json!({ "name": "board_list", "arguments": {} })),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(store.job_token_job(&"0".repeat(64)).await.unwrap(), None);

    // When the job ends, its token stops working — no cleanup, the lookup joins on the job's state.
    store
        .finish_job(
            id,
            harness_useful_kanban::store::JobOutcome::Done {
                summary: "done".to_owned(),
                head: "abc123".to_owned(),
                usage: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(store.job_token_job(&token).await.unwrap(), None);

    let response = daemon
        .send(mcp_as(
            &token,
            &rpc("tools/call", json!({ "name": "task_get", "arguments": { "job": id } })),
        ))
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

/// A PNG signature and two more bytes: base64 is `iVBORw0KGgoAAA==`.
const TINY_PNG: [u8; 10] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0];

/// Stores `bytes` as an attachment and returns its id.
async fn attach(daemon: &Daemon, content_type: &str, bytes: &[u8]) -> i64 {
    daemon
        .state
        .store
        .add_attachment(content_type.to_owned(), bytes.to_vec())
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn ticket_get_tells_agents_how_to_read_the_images_in_a_description() {
    let daemon = Daemon::new();

    let reply = send(&daemon, "tools/list", json!({})).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    let ticket_get = tools.iter().find(|tool| tool["name"] == "ticket_get").unwrap();

    let description = ticket_get["description"].as_str().unwrap();
    assert!(description.contains("![…](/api/attachments/<id>)"), "{description}");
    assert!(description.contains("ticket_attachment"), "{description}");
}

#[tokio::test]
async fn ticket_attachment_returns_an_image_the_ticket_links() {
    let daemon = Daemon::new();
    let id = attach(&daemon, "image/png", &TINY_PNG).await;
    let other = attach(&daemon, "image/png", &TINY_PNG).await;

    parsed(
        &call(
            &daemon,
            "ticket_create",
            json!({ "title": "Layout", "description": format!("Looks off: ![shot](/api/attachments/{id})") }),
        )
        .await,
    );

    let result = call(&daemon, "ticket_attachment", json!({ "ticket": 1, "attachment": id })).await;

    assert_eq!(result["isError"], false, "{result}");
    assert_eq!(result["content"].as_array().unwrap().len(), 2);
    assert_eq!(result["content"][0]["type"], "image");
    assert_eq!(result["content"][0]["mimeType"], "image/png");
    assert_eq!(result["content"][0]["data"], "iVBORw0KGgoAAA==");
    assert_eq!(result["content"][1]["type"], "text");
    assert_eq!(
        result["content"][1]["text"],
        format!("attachment {id} (image/png, 10 bytes)")
    );

    // An image the ticket does not link stays unread, though it exists.
    assert_refused(
        &call(
            &daemon,
            "ticket_attachment",
            json!({ "ticket": 1, "attachment": other }),
        )
        .await,
        &format!("ticket 1 does not link attachment {other}"),
    );
}

#[tokio::test]
async fn ticket_attachment_refuses_what_the_ticket_does_not_link() {
    let daemon = Daemon::new();

    // Ids 1 to 12, so that 1 is a prefix of 12.
    for _ in 0..12 {
        attach(&daemon, "image/gif", b"GIF89a").await;
    }

    daemon.create("No images").await;
    parsed(
        &call(
            &daemon,
            "ticket_create",
            json!({ "title": "Twelve", "description": "![x](/api/attachments/12) and /api/attachments/123" }),
        )
        .await,
    );

    // The ticket without a link, a missing ticket, and an id that only starts like a linked one.
    assert_refused(
        &call(&daemon, "ticket_attachment", json!({ "ticket": 1, "attachment": 12 })).await,
        "ticket 1 does not link attachment 12",
    );
    assert_refused(
        &call(&daemon, "ticket_attachment", json!({ "ticket": 9, "attachment": 12 })).await,
        "ticket 9 was not found",
    );
    assert_refused(
        &call(&daemon, "ticket_attachment", json!({ "ticket": 2, "attachment": 1 })).await,
        "ticket 2 does not link attachment 1",
    );

    // The linked one is read, and a linked id that no longer exists is said so.
    let found = call(&daemon, "ticket_attachment", json!({ "ticket": 2, "attachment": 12 })).await;
    assert_eq!(found["content"][0]["mimeType"], "image/gif", "{found}");

    assert_refused(
        &call(&daemon, "ticket_attachment", json!({ "ticket": 2, "attachment": 123 })).await,
        "attachment 123 was not found",
    );
}

#[tokio::test]
async fn ticket_attachment_also_reads_a_link_in_the_spec_or_the_acceptance_criteria() {
    let daemon = Daemon::new();
    let spec_image = attach(&daemon, "image/png", &TINY_PNG).await;
    let acceptance_image = attach(&daemon, "image/jpeg", &[0xFF, 0xD8, 0xFF]).await;

    daemon.create("Ticket").await;
    parsed(
        &call(
            &daemon,
            "ticket_spec",
            json!({
                "id": 1,
                "spec": format!("Match ![mock](/api/attachments/{spec_image})"),
                "acceptance": format!("Looks like ![done](/api/attachments/{acceptance_image})"),
            }),
        )
        .await,
    );

    let spec = call(
        &daemon,
        "ticket_attachment",
        json!({ "ticket": 1, "attachment": spec_image }),
    )
    .await;
    assert_eq!(spec["content"][0]["mimeType"], "image/png", "{spec}");

    let acceptance = call(
        &daemon,
        "ticket_attachment",
        json!({ "ticket": 1, "attachment": acceptance_image }),
    )
    .await;
    assert_eq!(acceptance["content"][0]["mimeType"], "image/jpeg", "{acceptance}");
    assert_eq!(acceptance["content"][0]["data"], "/9j/");
}

#[tokio::test]
async fn a_job_token_reads_the_images_of_its_own_ticket_only() {
    let (daemon, _, token) = daemon_with_scoped_token().await;
    let id = attach(&daemon, "image/png", &TINY_PNG).await;
    let link = format!("![shot](/api/attachments/{id})");

    parsed(&call(&daemon, "ticket_spec", json!({ "id": 1, "spec": link })).await);
    parsed(
        &call(
            &daemon,
            "ticket_create",
            json!({ "title": "Another", "description": link }),
        )
        .await,
    );

    let own = call_as(
        &daemon,
        &token,
        "ticket_attachment",
        json!({ "ticket": 1, "attachment": id }),
    )
    .await;
    assert_eq!(own["content"][0]["mimeType"], "image/png", "{own}");

    let foreign = call_as(
        &daemon,
        &token,
        "ticket_attachment",
        json!({ "ticket": 2, "attachment": id }),
    )
    .await;
    assert_eq!(foreign["isError"], true, "{foreign}");
    assert!(text(&foreign).contains("scoped to job #"), "{}", text(&foreign));
}

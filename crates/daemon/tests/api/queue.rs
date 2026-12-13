//! Why a queued job waits: `GET /api/queue`, the `waiting` of queued jobs, and what a runner's arrival, its
//! `capabilities` message and its departure do to it. Driven through a real listener and a WebSocket client.

use std::net::SocketAddr;
use std::time::Duration;

use harness_useful_kanban::project::Project;
use harness_useful_kanban::squad::{Harness, RoleConfig, Squad};
use harness_useful_kanban_protocol::Runtime;
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::events::{self, Reader};
use crate::runner::{Client, WAIT, connect, dispatch, hello, is_quiet, next, send, ticket_at};
use crate::support::{Daemon, authed, json_body, without_body};

fn project() -> Project {
    Project {
        repo: Some("/work/app".into()),
        base_ref: "main".to_owned(),
        ..Project::default()
    }
}

/// A daemon whose developer is `backend`.
fn daemon(backend: RoleConfig) -> Daemon {
    daemon_with(backend, |state| state)
}

fn daemon_with(
    backend: RoleConfig,
    tweak: impl FnOnce(harness_useful_kanban::AppState) -> harness_useful_kanban::AppState,
) -> Daemon {
    Daemon::configured(
        Squad {
            backend,
            ..Squad::default()
        },
        |state| tweak(state.with_project(project())),
    )
}

fn docker_developer(seats: u32) -> RoleConfig {
    RoleConfig {
        runtime: Runtime::Docker {
            image: "rust:1".to_owned(),
        },
        seats,
        ..RoleConfig::default()
    }
}

/// What a runner offers, as `hello` and `capabilities` carry it.
fn offer(clis: &[&str], runtimes: &[&str], labels: &[&str], slots: u32) -> Value {
    json!({
        "clis": clis.iter().map(|name| json!({ "name": name, "version": "1", "logged_in": true })).collect::<Vec<_>>(),
        "labels": labels,
        "slots": slots,
        "runtimes": runtimes
    })
}

fn capabilities(offer: Value) -> Value {
    json!({ "type": "capabilities", "capabilities": offer })
}

/// A welcomed runner that offers `offer`.
async fn join(addr: SocketAddr, offer: Value) -> Client {
    let mut client = connect(addr).await;
    let mut message = hello(1, &["claude"], &["process"]);
    message["capabilities"] = offer;
    send(&mut client, &message).await;

    assert_eq!(next(&mut client).await.unwrap()["type"], "welcome");

    client
}

async fn get(daemon: &Daemon, uri: &str) -> Value {
    json_body(daemon.send(without_body(authed("GET", uri))).await).await
}

/// The reason `GET /api/queue` gives for the job, when it is queued.
async fn reason(daemon: &Daemon, job_id: i64) -> Option<Value> {
    get(daemon, "/api/queue").await["waiting"]
        .as_array()
        .unwrap()
        .iter()
        .find(|waiting| waiting["job_id"] == job_id)
        .map(|waiting| waiting["reason"].clone())
}

/// Waits until the queue says the job waits for `kind`; the runner's row is written just after its welcome, so a
/// reason can lag behind the connection a little.
async fn until_reason(daemon: &Daemon, job_id: i64, kind: &str) -> Value {
    let found = timeout(WAIT, async {
        loop {
            if let Some(reason) = reason(daemon, job_id).await
                && reason["kind"] == kind
            {
                return reason;
            }

            sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    found.unwrap_or_else(|_| panic!("job {job_id} did not wait for {kind}"))
}

#[tokio::test]
async fn a_job_waits_for_a_runner_when_none_is_connected() {
    let daemon = daemon(RoleConfig::default());
    let job = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;

    let reason = reason(&daemon, job.id).await.unwrap();
    assert_eq!(reason["kind"], "no_runner");
    assert!(reason["message"].as_str().is_some_and(|message| !message.is_empty()));

    // The job says the same wherever it is read, with the ticket it belongs to in the queue.
    let queue = get(&daemon, "/api/queue").await;
    assert_eq!(queue["waiting"][0]["job_id"], job.id);
    assert_eq!(queue["waiting"][0]["ticket_id"], job.ticket_id);

    let one = get(&daemon, &format!("/api/jobs/{}", job.id)).await;
    assert_eq!(one["waiting"], reason);

    let page = get(&daemon, "/api/jobs").await;
    assert_eq!(page["items"][0]["waiting"], reason);
}

#[tokio::test]
async fn a_job_that_is_not_queued_does_not_wait() {
    let daemon = daemon(RoleConfig::default());
    let addr = daemon.listen().await;
    let mut client = join(addr, offer(&["claude"], &["process"], &[], 1)).await;
    let job = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;

    assert_eq!(next(&mut client).await.unwrap()["type"], "start");

    let running = get(&daemon, &format!("/api/jobs/{}", job.id)).await;
    assert_eq!(running["state"], "running");
    assert!(running.get("waiting").is_none(), "{running}");
    assert!(reason(&daemon, job.id).await.is_none());
}

#[tokio::test]
async fn a_job_waits_for_a_harness_that_no_connected_runner_offers() {
    let daemon = daemon(RoleConfig {
        harness: Harness::Codex,
        ..RoleConfig::default()
    });
    let _client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;
    let job = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;

    let reason = until_reason(&daemon, job.id, "no_harness").await;

    assert_eq!(reason["harness"], "codex");
}

#[tokio::test]
async fn a_runner_that_starts_offering_the_runtime_is_given_the_job_that_waited_for_it() {
    let daemon = daemon(docker_developer(1));
    let mut client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;
    let job = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;

    let reason = until_reason(&daemon, job.id, "no_runtime").await;
    assert_eq!(reason["runtime"], "docker");
    assert!(
        is_quiet(&mut client).await,
        "nothing is started that the runner cannot run"
    );

    send(
        &mut client,
        &capabilities(offer(&["claude"], &["process", "docker"], &[], 1)),
    )
    .await;

    let start = next(&mut client).await.unwrap();
    assert_eq!(start["type"], "start");
    assert_eq!(start["job_id"], job.id);
    assert_eq!(start["runtime"]["kind"], "docker");
    assert!(self::reason(&daemon, job.id).await.is_none());
}

#[tokio::test]
async fn a_job_waits_for_labels_that_no_connected_runner_with_its_harness_and_runtime_has() {
    let daemon = daemon(RoleConfig {
        requires: vec!["gpu".to_owned()],
        ..RoleConfig::default()
    });
    let mut client = join(daemon.listen().await, offer(&["claude"], &["process"], &["lan"], 1)).await;
    let job = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;

    let reason = until_reason(&daemon, job.id, "no_labels").await;
    assert_eq!(reason["labels"], json!(["gpu"]));

    send(
        &mut client,
        &capabilities(offer(&["claude"], &["process"], &["lan", "gpu"], 1)),
    )
    .await;

    assert_eq!(next(&mut client).await.unwrap()["job_id"], job.id);
}

#[tokio::test]
async fn a_job_waits_for_a_seat_when_every_seat_of_its_role_is_busy() {
    let daemon = daemon(RoleConfig::default());
    let mut client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 2)).await;
    let first = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    assert_eq!(next(&mut client).await.unwrap()["job_id"], first.id);

    let second = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;

    let reason = until_reason(&daemon, second.id, "seats_busy").await;
    assert_eq!(reason["role"], "backend");
    assert_eq!(reason["seats"], 1);
}

#[tokio::test]
async fn a_job_waits_for_a_slot_when_every_runner_that_fits_runs_as_many_jobs_as_it_may() {
    let daemon = daemon(RoleConfig {
        seats: 2,
        ..RoleConfig::default()
    });
    let mut client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;
    let first = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    assert_eq!(next(&mut client).await.unwrap()["job_id"], first.id);

    let second = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;

    // The runner's row says it is busy a moment after the start.
    until_reason(&daemon, second.id, "slots_full").await;
}

#[tokio::test]
async fn a_job_waits_for_a_runner_again_when_the_only_one_disconnects() {
    let daemon = daemon(docker_developer(1));
    let client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;
    let job = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    until_reason(&daemon, job.id, "no_runtime").await;

    drop(client);

    until_reason(&daemon, job.id, "no_runner").await;
}

#[tokio::test]
async fn a_runner_that_stopped_being_seen_no_longer_counts_as_connected() {
    // No heartbeat within the staleness limit: the row is left as a crashed daemon would leave it.
    let daemon = daemon_with(docker_developer(1), |mut state| {
        state.runner_heartbeat = Duration::from_secs(60);
        state.runner_stale = Duration::from_millis(300);

        state
    });
    let _client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;
    let job = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    until_reason(&daemon, job.id, "no_runtime").await;

    until_reason(&daemon, job.id, "no_runner").await;
}

#[tokio::test]
async fn a_runner_that_keeps_its_heartbeat_stays_connected_past_the_staleness_limit() {
    let daemon = daemon_with(docker_developer(1), |mut state| {
        state.runner_heartbeat = Duration::from_millis(50);
        state.runner_stale = Duration::from_millis(400);

        state
    });
    let _client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;
    let job = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    until_reason(&daemon, job.id, "no_runtime").await;

    sleep(Duration::from_millis(900)).await;

    assert_eq!(reason(&daemon, job.id).await.unwrap()["kind"], "no_runtime");
}

#[tokio::test]
async fn a_runner_whose_row_was_pruned_is_stored_again_on_its_next_heartbeat() {
    let daemon = daemon_with(docker_developer(1), |mut state| {
        state.runner_heartbeat = Duration::from_millis(50);

        state
    });
    let _client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;
    let job = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    until_reason(&daemon, job.id, "no_runtime").await;

    // As if a stall had let the presence task prune it while the connection stayed open.
    for row in daemon.state.store.live_runners(0).await.unwrap() {
        daemon.state.store.remove_runner(&row.id).await.unwrap();
    }
    assert_eq!(reason(&daemon, job.id).await.unwrap()["kind"], "no_runner");

    until_reason(&daemon, job.id, "no_runtime").await;
}

#[tokio::test]
async fn the_board_hears_when_a_runner_connects_and_when_it_leaves() {
    let daemon = daemon(RoleConfig::default());
    let mut stream = events::connect(&daemon, "/api/events").await;

    let client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;
    let connected = runners_changed(&mut stream).await;
    assert!(connected.id.is_none(), "it never moves the client's cursor");
    assert_eq!(connected.data, json!({}));

    drop(client);

    runners_changed(&mut stream).await;
}

#[tokio::test]
async fn the_board_hears_when_a_runner_changes_what_it_offers() {
    let daemon = daemon(RoleConfig::default());
    let mut client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;
    let mut stream = events::connect(&daemon, "/api/events").await;

    send(
        &mut client,
        &capabilities(offer(&["claude", "codex"], &["process"], &[], 1)),
    )
    .await;

    runners_changed(&mut stream).await;
}

#[tokio::test]
async fn the_board_hears_when_a_runner_nobody_touches_expires() {
    let daemon = daemon_with(RoleConfig::default(), |mut state| {
        state.runner_heartbeat = Duration::from_millis(50);
        state.runner_stale = Duration::from_millis(300);

        state
    });
    let offered = harness_useful_kanban::store::RunnerOffer {
        harnesses: vec![Harness::Claude],
        runtimes: vec![harness_useful_kanban_protocol::RuntimeKind::Process],
        labels: Vec::new(),
        slots: 1,
    };

    // A runner another daemon registered and then crashed without removing.
    daemon
        .state
        .store
        .register_runner("another-daemon", None, "0.0.0-test", &offered)
        .await
        .unwrap();
    let presence = harness_useful_kanban::presence::spawn_presence(daemon.state.clone());
    let mut stream = events::connect(&daemon, "/api/events").await;

    runners_changed(&mut stream).await;

    let rows = daemon.state.store.live_runners(0).await.unwrap();
    assert!(
        rows.iter().all(|row| row.id != "another-daemon"),
        "the presence task pruned the row"
    );

    presence.abort();
}

/// Waits for the next `runners.changed`.
async fn runners_changed(stream: &mut Reader) -> events::Sent {
    let sent = stream.next().await.expect("the stream ended");

    assert_eq!(sent.event, "runners.changed");

    sent
}

#[tokio::test]
async fn a_runtime_the_daemon_does_not_know_is_left_out_of_a_capabilities_message() {
    let daemon = daemon(docker_developer(1));
    let mut client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;
    let job = dispatch(&daemon, ticket_at(&daemon, "dev").await).await;
    until_reason(&daemon, job.id, "no_runtime").await;

    // Only a runtime from the future: the message is kept without it, and the connection stays.
    send(&mut client, &capabilities(offer(&["claude"], &["wasm"], &[], 1))).await;
    assert!(is_quiet(&mut client).await);

    send(
        &mut client,
        &capabilities(offer(&["claude"], &["wasm", "docker"], &[], 1)),
    )
    .await;

    assert_eq!(next(&mut client).await.unwrap()["job_id"], job.id);
}

#[tokio::test]
async fn a_capabilities_message_with_a_broken_shape_ends_the_connection() {
    let daemon = daemon(RoleConfig::default());
    let mut client = join(daemon.listen().await, offer(&["claude"], &["process"], &[], 1)).await;

    send(
        &mut client,
        &json!({ "type": "capabilities", "capabilities": { "slots": "many" } }),
    )
    .await;

    assert!(next(&mut client).await.is_none());
}

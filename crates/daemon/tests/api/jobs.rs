//! Jobs and the squad: dispatch, read, list, cancel, what a move does to an open job, the seats, and the card badge.

use axum::http::StatusCode;
use axum::http::header::LOCATION;
use harness_useful_kanban::model::Job;
use harness_useful_kanban::squad::{Harness, RoleConfig, Squad};
use harness_useful_kanban::store::{Actor, JobOutcome, Store};
use harness_useful_kanban_protocol::{Effort, Runtime, RuntimeKind};
use serde_json::{Value, json};
use tokio::time::{Duration, sleep, timeout};

use crate::support::{Daemon, authed, json_body, with_json, without_body};

/// A daemon whose developer runs `codex` with the model `gpt-5`.
fn daemon_with_codex_backend() -> Daemon {
    Daemon::with_squad(Squad {
        backend: RoleConfig {
            harness: Harness::Codex,
            model: Some("gpt-5".to_owned()),
            seats: 1,
            ..RoleConfig::default()
        },
        ..Squad::default()
    })
}

/// What a runner that offers every harness and plain processes takes.
async fn claim(store: &Store) -> Option<Job> {
    store
        .claim_next(&Harness::ALL, &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .map(|claimed| claimed.job)
}

async fn get(daemon: &Daemon, uri: &str) -> (StatusCode, Value) {
    let response = daemon.send(without_body(authed("GET", uri))).await;
    let status = response.status();

    (status, json_body(response).await)
}

async fn post(daemon: &Daemon, uri: &str, body: &Value) -> (StatusCode, Value) {
    let response = daemon.send(with_json(authed("POST", uri), body)).await;
    let status = response.status();

    (status, json_body(response).await)
}

async fn move_to(daemon: &Daemon, ticket: i64, station: &str) {
    let (status, _) = post(
        daemon,
        &format!("/api/tickets/{ticket}/move"),
        &json!({ "station": station }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

/// A new ticket (the next id) moved to `station`.
async fn ticket_at(daemon: &Daemon, station: &str) -> i64 {
    let id = daemon.create("A ticket").await["id"].as_i64().unwrap();
    move_to(daemon, id, station).await;

    id
}

async fn dispatch(daemon: &Daemon, ticket: i64) -> Value {
    let (status, job) = post(daemon, "/api/jobs", &json!({ "ticket": ticket })).await;
    assert_eq!(status, StatusCode::CREATED, "{job}");

    job
}

async fn kinds(daemon: &Daemon, ticket: i64) -> Vec<String> {
    let (_, page) = get(daemon, &format!("/api/tickets/{ticket}/activity")).await;

    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .map(|row| row["kind"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn dispatch_queues_a_job_with_the_harness_and_model_of_its_role() {
    let daemon = daemon_with_codex_backend();
    let ticket = ticket_at(&daemon, "dev").await;
    let mut live = daemon.state.store.subscribe();

    let response = daemon
        .send(with_json(authed("POST", "/api/jobs"), &json!({ "ticket": ticket })))
        .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()[LOCATION], "/api/jobs/1");

    let job = json_body(response).await;
    assert_eq!(job["id"], 1);
    assert_eq!(job["key"], "#1/dev/r1");
    assert_eq!(job["ticket_id"], 1);
    assert_eq!(job["station"], "dev");
    assert_eq!(job["role"], "backend");
    assert_eq!(job["round"], 0);
    assert_eq!(job["attempt"], 1);
    assert_eq!(job["seat"], Value::Null);
    assert_eq!(job["harness"], "codex");
    assert_eq!(job["model"], "gpt-5");
    assert_eq!(job["state"], "queued");
    assert_eq!(job["result"], Value::Null);
    assert_eq!(job["started_at"], Value::Null);
    assert_eq!(job["finished_at"], Value::Null);
    assert!(job["created_at"].as_str().unwrap().ends_with('Z'));
    assert!(job["updated_at"].as_str().unwrap().ends_with('Z'));

    // One row, on the hub with the ticket and its badge.
    let event = timeout(Duration::from_secs(5), live.recv()).await.unwrap().unwrap();
    assert_eq!(event.activity.kind, "job.queued");
    assert_eq!(event.activity.actor, "user");
    assert_eq!(event.activity.station.as_deref(), Some("dev"));
    assert_eq!(event.activity.round, Some(0));
    assert_eq!(
        serde_json::to_value(&event.activity.data).unwrap(),
        json!({ "job": job })
    );
    assert_eq!(
        serde_json::to_value(&event.ticket).unwrap()["job"],
        json!({ "id": 1, "key": "#1/dev/r1", "role": "backend", "seat": null, "state": "queued" })
    );
    assert!(live.try_recv().is_err(), "dispatch logs exactly one row");

    // Read back, a queued job also says why it waits; the dispatch response and the log row do not.
    let (status, mut read) = get(&daemon, "/api/jobs/1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read["waiting"]["kind"], "no_runner");
    read.as_object_mut().unwrap().remove("waiting");
    assert_eq!(read, job);

    // A role the squad does not mention gets the defaults.
    let designer = ticket_at(&daemon, "design").await;
    let other = dispatch(&daemon, designer).await;
    assert_eq!(other["harness"], "claude");
    assert_eq!(other["model"], Value::Null);
}

#[tokio::test]
async fn a_job_key_counts_the_ticket_round_from_one() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;

    // A rework bounce (test -> dev) raises the ticket's round.
    move_to(&daemon, ticket, "test").await;
    move_to(&daemon, ticket, "dev").await;

    let job = dispatch(&daemon, ticket).await;

    assert_eq!(job["key"], "#1/dev/r2");
    assert_eq!(job["round"], 1);
}

#[tokio::test]
async fn a_missing_ticket_a_station_without_a_role_and_an_open_job_are_refused() {
    let daemon = Daemon::new();

    let (status, body) = post(&daemon, "/api/jobs", &json!({ "ticket": 99 })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "not_found");

    let backlog = daemon.create("Backlog").await["id"].as_i64().unwrap();
    // `merge` is the forge's approval and refuses a ticket with nothing to merge (see forge.rs); the other
    // role-less stations take the move and refuse the dispatch.
    for station in ["backlog", "awaiting_approval", "done"] {
        move_to(&daemon, backlog, station).await;

        let (status, body) = post(&daemon, "/api/jobs", &json!({ "ticket": backlog })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{station}");
        assert_eq!(body["error"], "conflict");
    }

    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;

    let (status, body) = post(&daemon, "/api/jobs", &json!({ "ticket": ticket })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "conflict");
    assert!(body["message"].as_str().unwrap().contains("#2/dev/r1"));

    let (status, _) = post(&daemon, "/api/jobs", &json!({ "ticket": "twelve" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (_, jobs) = get(&daemon, "/api/jobs").await;
    assert_eq!(
        jobs["items"].as_array().unwrap().len(),
        1,
        "the refused calls queued nothing"
    );
}

#[tokio::test]
async fn two_concurrent_dispatches_on_one_ticket_yield_one_201_and_one_409() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    let mut live = daemon.state.store.subscribe();

    // Fired together; the store serializes them on its connection, so exactly one queues and the other is a 409.
    let body = json!({ "ticket": ticket });
    let (first, second) = tokio::join!(post(&daemon, "/api/jobs", &body), post(&daemon, "/api/jobs", &body),);

    let mut statuses = [first.0, second.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::CREATED, StatusCode::CONFLICT]);

    let conflict = if first.0 == StatusCode::CONFLICT {
        first.1
    } else {
        second.1
    };
    assert!(
        conflict["message"]
            .as_str()
            .unwrap()
            .contains("already has the open job #1/dev/r1"),
        "{conflict}"
    );

    let (_, jobs) = get(&daemon, "/api/jobs").await;
    assert_eq!(jobs["items"].as_array().unwrap().len(), 1, "exactly one job was queued");
    assert_eq!(
        kinds(&daemon, ticket).await,
        ["ticket.created", "ticket.moved", "job.queued"]
    );

    // The hub saw the one job.queued row and nothing else.
    let event = timeout(Duration::from_secs(5), live.recv()).await.unwrap().unwrap();
    assert_eq!(event.activity.kind, "job.queued");
    assert!(live.try_recv().is_err());
}

#[tokio::test]
async fn a_refused_move_rolls_back_the_cancel_of_the_open_job() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;

    // Bounce test -> dev twice to reach the cap (round r3, stored 2).
    move_to(&daemon, ticket, "test").await;
    move_to(&daemon, ticket, "dev").await;
    move_to(&daemon, ticket, "test").await;
    move_to(&daemon, ticket, "dev").await;

    // A running job at test; moving back to dev past the cap is refused.
    dispatch(&daemon, ticket).await;
    move_to(&daemon, ticket, "test").await;
    let job2 = dispatch(&daemon, ticket).await["id"].as_i64().unwrap();
    claim(&daemon.state.store).await.unwrap();
    assert_eq!(get(&daemon, &format!("/api/jobs/{job2}")).await.1["state"], "running");

    let rows_before = kinds(&daemon, ticket).await;
    let (status, body) = post(
        &daemon,
        &format!("/api/tickets/{ticket}/move"),
        &json!({ "station": "dev" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        body["message"].as_str().unwrap().contains("round 3 of at most 3"),
        "{body}"
    );

    // The whole move rolled back: the open job is still running on its seat, nothing was logged, the ticket did not move.
    let job = get(&daemon, &format!("/api/jobs/{job2}")).await.1;
    assert_eq!(job["state"], "running");
    assert_eq!(job["seat"], "tester-1");
    assert_eq!(kinds(&daemon, ticket).await, rows_before);

    let fetched = get(&daemon, &format!("/api/tickets/{ticket}")).await.1;
    assert_eq!(fetched["station"], "test");
    assert_eq!(fetched["round"], 2);
}

#[tokio::test]
async fn the_database_allows_one_open_job_per_ticket() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;

    let conn = rusqlite::Connection::open(daemon.dir.path().join("kanban.sqlite3")).unwrap();
    let second = conn.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, state, created_at, updated_at)
         VALUES (1, 'dev', 'developer', 0, 2, 'claude', 'queued', 1, 1)",
        [],
    );

    assert!(second.is_err());
}

#[tokio::test]
async fn an_unknown_job_is_a_404() {
    let daemon = Daemon::new();

    for uri in ["/api/jobs/9", "/api/jobs/nope"] {
        let (status, body) = get(&daemon, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(body["error"], "not_found");
    }

    let (status, _) = post(&daemon, "/api/jobs/9/cancel", &json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn jobs_page_newest_first_and_filter_by_ticket_and_state() {
    let daemon = Daemon::new();
    let first = ticket_at(&daemon, "dev").await;
    let second = ticket_at(&daemon, "test").await;
    dispatch(&daemon, first).await;
    dispatch(&daemon, second).await;
    post(&daemon, "/api/jobs/1/cancel", &json!({})).await;
    dispatch(&daemon, first).await;

    let ids = |page: &Value| -> Vec<i64> {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|job| job["id"].as_i64().unwrap())
            .collect()
    };

    let (_, all) = get(&daemon, "/api/jobs").await;
    assert_eq!(ids(&all), [3, 2, 1]);
    assert_eq!(all["next_before"], Value::Null);

    let (_, page) = get(&daemon, "/api/jobs?limit=2").await;
    assert_eq!(ids(&page), [3, 2]);
    assert_eq!(page["next_before"], 2);

    let (_, rest) = get(&daemon, "/api/jobs?limit=2&before=2").await;
    assert_eq!(ids(&rest), [1]);
    assert_eq!(rest["next_before"], Value::Null);

    let (_, of_first) = get(&daemon, &format!("/api/jobs?ticket={first}")).await;
    assert_eq!(ids(&of_first), [3, 1]);
    assert_eq!(of_first["items"][0]["key"], "#1/dev/r1.2");

    let (_, cancelled) = get(&daemon, "/api/jobs?state=cancelled").await;
    assert_eq!(ids(&cancelled), [1]);

    let (_, queued) = get(&daemon, &format!("/api/jobs?state=queued&ticket={second}")).await;
    assert_eq!(ids(&queued), [2]);

    let (status, body) = get(&daemon, "/api/jobs?state=sleeping").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_request");

    assert_eq!(get(&daemon, "/api/jobs?limit=0").await.0, StatusCode::BAD_REQUEST);
    let (_, capped) = get(&daemon, "/api/jobs?limit=1000").await;
    assert_eq!(ids(&capped).len(), 3);
}

#[tokio::test]
async fn cancelling_frees_the_ticket_and_a_new_dispatch_is_the_next_attempt() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;

    let (status, cancelled) = post(&daemon, "/api/jobs/1/cancel", &json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["state"], "cancelled");
    assert!(cancelled["finished_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(kinds(&daemon, ticket).await.last().unwrap(), "job.cancelled");

    let rows_before = kinds(&daemon, ticket).await;

    // Cancelling again changes nothing and logs nothing.
    let (status, again) = post(&daemon, "/api/jobs/1/cancel", &json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again, cancelled);
    assert_eq!(kinds(&daemon, ticket).await, rows_before);

    let retry = dispatch(&daemon, ticket).await;
    assert_eq!(retry["id"], 2);
    assert_eq!(retry["attempt"], 2);
    assert_eq!(retry["key"], "#1/dev/r1.2");

    post(&daemon, "/api/jobs/2/cancel", &json!({})).await;
    assert_eq!(dispatch(&daemon, ticket).await["key"], "#1/dev/r1.3");
}

#[tokio::test]
async fn a_finished_job_cannot_be_cancelled() {
    let daemon = Daemon::new();
    let store = &daemon.state.store;
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;
    claim(store).await.unwrap();
    store
        .finish_job(
            1,
            JobOutcome::Done {
                summary: "Shipped".to_owned(),
                head: "abc123".to_owned(),
                usage: None,
            },
        )
        .await
        .unwrap();
    let rows_before = kinds(&daemon, ticket).await;

    let (status, body) = post(&daemon, "/api/jobs/1/cancel", &json!({})).await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "conflict");
    assert_eq!(kinds(&daemon, ticket).await, rows_before);

    // A failed job is just as final.
    dispatch(&daemon, ticket).await;
    claim(store).await.unwrap();
    store
        .finish_job(
            2,
            JobOutcome::Failed {
                message: "Crashed".to_owned(),
            },
        )
        .await
        .unwrap();

    assert_eq!(
        post(&daemon, "/api/jobs/2/cancel", &json!({})).await.0,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn cancelling_a_running_job_frees_its_seat() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;
    claim(&daemon.state.store).await.unwrap();

    let (_, squad) = get(&daemon, "/api/squad").await;
    assert_eq!(squad["roles"][4]["seats"][0]["job"]["id"], 1);

    let (status, cancelled) = post(&daemon, "/api/jobs/1/cancel", &json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["state"], "cancelled");

    let (_, squad) = get(&daemon, "/api/squad").await;
    assert_eq!(squad["roles"][4]["seats"][0]["job"], Value::Null);
}

#[tokio::test]
async fn moving_a_ticket_cancels_its_open_job_first() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;
    let mut live = daemon.state.store.subscribe();

    let (status, moved) = post(&daemon, "/api/tickets/1/move", &json!({ "station": "test" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(moved["station"], "test");
    assert_eq!(moved["job"], Value::Null);

    let (_, page) = get(&daemon, &format!("/api/tickets/{ticket}/activity?limit=2")).await;
    let rows = page["items"].as_array().unwrap();
    assert_eq!(rows[0]["kind"], "ticket.moved");
    assert_eq!(rows[1]["kind"], "job.cancelled");
    assert_eq!(rows[1]["actor"], "user");
    assert_eq!(rows[1]["station"], "dev");
    assert_eq!(rows[1]["data"]["job"]["state"], "cancelled");
    assert!(rows[1]["id"].as_i64() < rows[0]["id"].as_i64());

    // The hub saw the same two rows in the same order.
    let first = live.recv().await.unwrap();
    let second = live.recv().await.unwrap();
    assert_eq!(first.activity.kind, "job.cancelled");
    assert_eq!(second.activity.kind, "ticket.moved");
    assert!(live.try_recv().is_err());

    let (_, job) = get(&daemon, "/api/jobs/1").await;
    assert_eq!(job["state"], "cancelled");
}

#[tokio::test]
async fn moving_to_the_current_station_keeps_the_job() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;
    let rows_before = kinds(&daemon, ticket).await;

    move_to(&daemon, ticket, "dev").await;

    assert_eq!(get(&daemon, "/api/jobs/1").await.1["state"], "queued");
    assert_eq!(kinds(&daemon, ticket).await, rows_before);
}

#[tokio::test]
async fn a_finished_job_does_not_block_a_move_and_logs_no_cancel() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;
    claim(&daemon.state.store).await.unwrap();
    daemon
        .state
        .store
        .finish_job(
            1,
            JobOutcome::Done {
                summary: "Done".to_owned(),
                head: "abc123".to_owned(),
                usage: None,
            },
        )
        .await
        .unwrap();

    move_to(&daemon, ticket, "test").await;

    assert_eq!(
        kinds(&daemon, ticket).await,
        [
            "ticket.created",
            "ticket.moved",
            "job.queued",
            "job.started",
            "comment.created",
            "job.done",
            "ticket.moved"
        ]
    );
    assert_eq!(get(&daemon, "/api/jobs/1").await.1["state"], "done");
}

#[tokio::test]
async fn the_cards_carry_the_badge_of_the_newest_job_at_their_station() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    let plain = daemon.create("No job").await["id"].as_i64().unwrap();
    dispatch(&daemon, ticket).await;
    let badge = json!({ "id": 1, "key": "#1/dev/r1", "role": "backend", "seat": null, "state": "queued" });

    let (_, board) = get(&daemon, "/api/board").await;
    let dev = &board["stations"][3]["tickets"];
    assert_eq!(dev[0]["job"], badge);
    assert_eq!(board["stations"][0]["tickets"][0]["id"], plain);
    assert_eq!(board["stations"][0]["tickets"][0]["job"], Value::Null);

    let (_, list) = get(&daemon, "/api/tickets?station=dev").await;
    assert_eq!(list["items"][0]["job"], badge);
    assert_eq!(get(&daemon, "/api/tickets/1").await.1["job"], badge);

    // A running job shows its seat; the newest job wins, whatever its state.
    claim(&daemon.state.store).await.unwrap();
    assert_eq!(
        get(&daemon, "/api/tickets/1").await.1["job"],
        json!({ "id": 1, "key": "#1/dev/r1", "role": "backend", "seat": "backend-1", "state": "running" })
    );

    post(&daemon, "/api/jobs/1/cancel", &json!({})).await;
    dispatch(&daemon, ticket).await;
    post(&daemon, "/api/jobs/2/cancel", &json!({})).await;
    dispatch(&daemon, ticket).await;
    assert_eq!(
        get(&daemon, "/api/tickets/1").await.1["job"],
        json!({ "id": 3, "key": "#1/dev/r1.3", "role": "backend", "seat": null, "state": "queued" })
    );

    // After a move the card has no badge, and a job at another station does not show.
    move_to(&daemon, ticket, "test").await;
    let (_, board) = get(&daemon, "/api/board").await;
    assert_eq!(board["stations"][4]["tickets"][0]["job"], Value::Null);
}

#[tokio::test]
async fn after_a_rework_bounce_the_card_shows_no_badge_until_the_new_round_is_dispatched() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;

    // The rework bounce dev -> test -> dev starts round r2; the round-r1 job does not badge the card any more.
    move_to(&daemon, ticket, "test").await;
    move_to(&daemon, ticket, "dev").await;
    assert_eq!(get(&daemon, "/api/tickets/1").await.1["round"], 1);
    assert_eq!(get(&daemon, "/api/tickets/1").await.1["job"], Value::Null);

    // A dispatch in the new round badges the card with the round's job.
    let job = dispatch(&daemon, ticket).await;
    assert_eq!(job["key"], "#1/dev/r2");
    assert_eq!(
        get(&daemon, "/api/tickets/1").await.1["job"],
        json!({ "id": 2, "key": "#1/dev/r2", "role": "backend", "seat": null, "state": "queued" })
    );
}

#[tokio::test]
async fn a_job_transition_bumps_the_cards_updated_at() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    let before = get(&daemon, "/api/tickets/1").await.1["updated_at"].clone();

    sleep(Duration::from_millis(10)).await;
    dispatch(&daemon, ticket).await;
    let queued = get(&daemon, "/api/tickets/1").await.1["updated_at"].clone();
    assert!(queued.as_str() > before.as_str());

    sleep(Duration::from_millis(10)).await;
    post(&daemon, "/api/jobs/1/cancel", &json!({})).await;

    assert!(get(&daemon, "/api/tickets/1").await.1["updated_at"].as_str() > queued.as_str());
}

#[tokio::test]
async fn the_squad_lists_the_nine_roles_with_their_seats_and_queues() {
    let daemon = daemon_with_codex_backend();
    let first = ticket_at(&daemon, "dev").await;
    let second = ticket_at(&daemon, "dev").await;
    let designer = ticket_at(&daemon, "design").await;
    dispatch(&daemon, first).await;
    dispatch(&daemon, second).await;
    dispatch(&daemon, designer).await;
    claim(&daemon.state.store).await.unwrap();

    let (status, squad) = get(&daemon, "/api/squad").await;
    assert_eq!(status, StatusCode::OK);

    let roles = squad["roles"].as_array().unwrap();
    let names: Vec<&str> = roles.iter().map(|role| role["role"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "pm",
            "scout",
            "planner",
            "designer",
            "backend",
            "frontend",
            "tester",
            "reviewer",
            "security_reviewer"
        ]
    );

    // The pm serves no station; scout and planner share spec, backend and frontend share dev, reviewer and
    // security_reviewer share review's neighbourhood.
    let stations: Vec<String> = roles
        .iter()
        .map(|role| {
            role["stations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|station| station.as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect();
    assert_eq!(
        stations,
        [
            "",
            "spec",
            "spec",
            "design",
            "dev",
            "dev",
            "test",
            "review",
            "security_review"
        ]
    );

    let developer = &roles[4];
    assert_eq!(developer["harness"], "codex");
    assert_eq!(developer["model"], "gpt-5");
    assert_eq!(developer["queued"], 1);
    assert_eq!(developer["seats"].as_array().unwrap().len(), 1);
    assert_eq!(developer["seats"][0]["id"], "backend-1");
    assert_eq!(developer["seats"][0]["job"]["id"], 1);
    assert_eq!(developer["seats"][0]["job"]["state"], "running");
    assert_eq!(developer["seats"][0]["job"]["seat"], "backend-1");

    let designer = &roles[3];
    assert_eq!(designer["harness"], "claude");
    assert_eq!(designer["model"], Value::Null);
    assert_eq!(designer["queued"], 1);
    assert_eq!(designer["seats"][0], json!({ "id": "designer-1", "job": null }));

    assert_eq!(roles[0]["queued"], 0);
}

#[tokio::test]
async fn a_seat_runs_one_job_at_a_time_in_fifo_order() {
    let daemon = Daemon::new();
    let store = &daemon.state.store;
    let first = ticket_at(&daemon, "dev").await;
    let second = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, first).await;
    dispatch(&daemon, second).await;
    let mut live = store.subscribe();

    assert!(
        store
            .claim_next(&[Harness::Gemini], &[RuntimeKind::Process], &[], None)
            .await
            .unwrap()
            .is_none(),
        "no job runs on gemini"
    );

    let started = claim(store).await.unwrap();
    assert_eq!(started.id, 1);
    assert_eq!(started.seat.as_deref(), Some("backend-1"));
    assert!(started.started_at.is_some());
    assert_eq!(serde_json::to_value(started.state).unwrap(), "running");

    let event = live.recv().await.unwrap();
    assert_eq!(event.activity.kind, "job.started");
    assert_eq!(event.activity.actor, "runner");
    assert_eq!(event.activity.data["job"]["seat"], "backend-1");

    // The seat is busy: the second job waits.
    assert!(claim(store).await.is_none());
    assert_eq!(get(&daemon, "/api/jobs/2").await.1["state"], "queued");

    let done = store
        .finish_job(
            1,
            JobOutcome::Done {
                summary: "Added the form".to_owned(),
                head: "abc123".to_owned(),
                usage: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(serde_json::to_value(done.state).unwrap(), "done");
    assert_eq!(done.result.as_deref(), Some("Added the form"));
    assert!(done.finished_at.is_some());
    assert_eq!(live.recv().await.unwrap().activity.kind, "comment.created");
    assert_eq!(live.recv().await.unwrap().activity.kind, "job.done");

    let next = claim(store).await.unwrap();
    assert_eq!(next.id, 2);
    assert_eq!(next.seat.as_deref(), Some("backend-1"));

    let failed = store
        .finish_job(
            2,
            JobOutcome::Failed {
                message: "Tests broke".to_owned(),
            },
        )
        .await
        .unwrap();
    assert_eq!(serde_json::to_value(failed.state).unwrap(), "failed");
    assert_eq!(failed.result.as_deref(), Some("Tests broke"));
    assert_eq!(live.recv().await.unwrap().activity.kind, "job.started");
    assert_eq!(live.recv().await.unwrap().activity.kind, "comment.created");
    assert_eq!(live.recv().await.unwrap().activity.kind, "job.failed");
}

#[tokio::test]
async fn only_a_running_job_can_be_finished() {
    let daemon = Daemon::new();
    let store = &daemon.state.store;
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;
    let outcome = || JobOutcome::Done {
        summary: "x".to_owned(),
        head: "abc123".to_owned(),
        usage: None,
    };

    let queued = store.finish_job(1, outcome()).await;
    assert!(matches!(
        queued,
        Err(harness_useful_kanban::store::StoreError::Conflict(_))
    ));

    let missing = store.finish_job(9, outcome()).await;
    assert!(matches!(
        missing,
        Err(harness_useful_kanban::store::StoreError::NotFound)
    ));

    claim(store).await.unwrap();
    store.finish_job(1, outcome()).await.unwrap();

    let twice = store.finish_job(1, outcome()).await;
    assert!(matches!(
        twice,
        Err(harness_useful_kanban::store::StoreError::Conflict(_))
    ));

    let rows = kinds(&daemon, ticket).await;
    assert_eq!(rows.iter().filter(|kind| kind.starts_with("job.")).count(), 3);
}

#[tokio::test]
async fn the_runner_and_the_user_are_told_apart_in_the_log() {
    let daemon = Daemon::new();
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;
    claim(&daemon.state.store).await.unwrap();
    daemon.state.store.cancel_job(Actor::Mcp, 1).await.unwrap();

    let (_, page) = get(&daemon, "/api/activity?limit=3").await;
    let actors: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["actor"].as_str().unwrap())
        .collect();

    assert_eq!(actors, ["mcp", "runner", "user"]);
}

/// A daemon whose developer runs on `opus` at `max` effort and whose tester runs in a docker image.
fn daemon_with_effort_and_docker() -> Daemon {
    Daemon::with_squad(Squad {
        backend: RoleConfig {
            model: Some("opus".to_owned()),
            effort: Some(Effort::Max),
            ..RoleConfig::default()
        },
        tester: RoleConfig {
            runtime: Runtime::Docker {
                image: "rust:1".to_owned(),
            },
            ..RoleConfig::default()
        },
        ..Squad::default()
    })
}

#[tokio::test]
async fn a_job_copies_the_effort_and_runtime_of_its_role_and_the_squad_shows_them() {
    let daemon = daemon_with_effort_and_docker();
    let developer = ticket_at(&daemon, "dev").await;
    let tester = ticket_at(&daemon, "test").await;
    let designer = ticket_at(&daemon, "design").await;

    let dev_job = dispatch(&daemon, developer).await;
    assert_eq!(dev_job["effort"], "max");
    assert_eq!(dev_job["runtime"], "process");
    assert_eq!(dev_job["image"], Value::Null);
    assert_eq!(dev_job["branch"], Value::Null);
    assert_eq!(dev_job["head"], Value::Null);

    let test_job = dispatch(&daemon, tester).await;
    assert_eq!(test_job["effort"], Value::Null);
    assert_eq!(test_job["runtime"], "docker");
    assert_eq!(test_job["image"], "rust:1");

    let design_job = dispatch(&daemon, designer).await;
    assert_eq!(design_job["runtime"], "process");

    let (_, squad) = get(&daemon, "/api/squad").await;
    let roles = squad["roles"].as_array().unwrap();
    assert_eq!(roles[4]["effort"], "max");
    assert_eq!(roles[4]["runtime"], "process");
    assert_eq!(roles[4]["image"], Value::Null);
    assert_eq!(roles[6]["effort"], Value::Null);
    assert_eq!(roles[6]["runtime"], "docker");
    assert_eq!(roles[6]["image"], "rust:1");
}

#[tokio::test]
async fn claim_next_takes_the_oldest_job_the_runner_can_run_on_a_free_seat() {
    let daemon = daemon_with_effort_and_docker();
    let store = &daemon.state.store;
    let docker = ticket_at(&daemon, "test").await;
    let first = ticket_at(&daemon, "dev").await;
    let second = ticket_at(&daemon, "dev").await;
    let docker_job = dispatch(&daemon, docker).await["id"].as_i64().unwrap();
    let first_job = dispatch(&daemon, first).await["id"].as_i64().unwrap();
    // Only one open job per ticket, so the second developer job is for another ticket.
    let second_job = dispatch(&daemon, second).await["id"].as_i64().unwrap();

    // A process-only runner skips the older docker job.
    let taken = store
        .claim_next(&[Harness::Claude], &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(taken.id, first_job);
    assert_eq!(taken.branch.as_deref(), Some(format!("kanban/{first}").as_str()));
    assert_eq!(taken.seat.as_deref(), Some("backend-1"));

    // The developer seat is busy, so the next developer job waits and nothing else fits.
    assert!(
        store
            .claim_next(&[Harness::Claude], &[RuntimeKind::Process], &[], None)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        get(&daemon, &format!("/api/jobs/{second_job}")).await.1["state"],
        "queued"
    );

    // A runner that offers docker takes the docker job, on the tester's seat.
    let both = store
        .claim_next(
            &[Harness::Claude],
            &[RuntimeKind::Process, RuntimeKind::Docker],
            &[],
            None,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(both.id, docker_job);
    assert_eq!(both.seat.as_deref(), Some("tester-1"));
}

#[tokio::test]
async fn a_role_with_two_seats_runs_two_of_its_jobs_at_once_on_separate_seats() {
    let daemon = Daemon::with_squad(Squad {
        backend: RoleConfig {
            seats: 2,
            ..RoleConfig::default()
        },
        ..Squad::default()
    });
    let store = &daemon.state.store;
    let first = ticket_at(&daemon, "dev").await;
    let second = ticket_at(&daemon, "dev").await;
    let third = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, first).await;
    dispatch(&daemon, second).await;
    dispatch(&daemon, third).await;

    // The first two jobs take the two seats of the role.
    let one = store
        .claim_next(&Harness::ALL, &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .unwrap();
    let two = store
        .claim_next(&Harness::ALL, &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(one.seat.as_deref(), Some("backend-1"));
    assert_eq!(two.seat.as_deref(), Some("backend-2"));

    // Both seats are busy, so the third job waits.
    assert!(
        store
            .claim_next(&Harness::ALL, &[RuntimeKind::Process], &[], None)
            .await
            .unwrap()
            .is_none()
    );

    // The squad shows both seats, one with a job and one free after the first finishes.
    let (_, squad) = get(&daemon, "/api/squad").await;
    let backend = &squad["roles"][4];

    assert_eq!(backend["seats"].as_array().unwrap().len(), 2);
    assert_eq!(backend["seats"][0]["id"], "backend-1");
    assert_eq!(backend["seats"][1]["id"], "backend-2");

    store
        .finish_job(
            one.id,
            JobOutcome::Done {
                summary: "ok".to_owned(),
                head: "abc".to_owned(),
                usage: None,
            },
        )
        .await
        .unwrap();

    let (_, squad) = get(&daemon, "/api/squad").await;
    let seats = squad["roles"][4]["seats"].as_array().unwrap();

    assert_eq!(seats[0]["job"], Value::Null);
    assert_eq!(seats[1]["job"]["id"], two.id);

    // A freed seat takes the waiting job.
    let three = store
        .claim_next(&Harness::ALL, &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(three.seat.as_deref(), Some("backend-1"));
}

#[tokio::test]
async fn failing_running_jobs_is_the_daemons_doing_and_leaves_the_rest_alone() {
    let daemon = Daemon::new();
    let store = &daemon.state.store;
    let running = ticket_at(&daemon, "dev").await;
    let waiting = ticket_at(&daemon, "design").await;
    let finished = ticket_at(&daemon, "test").await;
    dispatch(&daemon, running).await;
    dispatch(&daemon, waiting).await;
    dispatch(&daemon, finished).await;
    claim(store).await.unwrap();
    store
        .claim_next(&Harness::ALL, &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .unwrap();
    store
        .finish_job(
            2,
            JobOutcome::Done {
                summary: "ok".to_owned(),
                head: "abc".to_owned(),
                usage: None,
            },
        )
        .await
        .unwrap();
    let mut live = store.subscribe();

    let failed = store
        .fail_running_jobs("the daemon restarted".to_owned())
        .await
        .unwrap();

    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].id, 1);
    assert_eq!(failed[0].result.as_deref(), Some("the daemon restarted"));
    assert_eq!(get(&daemon, "/api/jobs/1").await.1["state"], "failed");
    assert_eq!(get(&daemon, "/api/jobs/2").await.1["state"], "done");
    assert_eq!(get(&daemon, "/api/jobs/3").await.1["state"], "queued");

    assert_eq!(live.recv().await.unwrap().activity.kind, "comment.created");
    let event = live.recv().await.unwrap();
    assert_eq!(event.activity.kind, "job.failed");
    assert_eq!(event.activity.actor, "daemon");

    assert!(store.fail_running_jobs("again".to_owned()).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_queue_runs_rework_on_tickets_in_flight_before_new_tickets_and_stays_fifo_within_each_group() {
    let daemon = Daemon::new();
    let store = &daemon.state.store;

    // Ticket 1 is worked once and finished: it is in flight now.
    let first = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, first).await;
    claim(store).await.unwrap();
    store
        .finish_job(
            1,
            JobOutcome::Done {
                summary: "First pass".to_owned(),
                head: "abc".to_owned(),
                usage: None,
            },
        )
        .await
        .unwrap();

    // Ticket 2 is brand new. Both queue a job now: ticket 2's job is older in the queue.
    let second = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, second).await; // job 2: new ticket
    dispatch(&daemon, first).await; // job 3: rework of ticket 1

    // The rework goes first, even though it was queued later.
    let rework = claim(store).await.unwrap();
    assert_eq!(rework.id, 3);
    assert_eq!(rework.key.to_string(), "#1/dev/r1.2");
    store
        .finish_job(
            3,
            JobOutcome::Failed {
                message: "still broken".to_owned(),
            },
        )
        .await
        .unwrap();

    // Then the new ticket's job.
    let new = claim(store).await.unwrap();
    assert_eq!(new.id, 2);
    assert_eq!(new.key.to_string(), "#2/dev/r1");
    store
        .finish_job(
            2,
            JobOutcome::Done {
                summary: "done".to_owned(),
                head: "h".to_owned(),
                usage: None,
            },
        )
        .await
        .unwrap();

    // Two new tickets still run oldest first.
    let third = ticket_at(&daemon, "dev").await;
    let fourth = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, third).await;
    dispatch(&daemon, fourth).await;
    let a = claim(store).await.unwrap();
    store
        .finish_job(
            a.id,
            JobOutcome::Done {
                summary: "x".to_owned(),
                head: "h".to_owned(),
                usage: None,
            },
        )
        .await
        .unwrap();
    let b = claim(store).await.unwrap();
    assert!(a.id < b.id, "FIFO among new tickets: {} then {}", a.id, b.id);
}

#[tokio::test]
async fn claiming_a_job_mints_a_scoped_token_that_dies_with_the_job() {
    let daemon = Daemon::new();
    let store = &daemon.state.store;
    let ticket = ticket_at(&daemon, "dev").await;
    dispatch(&daemon, ticket).await;

    // The claim mints a token; only its hash is stored, and the lookup knows the open job.
    let claimed = store
        .claim_next(&Harness::ALL, &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(claimed.mcp_token.len(), 64, "32 random bytes as hex");
    assert_eq!(store.job_token_job(&claimed.mcp_token).await.unwrap(), Some(claimed.id));

    // Another claim mints a different token.
    let other_ticket = ticket_at(&daemon, "test").await;
    dispatch(&daemon, other_ticket).await;
    let second = store
        .claim_next(&Harness::ALL, &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .unwrap();

    assert_ne!(claimed.mcp_token, second.mcp_token);
    assert_eq!(store.job_token_job(&second.mcp_token).await.unwrap(), Some(second.id));

    // A token nobody minted is unknown.
    assert_eq!(store.job_token_job(&"0".repeat(64)).await.unwrap(), None);

    // Ending the job ends its token (the lookup joins on the job's state); the other job's token lives on.
    store
        .finish_job(
            claimed.id,
            JobOutcome::Done {
                summary: "done".to_owned(),
                head: "abc123".to_owned(),
                usage: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(store.job_token_job(&claimed.mcp_token).await.unwrap(), None);
    assert_eq!(store.job_token_job(&second.mcp_token).await.unwrap(), Some(second.id));
}

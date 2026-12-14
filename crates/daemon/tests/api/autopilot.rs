//! Exercise one PM pass at a time without a timer or runner connection.

use harness_useful_kanban::autopilot::tick;
use harness_useful_kanban::model::{JobState, TicketSummary};
use harness_useful_kanban::store::{Actor, JobOutcome};
use harness_useful_kanban_protocol::{Harness, Role, RuntimeKind, Station};
use serde_json::json;

use crate::runner::ticket_at;
use crate::support::{Daemon, authed, json_body, with_json, without_body};

async fn enabled() -> Daemon {
    let daemon = Daemon::new();
    daemon.state.store.set_autopilot(true).await.unwrap();

    daemon
}

async fn card(daemon: &Daemon, id: i64) -> TicketSummary {
    daemon.state.store.ticket(id).await.unwrap().summary
}

#[tokio::test]
async fn the_switch_defaults_on_and_logs_the_users_change() {
    let daemon = Daemon::new();

    let get = || daemon.send(without_body(authed("GET", "/api/autopilot")));
    assert_eq!(json_body(get().await).await, json!({"enabled": true}));

    for (enabled, value) in [(false, "off"), (true, "on")] {
        let body = json!({"enabled": enabled});
        let response = daemon.send(with_json(authed("PUT", "/api/autopilot"), &body)).await;
        assert_eq!(json_body(response).await, body);
        assert_eq!(json_body(get().await).await, body);

        let activity = json_body(daemon.send(without_body(authed("GET", "/api/activity"))).await).await;
        let row = &activity["items"][0];
        assert_eq!(row["kind"], "autopilot.updated");
        assert_eq!(row["actor"], "user");
        assert_eq!(row["summary"], format!("Turned the autopilot {value}"));
    }
}

#[tokio::test]
async fn local_activity_starts_the_pm_before_the_next_timer_tick() {
    use std::time::Duration;
    use tokio::time::timeout;

    let mut daemon = enabled().await;
    daemon.state.autopilot_interval = Duration::from_secs(60);
    let mut events = daemon.state.store.subscribe();
    let task = harness_useful_kanban::autopilot::spawn_autopilot(daemon.state.clone());

    daemon.create("First").await;
    timeout(Duration::from_secs(5), async {
        loop {
            let row = events.recv().await.unwrap().activity.clone();
            if row.kind == "ticket.moved" || row.kind == "job.queued" {
                assert_eq!(row.actor, "autopilot");
            }
            if row.kind == "job.queued" {
                break;
            }
        }
    })
    .await
    .unwrap();

    daemon.state.shutdown.trigger();
    timeout(Duration::from_secs(2), task).await.unwrap().unwrap();
}

use crate::mcp::{call_as, parsed};
use harness_useful_kanban::store::{Claimed, JobQuery};

async fn claim(daemon: &Daemon) -> Claimed {
    daemon
        .state
        .store
        .claim_next(&Harness::ALL, &[RuntimeKind::Process], &[], None)
        .await
        .unwrap()
        .unwrap()
}

async fn count(daemon: &Daemon) -> usize {
    daemon
        .state
        .store
        .jobs(JobQuery {
            before: None,
            limit: 100,
            ticket: None,
            state: None,
        })
        .await
        .unwrap()
        .items
        .len()
}

async fn finish(daemon: &Daemon, id: i64, success: bool) {
    let outcome = if success {
        JobOutcome::Done {
            summary: "Verdict: changes".into(),
            head: "abc".into(),
            usage: None,
        }
    } else {
        JobOutcome::Failed {
            message: "Timeout".into(),
        }
    };
    daemon.state.store.finish_job(id, outcome).await.unwrap();
}

#[tokio::test]
async fn only_the_oldest_ticket_gets_an_intake_turn_when_spec_is_empty() {
    for station in ["spec", "dev", "merge", "awaiting_approval"] {
        let d = enabled().await;
        d.create("Existing").await;
        d.state
            .store
            .move_ticket(Actor::User, 1, station.parse().unwrap())
            .await
            .unwrap();
        d.create("Oldest").await;
        d.create("Newer").await;
        let (one, two) = tokio::join!(tick(&d.state), tick(&d.state));
        one.unwrap();
        two.unwrap();
        if station == "spec" {
            assert_eq!(count(&d).await, 0);
            continue;
        }
        assert_eq!(count(&d).await, 1);
        let pm = claim(&d).await;
        assert_eq!(pm.ticket_id, 2);
        assert_eq!(pm.role, Role::Pm);
        assert_eq!(pm.trigger.as_deref(), Some("intake"));
        assert_eq!(pm.seat.as_deref(), Some("pm-1"));
        assert!(card(&d, 2).await.job.is_none());
        assert!(
            d.state
                .store
                .dispatch_job(Actor::User, 2, Some(Role::Pm))
                .await
                .is_err()
        );
        parsed(
            &call_as(
                &d,
                &pm.mcp_token,
                "pm_move",
                json!({"job":pm.id,"station":"spec","note":"Start planning"}),
            )
            .await,
        );
        assert_eq!(card(&d, 2).await.station, Station::Spec);
    }
}

#[tokio::test]
async fn every_ended_squad_job_gets_one_report_and_one_review_even_after_the_pm_finishes() {
    for success in [true, false] {
        let d = enabled().await;
        let id = ticket_at(&d, "test").await;
        let store = &d.state.store;
        store.dispatch_job(Actor::User, id, None).await.unwrap();
        let squad = claim(&d).await;
        finish(&d, squad.id, success).await;
        tick(&d.state).await.unwrap();
        let pm = claim(&d).await;
        assert_eq!(pm.trigger.as_deref(), Some("review"));
        assert_eq!(pm.subject, Some(squad.id));
        assert_eq!(card(&d, id).await.station, Station::Test);
        assert_eq!(card(&d, id).await.job.unwrap().id, squad.id);
        finish(&d, pm.id, true).await;
        tick(&d.state).await.unwrap();
        assert_eq!(count(&d).await, 2);
        let comments = store.comments(id, None, 10).await.unwrap().items;
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[0].actor, "job#1");
        assert_eq!(comments[0].job_id, Some(squad.id));
        assert_eq!(comments[0].body, if success { "Verdict: changes" } else { "Timeout" });
        assert_eq!(comments[1].actor, "job#2");
    }
}

#[tokio::test]
async fn blocked_pm_reports_fail_and_retry_once() {
    let d = enabled().await;
    d.create("Needs tools").await;
    for _ in 0..2 {
        tick(&d.state).await.unwrap();
        let pm = claim(&d).await;
        let outcome = JobOutcome::Done {
            summary: "Cannot connect.\n**Outcome:** blocked\n\nEvidence".into(),
            head: "abc".into(),
            usage: None,
        };
        let job = d.state.store.finish_job(pm.id, outcome).await.unwrap();
        assert_eq!(job.state, JobState::Failed);
    }
    tick(&d.state).await.unwrap();
    assert_eq!(count(&d).await, 2);
    assert_eq!(d.state.store.comments(1, None, 10).await.unwrap().items.len(), 3);
}

#[tokio::test]
async fn recover_only_legacy_blocked_backlog_reports_once() {
    let d = enabled().await;
    d.create("Completed PM turn").await;
    d.create("Legacy blocked PM turn").await;
    for _ in 0..2 {
        tick(&d.state).await.unwrap();
        finish(&d, claim(&d).await.id, true).await;
    }
    let db = harness_useful_kanban::db::open(&d.dir.path().join("kanban.sqlite3")).unwrap();
    db.execute("UPDATE jobs SET result='**Outcome:** blocked' WHERE id=2", ())
        .unwrap();
    tick(&d.state).await.unwrap();
    let pm = claim(&d).await;
    assert_eq!(pm.ticket_id, 2);
    assert_eq!(pm.trigger.as_deref(), Some("intake"));
    finish(&d, pm.id, true).await;
    tick(&d.state).await.unwrap();
    assert_eq!(count(&d).await, 3);
}

#[tokio::test]
async fn a_second_failed_turn_stops_once_until_a_human_comments() {
    let d = enabled().await;
    d.create("Needs help").await;
    for _ in 0..2 {
        tick(&d.state).await.unwrap();
        finish(&d, claim(&d).await.id, false).await;
    }
    for _ in 0..3 {
        tick(&d.state).await.unwrap();
    }
    assert_eq!(count(&d).await, 2);
    let store = &d.state.store;
    let comments = store.comments(1, None, 10).await.unwrap().items;
    assert_eq!(comments.len(), 3);
    assert_eq!(
        comments[2].body,
        "Autopilot stopped: the PM could not decide (Timeout). Take over or answer."
    );
    store.add_comment(Actor::User, 1, None, "Try now".into()).await.unwrap();
    tick(&d.state).await.unwrap();
    assert_eq!(count(&d).await, 3);
}

#[tokio::test]
async fn a_question_wakes_the_pm_alongside_the_worker_and_the_board_can_answer_the_pm_first() {
    let d = enabled().await;
    let id = ticket_at(&d, "dev").await;
    let store = &d.state.store;
    store.dispatch_job(Actor::User, id, None).await.unwrap();
    let worker = claim(&d).await;
    parsed(
        &call_as(
            &d,
            &worker.mcp_token,
            "task_ask",
            json!({"job":1,"question":"Which DB?"}),
        )
        .await,
    );
    tick(&d.state).await.unwrap();
    let pm = claim(&d).await;
    assert_eq!(pm.trigger.as_deref(), Some("question"));
    assert_eq!(card(&d, id).await.job.unwrap().state, JobState::Parked);
    let token = &pm.mcp_token;
    parsed(&call_as(&d, token, "pm_note", json!({"job":2,"note":"Need owner input"})).await);
    parsed(&call_as(&d, token, "task_ask", json!({"job":2,"question":"Hosting?"})).await);
    tick(&d.state).await.unwrap();
    assert_eq!(count(&d).await, 2);
    let response = d
        .send(with_json(
            authed("POST", "/api/tickets/1/answer"),
            &json!({"answer":"Local"}),
        ))
        .await;
    assert_eq!(response.status(), 200);
    assert_eq!(store.job(2).await.unwrap().state, JobState::Running);
    assert_eq!(store.job(1).await.unwrap().state, JobState::Parked);
    parsed(&call_as(&d, token, "pm_answer", json!({"job":2,"answer":"SQLite"})).await);
    assert_eq!(store.job(1).await.unwrap().state, JobState::Running);
    let packet = parsed(&call_as(&d, token, "task_get", json!({"job":2})).await);
    for text in [
        "Trigger: question",
        "Which DB?",
        "SQLite",
        "Hosting?",
        "Local",
        "pm_note",
        "Need owner input",
    ] {
        assert!(packet["briefing"].as_str().unwrap().contains(text), "{packet}");
    }
    finish(&d, 2, true).await;
    tick(&d.state).await.unwrap();
    assert_eq!(count(&d).await, 2);
}

#[tokio::test]
async fn only_the_running_pm_can_orchestrate_its_ticket_and_approval_stays_human() {
    let d = enabled().await;
    d.create("A").await;
    d.create("B").await;
    tick(&d.state).await.unwrap();
    let pm = claim(&d).await;
    let token = &pm.mcp_token;
    for station in ["merge", "done"] {
        let result = call_as(&d, token, "pm_move", json!({"job":1,"station":station,"note":"Ready"})).await;
        assert_eq!(result["isError"], true);
    }
    parsed(
        &call_as(
            &d,
            token,
            "pm_move",
            json!({"job":1,"station":"spec","note":"Start planning"}),
        )
        .await,
    );
    parsed(
        &call_as(
            &d,
            token,
            "pm_spec",
            json!({"job":1,"spec":"Build","acceptance":"Works"}),
        )
        .await,
    );
    parsed(
        &call_as(
            &d,
            token,
            "pm_route",
            json!({"job":1,"route":["spec","dev","test","review"]}),
        )
        .await,
    );
    let job = parsed(&call_as(&d, token, "pm_dispatch", json!({"job":1,"role":"scout"})).await);
    assert_eq!(job["key"], "#1/spec/r1");
    assert_eq!(job["role"], "scout");
    let worker = claim(&d).await;
    let other = d
        .state
        .store
        .dispatch_job(Actor::User, 2, Some(Role::Pm))
        .await
        .unwrap();
    for (name, args) in [
        ("pm_dispatch", json!({})),
        ("pm_move", json!({"station":"dev","note":"Go"})),
        ("pm_spec", json!({"spec":"Changed"})),
        ("pm_route", json!({"route":[]})),
        ("pm_note", json!({"note":"Changed"})),
        ("pm_answer", json!({"answer":"No"})),
    ] {
        for (caller, id) in [(token, other.id), (&worker.mcp_token, worker.id)] {
            let mut input = args.clone();
            input["job"] = json!(id);
            assert_eq!(call_as(&d, caller, name, input).await["isError"], true, "{name}");
        }
    }
    assert_eq!(d.state.store.ticket(1).await.unwrap().spec, "Build");
    let rows = json_body(d.send(without_body(authed("GET", "/api/activity"))).await).await;
    let moved = rows["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "ticket.moved")
        .unwrap();
    assert_eq!(moved["actor"], "job#1");
    assert_eq!(moved["data"]["note"], "Start planning");
}

#[tokio::test]
async fn a_final_round_check_wakes_the_pm_for_escalation_without_moving_the_card() {
    let d = enabled().await;
    let store = &d.state.store;
    let id = ticket_at(&d, "test").await;
    for _ in 1..harness_useful_kanban_protocol::MAX_ROUNDS {
        store.move_ticket(Actor::User, id, Station::Dev).await.unwrap();
        store.move_ticket(Actor::User, id, Station::Test).await.unwrap();
    }
    store.dispatch_job(Actor::User, id, None).await.unwrap();
    finish(&d, claim(&d).await.id, true).await;
    tick(&d.state).await.unwrap();
    let pm = claim(&d).await;
    assert_eq!(pm.trigger.as_deref(), Some("escalation"));
    let refused = call_as(
        &d,
        &pm.mcp_token,
        "pm_move",
        json!({"job":pm.id,"station":"dev","note":"Fix tests"}),
    )
    .await;
    assert_eq!(refused["isError"], true);
    assert_eq!(card(&d, id).await.station, Station::Test);
}

#[tokio::test]
async fn long_briefings_keep_the_trigger_latest_result_and_ten_recent_decisions() {
    let d = enabled().await;
    let id = ticket_at(&d, "dev").await;
    let store = &d.state.store;
    store.dispatch_job(Actor::User, id, None).await.unwrap();
    let worker = claim(&d).await;
    let summary = "Ω".repeat(6000);
    store
        .finish_job(
            worker.id,
            JobOutcome::Done {
                summary: summary.clone(),
                head: "abc".into(),
                usage: None,
            },
        )
        .await
        .unwrap();
    tick(&d.state).await.unwrap();
    let pm = claim(&d).await;
    for n in 1..=11 {
        let text = format!("Decision {n}: {}", "é".repeat(1500));
        parsed(&call_as(&d, &pm.mcp_token, "pm_note", json!({"job":pm.id,"note":text})).await);
    }
    for _ in 0..4 {
        store
            .add_comment(Actor::User, id, None, "🙂".repeat(5000))
            .await
            .unwrap();
    }
    let packet = parsed(&call_as(&d, &pm.mcp_token, "task_get", json!({"job":pm.id})).await);
    let briefing = packet["briefing"].as_str().unwrap();
    assert!(briefing.len() <= 60 * 1024);
    assert!(briefing.contains("Trigger: review backend #1/dev/r1"));
    assert!(briefing.contains(&summary));
    for n in 2..=11 {
        assert!(briefing.contains(&format!("Decision {n}: {}", "é".repeat(1500))));
    }
}

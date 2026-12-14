//! PM turns are ordinary jobs. Only their wake conditions and ticket context are special.

use super::{
    Actor, Store, StoreError, comments,
    jobs::{self, Wake},
    tickets,
};
use crate::db::{Connection, TransactionBehavior};
use crate::model::{Job, now_millis};
use crate::squad::Squad;
use harness_useful_kanban_protocol::{JobKey, MAX_ROUNDS, Role, Station};

impl Store {
    /// Serialize subject selection with insertion so two watchers cannot claim the same event.
    pub(crate) async fn wake_pm(&self) -> Result<(), StoreError> {
        self.run(|conn, hub| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let setting: String = tx.query_row("SELECT value FROM settings WHERE key='autopilot'", (), |r| r.get(0))?;
            if setting != "on" {
                return Ok(());
            }

            let intake_busy = tx.query_row(
                "SELECT COUNT(*) FROM jobs WHERE trigger='intake'
                AND state IN ('queued','running','parked')",
                (),
                |row| row.get::<i64>(0),
            )? > 0;
            let mut intake = !intake_busy && tickets::spec_empty(&tx)?;

            let mut events = Vec::new();
            let candidates = candidates(&tx, intake)?;
            if candidates.is_empty() {
                return Ok(());
            }
            let squad = Squad::load(&tx)?;

            for candidate in candidates {
                let id = candidate.ticket;
                let wake = if let Some(failed) = candidate.failed {
                    let job = jobs::get(&tx, failed)?;
                    if job.retry_of.is_some() && failed > candidate.reset {
                        tx.execute(
                            "UPDATE tickets SET pm_stopped=?1 WHERE id=?2",
                            crate::params![failed, id],
                        )?;
                        let reason = job.result.as_deref().unwrap_or("unknown failure");
                        let body = format!(
                            "Autopilot stopped: the PM could not decide ({}). Take over or answer.",
                            clip(reason, 4000)
                        );
                        events.push(
                            comments::insert(&tx, Actor::Autopilot, id, None, &body, now_millis(), "comment")?.event,
                        );
                        continue;
                    }
                    if failed <= candidate.reset {
                        Wake {
                            trigger: "escalation",
                            subject: Some(failed),
                            retry_of: None,
                        }
                    } else {
                        Wake {
                            trigger: match job.trigger.as_deref() {
                                Some("question") => "question",
                                Some("intake") => "intake",
                                Some("escalation") => "escalation",
                                _ => "review",
                            },
                            subject: job.subject,
                            retry_of: Some(failed),
                        }
                    }
                } else if let Some(question) = candidate.question {
                    Wake {
                        trigger: "question",
                        subject: Some(question),
                        retry_of: None,
                    }
                } else if let Some(job) = candidate.ended {
                    let subject = jobs::get(&tx, job)?;
                    let capped = subject.round >= MAX_ROUNDS - 1 && subject.station.is_rework(Station::Dev);
                    Wake {
                        trigger: if capped { "escalation" } else { "review" },
                        subject: Some(job),
                        retry_of: None,
                    }
                } else if intake && candidate.backlog && candidate.needs_intake {
                    Wake {
                        trigger: "intake",
                        subject: None,
                        retry_of: None,
                    }
                } else {
                    continue;
                };

                if wake.trigger == "intake" {
                    if intake_busy || (candidate.backlog && !intake) {
                        continue;
                    }
                    intake = false;
                }

                let queued = jobs::enqueue(
                    &tx,
                    &squad,
                    Actor::Autopilot,
                    id,
                    jobs::Dispatch::Pm(wake),
                    now_millis(),
                )?;
                events.extend(queued.event);
            }

            tx.commit()?;
            for event in events {
                hub.publish(event);
            }
            Ok(())
        })
        .await
    }

    /// The prompt and task_get use the same history so a resumed turn can refresh its decisions.
    pub(crate) async fn briefing(&self, job: &Job) -> Result<String, StoreError> {
        let id = job.id;
        self.run(move |conn, _| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
            briefing(&tx, &jobs::get(&tx, id)?)
        })
        .await
    }
}

struct Candidate {
    ticket: i64,
    failed: Option<i64>,
    reset: i64,
    question: Option<i64>,
    ended: Option<i64>,
    backlog: bool,
    needs_intake: bool,
}

/// One query finds the outstanding subjects without loading every card or its job configuration.
/// The latest ask identifies this park even if the same job has asked the same question before.
fn candidates(conn: &Connection, intake: bool) -> Result<Vec<Candidate>, StoreError> {
    let mut statement = conn.prepare(
        "WITH pending AS (
            SELECT t.id, t.station, t.pm_reset, p.id AS pm,
                CASE WHEN t.station='backlog' AND p.station='backlog' AND p.state='done'
                    THEN p.result END AS prior_report,
                CASE WHEN p.state='failed' AND (p.id>t.pm_reset OR
                    (p.station=t.station AND NOT EXISTS
                       (SELECT 1 FROM jobs s WHERE s.ticket_id=t.id AND s.id>p.id AND s.role<>'pm')))
                    THEN p.id END AS failed,
                (SELECT MAX(e.id) FROM jobs j JOIN job_events e ON j.id=e.job_id
                 WHERE j.ticket_id=t.id AND j.role<>'pm' AND j.station<>'awaiting_approval' AND j.state='parked' AND e.kind='ask') AS question,
                (SELECT MIN(j.id) FROM jobs j WHERE j.ticket_id=t.id AND j.role<>'pm'
                 AND j.station<>'awaiting_approval' AND j.state IN ('done','failed') AND NOT EXISTS
                   (SELECT 1 FROM jobs r WHERE r.ticket_id=t.id AND r.trigger IN ('review','escalation')
                    AND r.subject=j.id)) AS ended
            FROM tickets t LEFT JOIN jobs p ON p.id=(
                SELECT MAX(id) FROM jobs WHERE ticket_id=t.id AND role='pm')
            WHERE t.pm_stopped IS NULL AND t.station NOT IN ('done','cancelled')
                AND (p.id IS NULL OR p.state IN ('done','cancelled','failed'))
        )
        SELECT id,failed,pm_reset,
            CASE WHEN NOT EXISTS (SELECT 1 FROM jobs r WHERE r.ticket_id=pending.id
                AND r.trigger='question' AND r.subject=pending.question) THEN question END,ended,station,pm,prior_report
        FROM pending WHERE failed IS NOT NULL OR question IS NOT NULL OR ended IS NOT NULL
            OR (station='backlog' AND (pm IS NULL OR prior_report IS NOT NULL) AND CAST(?1 AS BIGINT)=1)
        ORDER BY id",
    )?;
    let rows = statement.query_map([i64::from(intake)], |row| {
        Ok(Candidate {
            backlog: row.get::<String>(5)? == "backlog",
            // Older runners recorded blocked PM turns as done. Recover only explicit
            // blocked handoffs, without rewriting the audit trail or replaying successes.
            needs_intake: row.get::<Option<i64>>(6)?.is_none()
                || row.get::<Option<String>>(7)?.as_deref().is_some_and(jobs::pm_blocked),
            ticket: row.get(0)?,
            failed: row.get(1)?,
            reset: row.get(2)?,
            question: row.get(3)?,
            ended: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn clip(text: &str, bytes: usize) -> &str {
    &text[..text.floor_char_boundary(bytes)]
}

/// Keep the trigger and the last ten decisions ahead of the history budget. Fill the remaining
/// space with the newest results first, restoring chronological order for the reader.
fn briefing(conn: &Connection, pm: &Job) -> Result<String, StoreError> {
    let id = pm.ticket_id;
    let ticket = tickets::get(conn, id)?;
    let mut trigger = format!("Trigger: {}", pm.trigger.as_deref().unwrap_or("manual"));
    if let Some(subject) = pm.subject {
        if pm.trigger.as_deref() == Some("question") {
            let (job, data) = conn.query_row("SELECT job_id,data FROM job_events WHERE id=?1", [subject], |r| {
                Ok((r.get(0)?, r.get::<String>(1)?))
            })?;
            trigger += &format!(" from {}: {}", jobs::get(conn, job)?.key, data);
        } else {
            let job = jobs::get(conn, subject)?;
            trigger += &format!(
                " {} {} {} verdict: {}",
                job.role,
                job.key,
                job.state.as_str(),
                job.verdict.as_deref().unwrap_or("none")
            );
        }
    }
    if let Some(prev) = pm.retry_of {
        trigger += &format!(" (retry of job {prev})");
    }

    let mut lines = vec![];
    let mut notes = 0;
    let mut comments = conn.prepare("SELECT kind,actor,body FROM comments WHERE ticket_id=?1 ORDER BY id DESC")?;
    for row in comments.query_map([id], |r| {
        Ok((r.get::<String>(0)?, r.get::<String>(1)?, r.get::<String>(2)?))
    })? {
        let (kind, actor, body) = row?;
        let line = format!("{kind} {actor}: {body}\n");
        if kind == "pm_note" && notes < 10 {
            notes += 1;
            lines.push((0, line));
        } else {
            lines.push((if kind == "report" { 5 } else { 3 }, line));
        }
    }
    lines.reverse();
    // Fetch just the handoff fields in one query. A long history should not require one
    // round trip per job or load every role's configuration into the PM's context.
    let mut rows = conn.prepare(
        "SELECT station,round,attempt,role,state,verdict,result FROM jobs WHERE ticket_id=?1 ORDER BY id DESC",
    )?;
    let mut history = Vec::new();
    let mut newest = true;
    for row in rows.query_map([id], |row| {
        let role = jobs::parsed::<Role>(row, 3)?;
        let key = JobKey {
            ticket: id,
            station: jobs::parsed(row, 0)?,
            round: row.get(1)?,
            attempt: row.get(2)?,
            pm: role == Role::Pm,
        };
        let state: String = row.get(4)?;
        let verdict: Option<String> = row.get(5)?;
        let header = format!(
            "{key} {role} {} round {} {state} verdict: {}\n",
            key.station,
            key.round + 1,
            verdict.as_deref().unwrap_or("none")
        );
        Ok((header, row.get::<Option<String>>(6)?))
    })? {
        let (header, result) = row?;
        let mut entry = vec![(2, header)];
        if let Some(result) = result {
            entry.push((
                if newest { 1 } else { 4 },
                format!("{}\n", if newest { &result } else { clip(&result, 2048) }),
            ));
            newest = false;
        }
        history.push(entry);
    }

    let mut parts = vec![
        (0, format!("{trigger}\n")),
        (
            1,
            format!("Ticket: {ticket_json}\n", ticket_json = serde_json::json!(ticket)),
        ),
    ];
    parts.extend(history.into_iter().rev().flatten());
    parts.extend(lines);
    for sql in [
        "SELECT e.data FROM job_events e JOIN jobs j ON j.id=e.job_id WHERE j.ticket_id=?1 AND e.kind='ask' ORDER BY e.id",
        "SELECT data FROM ticket_answers WHERE ticket_id=?1 ORDER BY id",
    ] {
        for row in conn.prepare(sql)?.query_map([id], |r| r.get::<String>(0))? {
            parts.push((2, format!("{}\n", row?)));
        }
    }
    // Keep protected text first, followed by the newest result and ticket, job headers
    // and Q&A, comments, older summaries, then report copies of those summaries.
    let mut remaining = 60 * 1024usize;
    for priority in 0..=5 {
        for (_, text) in parts.iter_mut().rev().filter(|(p, _)| *p == priority) {
            if priority > 0 {
                text.truncate(text.floor_char_boundary(remaining));
            }
            remaining = remaining.saturating_sub(text.len());
        }
    }
    Ok(parts.into_iter().map(|(_, text)| text).collect())
}

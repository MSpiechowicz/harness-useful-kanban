//! Ticket queries and the two mutations, each of which writes its activity rows in the same transaction.

use crate::db::{Connection, OptionalExtension, Row, TransactionBehavior};
use crate::params;
use harness_useful_kanban_protocol::{JobKey, MAX_ROUNDS, Role, Station};
use serde_json::json;

use super::StoreError;
use super::activity::{self, Actor, NewActivity};
use super::jobs::{self, parsed};
use crate::model::{ActivityEvent, Board, BoardStation, JobBadge, JobState, PrBadge, Ticket, TicketSummary, rfc3339};
use crate::squad::Squad;

/// The columns [`summary_from_row`] reads, from `tickets t` with [`SUMMARY_JOIN`]: the ticket, then the badge of its
/// newest job at its current station in its current round, then its PR on a forge, when one is open, then its project.
pub(super) const SUMMARY_COLUMNS: &str = "t.id, t.title, t.station, t.round, t.updated_at, j.id, j.station, j.round, j.attempt, j.role, j.seat, j.state, p.number, p.url, t.project_id";

/// How many columns [`SUMMARY_COLUMNS`] has.
const SUMMARY_WIDTH: usize = 15;

/// Joins the job whose badge a card shows: the newest at the ticket's current station in its current round, in any
/// state. A ticket that moved to another station shows none, and so does one that bounced back to dev into a new
/// round before a job of that round was dispatched — the badge is the seat working on the card now, not the last
/// round's job. Also joins the ticket's PR row, for the link on the card.
pub(super) const SUMMARY_JOIN: &str = "LEFT JOIN jobs j ON j.id =
    (SELECT MAX(id) FROM jobs WHERE ticket_id = t.id AND role <> 'pm' AND station = t.station AND round = t.round)
    LEFT JOIN prs p ON p.ticket_id = t.id";

/// What a mutation changed: the ticket afterwards, and the row it logged (none when nothing changed).
pub(super) struct Created {
    pub ticket: Ticket,
    pub event: ActivityEvent,
}

pub(super) struct Moved {
    pub ticket: Ticket,
    /// The rows it logged in order: `job.cancelled` when the ticket had an open job, then `ticket.moved`. None when
    /// the ticket was in that station already.
    pub events: Vec<ActivityEvent>,
}

/// Inserts a ticket in the backlog and logs `ticket.created`. The ticket belongs to `project`, or to the default
/// project (the lowest id) when none is named, or to none when the board has no project yet. A `project` that does
/// not exist is [`StoreError::NotFound`].
pub(super) fn create(
    conn: &mut Connection,
    actor: Actor,
    title: &str,
    description: &str,
    project: Option<i64>,
    now: i64,
) -> Result<Created, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let project_id: Option<i64> = match project {
        Some(id) => {
            let known: i64 = tx.query_row("SELECT COUNT(*) FROM projects WHERE id = ?1", [id], |row| row.get(0))?;

            if known == 0 {
                return Err(StoreError::NotFound);
            }

            Some(id)
        }
        None => tx.query_row("SELECT MIN(id) FROM projects", (), |row| row.get(0))?,
    };

    tx.execute(
        "INSERT INTO tickets (title, description, station, round, project_id, created_at, updated_at)
         VALUES (?1, ?2, 'backlog', 0, ?4, ?3, ?3)",
        params![title, description, now, project_id],
    )?;
    let id = tx.last_insert_rowid();

    let activity = activity::insert(
        &tx,
        now,
        &NewActivity {
            actor,
            ticket_id: Some(id),
            kind: "ticket.created",
            station: Some(Station::Backlog),
            round: Some(0),
            summary: format!("Created #{id} \"{title}\""),
            data: json!({}),
        },
    )?;
    let ticket = get(&tx, id)?;

    tx.commit()?;

    Ok(Created {
        event: ActivityEvent {
            activity,
            ticket: Some(ticket.summary.clone()),
        },
        ticket,
    })
}

/// Moves a ticket and logs `ticket.moved`, after `job.cancelled` when the ticket has an open job: the job belongs to
/// the station it was dispatched at. To the station the ticket is in already, it does nothing.
///
/// A move back to `dev` — from `test`, `review`, `security_review`, `awaiting_approval` or `merge` — is the rework
/// bounce of design 5: it starts a new round (`round + 1`, shown as `r<round + 1>` in job keys) and is logged with
/// the new round. A ticket runs at most [`MAX_ROUNDS`] rounds; past the cap the move is refused (before any open
/// job is cancelled) and the PM re-plans or escalates.
pub(super) fn move_to(
    conn: &mut Connection,
    actor: Actor,
    id: i64,
    to: Station,
    expected: Option<&(Ticket, String)>,
    now: i64,
) -> Result<Moved, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    jobs::check_pm(&tx, actor, id)?;

    let before = get(&tx, id)?;
    let from = before.summary.station;

    if let Some((expected, _)) = expected {
        let card = &expected.summary;
        if from != card.station
            || before.summary.round != card.round
            || before.route != expected.route
            || before.summary.job.as_ref().map(|job| job.id) != card.job.as_ref().map(|job| job.id)
        {
            return Err(StoreError::Conflict(format!(
                "#{id} changed before the autopilot could move it"
            )));
        }

        if from == Station::Backlog && !spec_empty(&tx)? {
            return Err(StoreError::Conflict("another ticket is already in Spec".into()));
        }
    }

    if from == to {
        return Ok(Moved {
            ticket: before,
            events: Vec::new(),
        });
    }

    // The rework bounce starts a new round, capped at MAX_ROUNDS per ticket (design 5).
    let rework = from.is_rework(to);
    let round = if rework {
        if before.summary.round >= MAX_ROUNDS - 1 {
            return Err(StoreError::Conflict(format!(
                "#{id} is in round {} of at most {MAX_ROUNDS}; the PM re-plans or escalates instead of moving it back to dev again",
                before.summary.round + 1,
            )));
        }

        before.summary.round + 1
    } else {
        before.summary.round
    };

    let mut events = Vec::new();

    // A human move supersedes a pending turn. A PM must stay alive to dispatch and record its decision.
    if let Some(pm) = jobs::open_job(&tx, id, true)?
        && actor != Actor::Job(pm.id)
    {
        events.extend(jobs::cancel(&tx, actor, &pm, now)?.event);
    }

    if let Some(open) = jobs::open_job(&tx, id, false)? {
        // The row carries the ticket as it is before the move; `ticket.moved` follows with the ticket after it.
        events.extend(jobs::cancel(&tx, actor, &open, now)?.event);
    }

    // A move consumes the PM's route: it continues at the station moved to when that is on the route, and is
    // cleared when it is not (a rework move back to dev, a manual move on the board).
    let route = consume_route(&before.route, to);
    let route_text = serde_json::to_string(&route).map_err(|error| StoreError::Conflict(error.to_string()))?;

    tx.execute(
        "UPDATE tickets SET station = ?1, route = ?2, round = ?3, updated_at = ?4 WHERE id = ?5",
        params![to.as_str(), route_text, round, now, id],
    )?;

    let mut data = if rework {
        json!({ "from": from.as_str(), "to": to.as_str(), "round": round })
    } else {
        json!({ "from": from.as_str(), "to": to.as_str() })
    };
    if let Some((_, note)) = expected {
        data["note"] = json!(note);
    }
    let summary = if rework {
        format!(
            "Moved #{id} from {} to {} (round r{})",
            from.label(),
            to.label(),
            round + 1
        )
    } else {
        format!("Moved #{id} from {} to {}", from.label(), to.label())
    };

    let activity = activity::insert(
        &tx,
        now,
        &NewActivity {
            actor,
            ticket_id: Some(id),
            kind: "ticket.moved",
            station: Some(to),
            round: Some(round),
            summary,
            data,
        },
    )?;
    let ticket = get(&tx, id)?;

    tx.commit()?;

    events.push(ActivityEvent {
        activity,
        ticket: Some(ticket.summary.clone()),
    });

    Ok(Moved { ticket, events })
}

/// Appends a `kind` row for the ticket at its current station — the forge's `forge.merged` and `forge.merge_failed` —
/// bumps the ticket's `updated_at` and returns the event with the ticket as it is now.
pub(super) fn record(
    conn: &Connection,
    actor: Actor,
    id: i64,
    kind: &'static str,
    summary: String,
    data: serde_json::Value,
    now: i64,
) -> Result<ActivityEvent, StoreError> {
    let before = get(conn, id)?;

    conn.execute("UPDATE tickets SET updated_at = ?1 WHERE id = ?2", params![now, id])?;

    let activity = activity::insert(
        conn,
        now,
        &NewActivity {
            actor,
            ticket_id: Some(id),
            kind,
            station: Some(before.summary.station),
            round: Some(before.summary.round),
            summary,
            data,
        },
    )?;

    Ok(ActivityEvent {
        activity,
        ticket: Some(get(conn, id)?.summary),
    })
}

pub(super) fn get(conn: &Connection, id: i64) -> Result<Ticket, StoreError> {
    conn.query_row(
        &format!(
            "SELECT {SUMMARY_COLUMNS}, t.description, t.spec, t.acceptance, t.route, t.created_at FROM tickets t {SUMMARY_JOIN} WHERE t.id = ?1"
        ),
        [id],
        |row| {
            let route: String = row.get(SUMMARY_WIDTH + 3)?;

            Ok(Ticket {
                summary: summary_from_row(row, 0)?,
                description: row.get(SUMMARY_WIDTH)?,
                spec: row.get(SUMMARY_WIDTH + 1)?,
                acceptance: row.get(SUMMARY_WIDTH + 2)?,
                route: serde_json::from_str::<Vec<Station>>(&route).unwrap_or_default(),
                created_at: rfc3339(row.get(SUMMARY_WIDTH + 4)?),
            })
        },
    )
    .optional()?
    .ok_or(StoreError::NotFound)
}

/// What [`set_spec`] changed: the ticket afterwards and the row it logged (none when nothing changed).
pub(super) struct SpecSet {
    pub ticket: Ticket,
    pub event: Option<ActivityEvent>,
}

/// Writes the spec and/or the acceptance criteria of a ticket, logs a `ticket.spec` row with the fields that
/// changed and bumps `updated_at`. Nothing given, or only values the ticket already has, changes nothing and writes
/// no row.
pub(super) fn set_spec(
    conn: &mut Connection,
    actor: Actor,
    id: i64,
    spec: Option<String>,
    acceptance: Option<String>,
    now: i64,
) -> Result<SpecSet, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    jobs::check_pm(&tx, actor, id)?;
    let before = get(&tx, id)?;

    let spec_changed = spec.as_ref().is_some_and(|value| *value != before.spec);
    let acceptance_changed = acceptance.as_ref().is_some_and(|value| *value != before.acceptance);

    if !spec_changed && !acceptance_changed {
        return Ok(SpecSet {
            ticket: before,
            event: None,
        });
    }

    let spec = spec.unwrap_or_else(|| before.spec.clone());
    let acceptance = acceptance.unwrap_or_else(|| before.acceptance.clone());

    tx.execute(
        "UPDATE tickets SET spec = ?2, acceptance = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, spec, acceptance, now],
    )?;

    let mut data = serde_json::Map::new();
    let mut wrote = Vec::new();

    if spec_changed {
        data.insert("spec".to_owned(), serde_json::Value::String(spec.clone()));
        wrote.push("spec");
    }

    if acceptance_changed {
        data.insert("acceptance".to_owned(), serde_json::Value::String(acceptance.clone()));
        wrote.push("acceptance");
    }

    let activity = activity::insert(
        &tx,
        now,
        &NewActivity {
            actor,
            ticket_id: Some(id),
            kind: "ticket.spec",
            station: Some(before.summary.station),
            round: Some(before.summary.round),
            summary: format!("Wrote the {} of #{id}", wrote.join(" and ")),
            data: serde_json::Value::Object(data),
        },
    )?;
    let ticket = get(&tx, id)?;
    let summary = ticket.summary.clone();

    tx.commit()?;

    Ok(SpecSet {
        ticket,
        event: Some(ActivityEvent {
            activity,
            ticket: Some(summary),
        }),
    })
}

/// What [`answer`] did: the `task.answered` row, and the `job.resumed` row when the answer resumed the ticket's
/// parked job.
pub(super) struct Answered {
    pub event: ActivityEvent,
    pub resumed: Option<ActivityEvent>,
}

/// Answers a question a worker asked on a ticket, logging a `task.answered` row with the question and the answer —
/// the ticket's decisions log entry — and resuming the ticket's parked job, if it has one (design 5: the answer
/// wakes the parked job). `question` is the caller's when given, else the newest `ask` event of the ticket's jobs;
/// with neither, there is nothing to answer and it is a conflict. All in one transaction: when no seat of the
/// parked job's role is free, the answer is refused too and nothing is logged.
pub(super) fn answer(
    conn: &mut Connection,
    squad: &Squad,
    actor: Actor,
    ticket_id: i64,
    answer_text: String,
    question: Option<String>,
    now: i64,
) -> Result<Answered, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    jobs::check_pm(&tx, actor, ticket_id)?;
    let ticket = get(&tx, ticket_id)?;

    let parked = jobs::parked_job(&tx, ticket_id)?;
    if matches!(actor, Actor::Job(_)) && parked.as_ref().is_none_or(|job| job.role == Role::Pm) {
        return Err(StoreError::Conflict("there is no parked squad job to answer".into()));
    }
    if actor == Actor::User && parked.is_none() {
        return Err(StoreError::Conflict("this question has already been handled".into()));
    }

    let question = match question {
        Some(question) => Some(question),
        None => newest_ask(&tx, ticket_id, matches!(actor, Actor::Job(_)))?,
    };

    let Some(question) = question else {
        return Err(StoreError::Conflict(format!(
            "#{ticket_id} has no question to answer; a worker asks with an ask event or task_ask"
        )));
    };

    tx.execute(
        "UPDATE tickets SET updated_at = ?1 WHERE id = ?2",
        params![now, ticket_id],
    )?;

    let activity = activity::insert(
        &tx,
        now,
        &NewActivity {
            actor,
            ticket_id: Some(ticket_id),
            kind: "task.answered",
            station: Some(ticket.summary.station),
            round: Some(ticket.summary.round),
            summary: format!("Answered a question on #{ticket_id}"),
            data: serde_json::json!({ "question": question, "answer": answer_text }),
        },
    )?;
    tx.execute(
        "INSERT INTO ticket_answers(id,ticket_id,data) VALUES (?1,?2,?3)",
        params![activity.id, ticket_id, activity.data.to_string()],
    )?;

    let resumed = if let Some(job) = parked {
        let context = format!("Question: {question}\nAnswer: {answer_text}");
        tx.execute("UPDATE jobs SET resume_answer=?1 WHERE id=?2", params![context, job.id])?;
        jobs::resume(&tx, squad, actor, &job, now)?.event
    } else {
        None
    };

    let summary = get(&tx, ticket_id)?.summary;

    tx.commit()?;

    Ok(Answered {
        event: ActivityEvent {
            activity,
            ticket: Some(summary),
        },
        resumed,
    })
}

/// What [`set_route`] changed: the ticket afterwards and the `ticket.routed` row.
pub(super) struct Routed {
    pub ticket: Ticket,
    pub event: ActivityEvent,
}

/// Sets the PM's route for the ticket — the stations it will pass through, starting at the current one; empty means
/// the full train — and logs `ticket.routed` with the route.
pub(super) fn set_route(
    conn: &mut Connection,
    actor: Actor,
    id: i64,
    stations: Vec<Station>,
    now: i64,
) -> Result<Routed, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    jobs::check_pm(&tx, actor, id)?;
    let before = get(&tx, id)?;

    let route_text = serde_json::to_string(&stations).map_err(|error| StoreError::Conflict(error.to_string()))?;

    tx.execute(
        "UPDATE tickets SET route = ?1, updated_at = ?2 WHERE id = ?3",
        params![route_text, now, id],
    )?;

    let activity = activity::insert(
        &tx,
        now,
        &NewActivity {
            actor,
            ticket_id: Some(id),
            kind: "ticket.routed",
            station: Some(before.summary.station),
            round: Some(before.summary.round),
            summary: if stations.is_empty() {
                format!("Cleared the route of #{id}: the full train applies")
            } else {
                format!(
                    "Routed #{id} through {}",
                    stations
                        .iter()
                        .map(|station| station.as_str())
                        .collect::<Vec<_>>()
                        .join(" → ")
                )
            },
            data: json!({ "route": stations }),
        },
    )?;
    let ticket = get(&tx, id)?;
    let summary = ticket.summary.clone();

    tx.commit()?;

    Ok(Routed {
        ticket,
        event: ActivityEvent {
            activity,
            ticket: Some(summary),
        },
    })
}

/// The route after a move to `to`: it continues at `to` when `to` is on it, and is cleared when it is not.
fn consume_route(route: &[Station], to: Station) -> Vec<Station> {
    match route.iter().position(|station| *station == to) {
        Some(at) => route[at..].to_vec(),
        None => Vec::new(),
    }
}

/// The newest `ask` event of the ticket's jobs, as its question text; none when no job asked.
fn newest_ask(conn: &Connection, ticket_id: i64, squad_only: bool) -> Result<Option<String>, StoreError> {
    let data: Option<String> = conn
        .query_row(
            "SELECT e.data FROM job_events e JOIN jobs j ON j.id = e.job_id
             WHERE j.ticket_id = ?1 AND e.kind = 'ask' AND (CAST(?2 AS BIGINT) = 0 OR j.role <> 'pm') ORDER BY (j.state = 'parked') DESC, (j.role = 'pm' AND j.state = 'parked') DESC,e.id DESC LIMIT 1",
            params![ticket_id,i64::from(squad_only)],
            |row| row.get(0),
        )
        .optional()?;

    Ok(data.and_then(|data| {
        serde_json::from_str::<serde_json::Value>(&data)
            .ok()
            .and_then(|event| event.get("question")?.as_str().map(str::to_owned))
    }))
}

pub(super) fn spec_empty(conn: &Connection) -> Result<bool, StoreError> {
    Ok(
        conn.query_row("SELECT COUNT(*) FROM tickets WHERE station='spec'", (), |row| {
            row.get::<i64>(0)
        })? == 0,
    )
}

/// The tickets of `station`, or of every station, oldest first.
pub(super) fn list(conn: &Connection, station: Option<Station>) -> Result<Vec<TicketSummary>, StoreError> {
    let mut statement = conn.prepare(&format!(
        "SELECT {SUMMARY_COLUMNS} FROM tickets t {SUMMARY_JOIN} WHERE (t.station = ?1 OR ?1 IS NULL) ORDER BY t.id"
    ))?;

    let tickets = statement
        .query_map([station.map(Station::as_str)], |row| summary_from_row(row, 0))?
        .collect::<Result<_, _>>()?;

    Ok(tickets)
}

/// Every station in flow order with its tickets, and the newest activity id.
pub(super) fn board(conn: &Connection) -> Result<Board, StoreError> {
    let mut stations: Vec<BoardStation> = Station::ALL
        .into_iter()
        .map(|station| BoardStation {
            id: station,
            label: station.label(),
            tickets: Vec::new(),
        })
        .collect();

    for ticket in list(conn, None)? {
        // The columns were built from `Station::ALL`, so every station has one.
        if let Some(column) = stations.iter_mut().find(|column| column.id == ticket.station) {
            column.tickets.push(ticket);
        }
    }

    let cursor = conn.query_row("SELECT COALESCE(MAX(id), 0) FROM activity", (), |row| row.get(0))?;

    Ok(Board { stations, cursor })
}

/// Reads the [`SUMMARY_COLUMNS`] that start at column `offset`.
pub(super) fn summary_from_row(row: &Row<'_>, offset: usize) -> crate::db::Result<TicketSummary> {
    let id: i64 = row.get(offset)?;

    Ok(TicketSummary {
        id,
        title: row.get(offset + 1)?,
        station: parsed(row, offset + 2)?,
        round: row.get(offset + 3)?,
        updated_at: rfc3339(row.get(offset + 4)?),
        job: badge_from_row(row, offset + 5, id)?,
        pr: pr_from_row(row, offset + 12),
        project: row.get(offset + 14)?,
    })
}

/// The PR columns of [`SUMMARY_COLUMNS`]: none when the ticket has no PR.
fn pr_from_row(row: &Row<'_>, offset: usize) -> Option<PrBadge> {
    let number: Option<i64> = row.get(offset).ok()?;

    number.map(|number| PrBadge {
        number,
        url: row.get(offset + 1).unwrap_or_default(),
    })
}

/// The badge columns of [`SUMMARY_COLUMNS`] from `offset` on: none when the ticket has no job at its station.
fn badge_from_row(row: &Row<'_>, offset: usize, ticket_id: i64) -> crate::db::Result<Option<JobBadge>> {
    let Some(id) = row.get::<Option<i64>>(offset)? else {
        return Ok(None);
    };

    Ok(Some(JobBadge {
        id,
        key: JobKey {
            pm: false,
            ticket: ticket_id,
            station: parsed::<Station>(row, offset + 1)?,
            round: row.get(offset + 2)?,
            attempt: row.get(offset + 3)?,
        },
        role: parsed::<Role>(row, offset + 4)?,
        seat: row.get(offset + 5)?,
        state: parsed::<JobState>(row, offset + 6)?,
    }))
}

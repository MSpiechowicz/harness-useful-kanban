//! Jobs: dispatching one for a ticket, cancelling it, and the seats that take and finish them.
//!
//! Each mutation changes the job, bumps its ticket's `updated_at` (the card changed) and logs a `job.*` row in one
//! transaction. The row's `data` is `{"job": <the job after the change>}`.

use std::error::Error;
use std::str::FromStr;

use crate::db::{Connection, OptionalExtension, Row, TransactionBehavior};
use crate::params;
use harness_useful_kanban_protocol::runner::Limits;
use harness_useful_kanban_protocol::{
    AgentConfig, Effort, Harness, JobKey, Role, Runtime, RuntimeKind, Station, Usage,
};
use rusqlite::types::Type;
use serde_json::json;

use super::activity::{self, Actor, NewActivity};
use super::queue;
use super::tickets;
use super::{JobOutcome, JobQuery, StoreError};
use crate::model::{ActivityEvent, Job, JobPage, JobState, RoleStatus, SeatStatus, SquadStatus, rfc3339};
use crate::squad::{Squad, seat_ids};

const JOB_COLUMNS: &str = "id, ticket_id, station, role, round, attempt, seat, harness, model, state, result, \
                           created_at, started_at, finished_at, updated_at, branch, head, effort, runtime, image, agent, limits, env, usage, runner, verdict, trigger, subject, retry_of";

/// A job after a mutation, and the row that logged it (none when nothing changed).
pub(super) struct Changed {
    pub job: Job,
    pub event: Option<ActivityEvent>,
    /// The scoped MCP token minted with the job; only a claim sets it.
    pub mcp_token: Option<String>,
}

/// Reads a text column and parses it; a value the database should never hold is a conversion error.
pub(super) fn parsed<T>(row: &Row<'_>, index: usize) -> crate::db::Result<T>
where
    T: FromStr,
    T::Err: Error + Send + Sync + 'static,
{
    let text: String = row.get(index)?;

    text.parse().map_err(|error| {
        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
            index,
            Type::Text,
            Box::new(error),
        ))
    })
}

fn job_from_row(row: &Row<'_>) -> crate::db::Result<Job> {
    let ticket_id: i64 = row.get(1)?;
    let station: Station = parsed(row, 2)?;
    let role: Role = parsed(row, 3)?;
    let round: i64 = row.get(4)?;
    let attempt: i64 = row.get(5)?;
    let started_at: Option<i64> = row.get(12)?;
    let finished_at: Option<i64> = row.get(13)?;
    let effort: Option<String> = row.get(17)?;
    let agent: String = row.get(20)?;
    let limits: String = row.get(21)?;
    let env: String = row.get(22)?;
    let usage: Option<String> = row.get(23)?;
    let runner: Option<String> = row.get(24)?;

    let usage: Option<Usage> = usage
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(|error| {
            crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                23,
                Type::Text,
                Box::new(error),
            ))
        })?;

    let agent: AgentConfig = serde_json::from_str(&agent).map_err(|error| {
        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
            20,
            Type::Text,
            Box::new(error),
        ))
    })?;
    let limits: Limits = serde_json::from_str(&limits).map_err(|error| {
        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
            21,
            Type::Text,
            Box::new(error),
        ))
    })?;
    let env: std::collections::BTreeMap<String, String> = serde_json::from_str(&env).map_err(|error| {
        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
            22,
            Type::Text,
            Box::new(error),
        ))
    })?;

    Ok(Job {
        id: row.get(0)?,
        trigger: row.get(26)?,
        subject: row.get(27)?,
        retry_of: row.get(28)?,
        key: JobKey {
            pm: role == Role::Pm,
            ticket: ticket_id,
            station,
            round,
            attempt,
        },
        ticket_id,
        station,
        role,
        round,
        attempt,
        seat: row.get(6)?,
        harness: row.get(7)?,
        model: row.get(8)?,
        effort: effort
            .map(|text| {
                text.parse().map_err(|error| {
                    crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                        17,
                        Type::Text,
                        Box::new(error),
                    ))
                })
            })
            .transpose()?,
        runtime: parsed(row, 18)?,
        image: row.get(19)?,
        agent,
        limits,
        env,
        state: parsed(row, 9)?,
        result: row.get(10)?,
        verdict: row.get(25)?,
        branch: row.get(15)?,
        head: row.get(16)?,
        usage,
        runner,
        waiting: None,
        created_at: rfc3339(row.get(11)?),
        started_at: started_at.map(rfc3339),
        finished_at: finished_at.map(rfc3339),
        updated_at: rfc3339(row.get(14)?),
    })
}

pub(super) fn get(conn: &Connection, id: i64) -> Result<Job, StoreError> {
    conn.query_row(
        &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1"),
        [id],
        job_from_row,
    )
    .optional()?
    .ok_or(StoreError::NotFound)
}

/// The branch of the ticket's newest finished job that has one, with its head commit: what approving the ticket on
/// the board merges. None when no job of the ticket finished with a branch.
pub(super) fn mergeable_branch(
    conn: &Connection,
    ticket_id: i64,
) -> Result<Option<(String, Option<String>)>, StoreError> {
    conn.query_row(
        "SELECT branch, head FROM jobs WHERE ticket_id = ?1 AND role <> 'pm' AND state = 'done' AND branch IS NOT NULL
         ORDER BY id DESC LIMIT 1",
        [ticket_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
    .map_err(StoreError::from)
}

/// Recheck the token's authority under the mutation lock. A human may have cancelled
/// this turn since MCP read the job, especially while the forge was opening a PR.
pub(super) fn check_pm(conn: &Connection, actor: Actor, ticket: i64) -> Result<(), StoreError> {
    if let Actor::Job(id) = actor {
        let job = get(conn, id)?;
        if job.ticket_id != ticket || job.role != Role::Pm || job.state != JobState::Running {
            return Err(StoreError::Conflict(
                "the PM turn is no longer active on this ticket".into(),
            ));
        }
    }
    Ok(())
}

/// Each track holds at most one open job on this ticket.
pub(super) fn open_job(conn: &Connection, ticket_id: i64, pm: bool) -> Result<Option<Job>, StoreError> {
    let job = conn
        .query_row(
            &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE ticket_id = ?1 AND (role = 'pm') = (CAST(?2 AS BIGINT) = 1) AND state IN ('queued','running','parked')"),
            params![ticket_id, i64::from(pm)],
            job_from_row,
        )
        .optional()?;

    Ok(job)
}

/// The ticket's parked job, if it has one.
pub(super) fn parked_job(conn: &Connection, ticket_id: i64) -> Result<Option<Job>, StoreError> {
    let job = conn
        .query_row(
            &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE ticket_id = ?1 AND state = 'parked' ORDER BY (role = 'pm') DESC LIMIT 1"),
            [ticket_id],
            job_from_row,
        )
        .optional()?;

    Ok(job)
}

/// Parks a running job and logs `job.parked`, inside the caller's transaction: the seat is freed (design 6), so
/// another job of the role can take it while this one waits for the PM's answer. Only a running job parks.
pub(super) fn park(conn: &Connection, actor: Actor, job: &Job, now: i64) -> Result<Changed, StoreError> {
    if job.state != JobState::Running {
        return Err(StoreError::Conflict(format!(
            "{} is {}, not running",
            job.key,
            job.state.as_str()
        )));
    }

    conn.execute(
        "UPDATE jobs SET state = 'parked', turn='asking', seat = NULL, updated_at = ?1 WHERE id = ?2",
        params![now, job.id],
    )?;

    let parked = get(conn, job.id)?;
    let event = record(
        conn,
        actor,
        "job.parked",
        &parked,
        format!("Parked {} — waiting for the PM's answer", parked.key),
        now,
    )?;

    Ok(Changed {
        job: parked,
        event: Some(event),
        mcp_token: None,
    })
}

/// Resumes a parked job on a free seat of its role and logs `job.resumed`, inside the caller's transaction
/// (design 5: the parked job resumes in its own session when the answer arrives — the runner-side session
/// save/restore is v2; here the job simply runs again on its seat). A job that is not parked, or whose role has
/// no free seat, is a conflict.
pub(super) fn resume(
    conn: &Connection,
    squad: &Squad,
    actor: Actor,
    job: &Job,
    now: i64,
) -> Result<Changed, StoreError> {
    if job.state != JobState::Parked {
        return Err(StoreError::Conflict(format!(
            "{} is {}, not parked",
            job.key,
            job.state.as_str()
        )));
    }

    let busy: Vec<String> = conn
        .prepare("SELECT seat FROM jobs WHERE state = 'running' AND seat IS NOT NULL")?
        .query_map((), |row| row.get(0))?
        .collect::<Result<_, _>>()?;

    let Some(seat) = seat_ids(job.role, squad.role(job.role).seats).find(|seat| !busy.contains(seat)) else {
        return Err(StoreError::Conflict(format!(
            "no {} seat is free to resume {}; cancel the job on it first",
            job.role.as_str(),
            job.key
        )));
    };

    // If the process already exited, a runner has to claim the answered job again.
    conn.execute(
        "UPDATE jobs SET state = CASE WHEN turn='released' THEN 'queued' ELSE 'running' END,
         seat = CASE WHEN turn='released' THEN NULL ELSE ?1 END, updated_at = ?2 WHERE id = ?3",
        params![seat, now, job.id],
    )?;

    let resumed = get(conn, job.id)?;
    let event = record(
        conn,
        actor,
        "job.resumed",
        &resumed,
        if resumed.state == JobState::Queued {
            format!("Queued {} to resume after the answer", resumed.key)
        } else {
            format!("Resumed {} on {seat} after the answer", resumed.key)
        },
        now,
    )?;

    Ok(Changed {
        job: resumed,
        event: Some(event),
        mcp_token: None,
    })
}

/// A page of jobs newest first, from below `before`, for one ticket or all, in one state or any.
pub(super) fn page(conn: &Connection, query: JobQuery) -> Result<JobPage, StoreError> {
    let mut statement = conn.prepare(&format!(
        "SELECT {JOB_COLUMNS} FROM jobs
         WHERE (id < ?1 OR ?1 IS NULL) AND (ticket_id = ?2 OR ?2 IS NULL) AND (state = ?3 OR ?3 IS NULL)
         ORDER BY id DESC LIMIT ?4"
    ))?;

    // One row more than the page tells whether there is a next page.
    let mut items: Vec<Job> = statement
        .query_map(
            params![
                query.before,
                query.ticket,
                query.state.map(JobState::as_str),
                (query.limit + 1) as i64
            ],
            job_from_row,
        )?
        .collect::<Result<_, _>>()?;

    let next_before = if items.len() > query.limit {
        items.truncate(query.limit);
        items.last().map(|last| last.id)
    } else {
        None
    };

    Ok(JobPage { items, next_before })
}

/// Queues a job for the ticket at its current station, on what the role runs on: its harness, model, effort, runtime
/// and agent config, all copied into the job so a later config change does not move what is already queued. `role` is
/// the station's default role (backend for dev) unless the caller picks another role that serves the station (the
/// frontend for dev).
pub(super) fn dispatch(
    conn: &mut Connection,
    squad: &Squad,
    actor: Actor,
    ticket_id: i64,
    role: Option<Role>,
    now: i64,
) -> Result<Changed, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let job = enqueue(&tx, squad, actor, ticket_id, Dispatch::Station(role), now)?;
    tx.commit()?;
    Ok(job)
}

/// The watcher chooses the subject under the same write lock that creates the job.
pub(super) struct Wake {
    pub trigger: &'static str,
    pub subject: Option<i64>,
    pub retry_of: Option<i64>,
}

pub(super) enum Dispatch {
    Station(Option<Role>),
    Pm(Wake),
    FixCi,
}

pub(super) fn enqueue(
    tx: &Connection,
    squad: &Squad,
    actor: Actor,
    ticket_id: i64,
    dispatch: Dispatch,
    now: i64,
) -> Result<Changed, StoreError> {
    check_pm(tx, actor, ticket_id)?;
    let ticket = tickets::get(tx, ticket_id)?.summary;
    let station = ticket.station;

    let (role, wake, repair) = match dispatch {
        Dispatch::Station(role) => (role, None, false),
        Dispatch::Pm(wake) => (Some(Role::Pm), Some(wake), false),
        Dispatch::FixCi if station == Station::AwaitingApproval => (Some(Role::Backend), None, true),
        Dispatch::FixCi => return Err(StoreError::Conflict("Ticket is no longer awaiting approval".into())),
    };
    let role = match role {
        Some(role) => {
            if (!repair && role != Role::Pm && !role.serves(station))
                || matches!(station, Station::Done | Station::Cancelled)
            {
                return Err(StoreError::Conflict(format!(
                    "the {role} role does not work the {} station",
                    station.label()
                )));
            }

            role
        }
        None => {
            let Some(role) = Role::for_station(station) else {
                let worked: Vec<&str> = Station::ALL
                    .iter()
                    .filter(|station| Role::for_station(**station).is_some())
                    .map(|station| station.as_str())
                    .collect();

                return Err(StoreError::Conflict(format!(
                    "the {} station has no role to run a job; jobs run at {}",
                    station.label(),
                    worked.join(", ")
                )));
            };

            role
        }
    };

    if let Some(open) = open_job(tx, ticket_id, role == Role::Pm)? {
        return Err(StoreError::Conflict(format!(
            "#{ticket_id} already has the open job {} ({})",
            open.key,
            open.state.as_str()
        )));
    }

    let attempt: i64 = tx.query_row(
        "SELECT COALESCE(MAX(attempt), 0) + 1 FROM jobs WHERE ticket_id = ?1 AND station = ?2 AND round = ?3 AND (role = 'pm') = (CAST(?4 AS BIGINT) = 1)",
        params![ticket_id, station.as_str(), ticket.round,i64::from(role == Role::Pm)],
        |row| row.get(0),
    )?;

    let trigger = if role == Role::Pm {
        Some(wake.as_ref().map_or(
            if station == Station::Backlog {
                "intake"
            } else {
                "review"
            },
            |wake| wake.trigger,
        ))
    } else {
        None
    };

    let config = squad.role(role);
    let image = match &config.runtime {
        Runtime::Process => None,
        Runtime::Docker { image } => Some(image.as_str()),
    };

    let agent = serde_json::to_string(&config.agent)
        .map_err(|error| StoreError::Conflict(format!("cannot store the {role} agent config: {error}")))?;

    let limits = serde_json::to_string(&config.limits)
        .map_err(|error| StoreError::Conflict(format!("cannot store the {role} limits: {error}")))?;

    let env = serde_json::to_string(&config.env)
        .map_err(|error| StoreError::Conflict(format!("cannot store the {role} secret references: {error}")))?;

    tx.execute(
        "INSERT INTO jobs (ticket_id, station, role, round, attempt, harness, model, effort, runtime, image, agent,
                           state, created_at, updated_at, limits, env, trigger, subject, retry_of)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'queued', ?12, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            ticket_id,
            station.as_str(),
            role.as_str(),
            ticket.round,
            attempt,
            config.harness.as_str(),
            config.model,
            config.effort.map(Effort::as_str),
            config.runtime.kind().as_str(),
            image,
            agent,
            now,
            limits,
            env,
            trigger,
            wake.as_ref().and_then(|w| w.subject),
            wake.and_then(|w| w.retry_of)
        ],
    )?;

    let job = get(tx, tx.last_insert_rowid())?;
    let event = record(
        tx,
        actor,
        "job.queued",
        &job,
        format!("Queued {} for the {role}", job.key),
        now,
    )?;

    Ok(Changed {
        job,
        event: Some(event),
        mcp_token: None,
    })
}

/// Cancels a queued or running job. One that is cancelled already stays so and logs nothing; a finished one is a
/// conflict.
pub(super) fn cancel_job(conn: &mut Connection, actor: Actor, id: i64, now: i64) -> Result<Changed, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let job = get(&tx, id)?;

    match job.state {
        JobState::Cancelled => Ok(Changed {
            job,
            event: None,
            mcp_token: None,
        }),
        JobState::Done | JobState::Failed => Err(StoreError::Conflict(format!(
            "{} is {} and cannot be cancelled",
            job.key,
            job.state.as_str()
        ))),
        JobState::Queued | JobState::Running | JobState::Parked => {
            let cancelled = cancel(&tx, actor, &job, now)?;

            tx.commit()?;

            Ok(cancelled)
        }
    }
}

/// Cancels an open job and logs `job.cancelled`, inside the caller's transaction. Its seat is free from then on.
pub(super) fn cancel(conn: &Connection, actor: Actor, job: &Job, now: i64) -> Result<Changed, StoreError> {
    conn.execute(
        "UPDATE jobs SET state = 'cancelled', finished_at = ?1, updated_at = ?1 WHERE id = ?2",
        params![now, job.id],
    )?;

    let cancelled = get(conn, job.id)?;
    let event = record(
        conn,
        actor,
        "job.cancelled",
        &cancelled,
        format!("Cancelled {}", cancelled.key),
        now,
    )?;

    Ok(Changed {
        job: cancelled,
        event: Some(event),
        mcp_token: None,
    })
}

/// A queued job, with what a runner must offer to take it.
pub(super) struct Queued {
    pub id: i64,
    pub ticket_id: i64,
    pub role: Role,
    pub harness: String,
    pub runtime: RuntimeKind,
}

/// The seats a running job holds.
pub(super) fn busy_seats(conn: &Connection) -> Result<Vec<String>, StoreError> {
    Ok(conn
        .prepare("SELECT seat FROM jobs WHERE state = 'running' AND seat IS NOT NULL")?
        .query_map((), |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

/// The queued jobs in the order they are handed out: a job of a ticket already in flight (rework) before a new
/// ticket, oldest first within each group.
pub(super) fn queued(conn: &Connection) -> Result<Vec<Queued>, StoreError> {
    Ok(conn
        .prepare(
            "SELECT id, ticket_id, role, harness, runtime FROM jobs
             WHERE state = 'queued'
             ORDER BY (turn = 'released' AND turn IS NOT NULL) DESC, EXISTS(SELECT 1 FROM jobs other WHERE other.ticket_id = jobs.ticket_id AND other.role <> 'pm' AND other.id != jobs.id) DESC, id",
        )?
        .query_map((), |row| {
            Ok(Queued {
                id: row.get(0)?,
                ticket_id: row.get(1)?,
                role: parsed(row, 2)?,
                harness: row.get(3)?,
                runtime: parsed(row, 4)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}

/// Starts the queued job that the runner can run (its harness and runtime are offered) and whose role has a free
/// seat, in queue order (design 5): a job of a ticket already in flight (rework) before a new ticket, oldest first
/// within each group. An answered job whose agent left gets the next available seat first.
pub(super) fn claim_next(
    conn: &mut Connection,
    squad: &Squad,
    harnesses: &[Harness],
    runtimes: &[RuntimeKind],
    labels: &[String],
    runner: Option<&str>,
    now: i64,
) -> Result<Option<Changed>, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let busy = busy_seats(&tx)?;

    let next = queued(&tx)?.into_iter().find_map(|job| {
        let requires = &squad.role(job.role).requires;

        if !queue::fits(harnesses, runtimes, labels, &job, requires) {
            return None;
        }

        let seat = seat_ids(job.role, squad.role(job.role).seats).find(|seat| !busy.contains(seat))?;

        Some((job.id, job.ticket_id, seat, job.role))
    });

    let Some((id, ticket_id, seat, role)) = next else {
        return Ok(None);
    };

    // A worker can still own the ticket worktree when the PM takes a question.
    let branch = if role == Role::Pm {
        format!("kanban-pm/{ticket_id}/{id}")
    } else {
        format!("kanban/{ticket_id}")
    };

    tx.execute(
        "UPDATE jobs SET state = 'running', turn=NULL, seat = ?1, branch = ?2, runner = ?3, started_at = ?4, updated_at = ?4 WHERE id = ?5",
        params![seat,branch,runner,now,id],
    )?;

    let job = get(&tx, id)?;
    let event = record(
        &tx,
        Actor::Runner,
        "job.started",
        &job,
        format!("Started {} on {seat}", job.key),
        now,
    )?;
    // The job's scoped MCP token, minted in the same transaction (design 6).
    tx.execute("DELETE FROM job_tokens WHERE job_id=?1", [id])?;
    let mcp_token = super::job_tokens::mint(&tx, id, now)?;

    tx.commit()?;

    Ok(Some(Changed {
        job,
        event: Some(event),
        mcp_token: Some(mcp_token),
    }))
}

pub(super) struct Finished {
    pub job: Job,
    pub report: ActivityEvent,
    pub event: ActivityEvent,
}

/// Ends a running job as done or failed, logged as `actor`'s doing (the runner reports through the socket, an agent
/// through MCP's `task_done`).
pub(super) fn finish_as(
    conn: &mut Connection,
    actor: Actor,
    id: i64,
    verdict: Option<&str>,
    outcome: JobOutcome,
    now: i64,
) -> Result<Finished, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let running = get(&tx, id)?;

    if running.state != JobState::Running {
        return Err(StoreError::Conflict(format!(
            "{} is {}, not running",
            running.key,
            running.state.as_str()
        )));
    }

    let finished = settle(&tx, actor, &running, verdict, outcome, now)?;

    tx.commit()?;

    Ok(finished)
}

/// Fails the running jobs among `ids` (every running job when `ids` is none) with `message`, logged as the daemon's
/// doing. A job that is not running any more is left as it is.
pub(super) fn fail_running(
    conn: &mut Connection,
    ids: Option<&[i64]>,
    message: &str,
    now: i64,
) -> Result<Vec<Finished>, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    // Parked jobs survive losing a runner. Their next answer must start a fresh turn.
    if let Some(ids) = ids {
        for id in ids {
            tx.execute("UPDATE jobs SET turn='released' WHERE id=?1 AND state='parked'", [*id])?;
        }
    } else {
        tx.execute("UPDATE jobs SET turn='released' WHERE state='parked'", ())?;
    }

    let running: Vec<Job> = tx
        .prepare(&format!(
            "SELECT {JOB_COLUMNS} FROM jobs WHERE state = 'running' ORDER BY id"
        ))?
        .query_map((), job_from_row)?
        .collect::<Result<_, _>>()?;

    let mut failed = Vec::new();

    for job in running.iter().filter(|job| ids.is_none_or(|ids| ids.contains(&job.id))) {
        let outcome = JobOutcome::Failed {
            message: message.to_owned(),
        };

        failed.push(settle(&tx, Actor::Daemon, job, None, outcome, now)?);
    }

    tx.commit()?;

    Ok(failed)
}

/// Ends the running job as `outcome` says and logs `job.done` or `job.failed`, inside the caller's transaction.
fn settle(
    conn: &Connection,
    actor: Actor,
    running: &Job,
    verdict: Option<&str>,
    outcome: JobOutcome,
    now: i64,
) -> Result<Finished, StoreError> {
    let (state, kind, result, head, usage, summary) = match outcome {
        JobOutcome::Done { summary, usage, .. } if running.role == Role::Pm && pm_blocked(&summary) => (
            JobState::Failed,
            "job.failed",
            summary,
            None,
            usage,
            format!("{} blocked", running.key),
        ),
        JobOutcome::Done { summary, head, usage } => (
            JobState::Done,
            "job.done",
            summary,
            Some(head),
            usage,
            format!("Finished {}", running.key),
        ),
        JobOutcome::Failed { message } => (
            JobState::Failed,
            "job.failed",
            message,
            None,
            None,
            format!("{} failed", running.key),
        ),
    };

    if running.is_ci_fix()
        && let Some(commit) = &head
    {
        conn.execute(
            "UPDATE prs SET head=?1,updated_at=?2 WHERE ticket_id=?3 AND state='open'",
            params![commit, now, running.ticket_id],
        )?;
    }
    let verdict = verdict.or_else(|| {
        if state == JobState::Done {
            summary_verdict(&result)
        } else {
            None
        }
    });

    conn.execute(
        "UPDATE jobs SET verdict = ?7, state = ?1, result = ?2, head = ?3, usage = ?4, finished_at = ?5, updated_at = ?5 WHERE id = ?6",
        params![
            state.as_str(),
            result,
            head,
            usage.map(|usage| serde_json::to_string(&usage).expect("usage serializes")),
            now,
            running.id,
            verdict
        ],
    )?;

    let job = get(conn, running.id)?;
    let body: String = result.chars().take(crate::validate::MAX_DESCRIPTION_CHARS).collect();
    let body = if body.is_empty() { &summary } else { &body };
    let report = super::comments::insert(
        conn,
        Actor::Job(job.id),
        job.ticket_id,
        Some(job.id),
        body,
        now,
        "report",
    )?
    .event;
    let event = record(conn, actor, kind, &job, summary, now)?;

    Ok(Finished { job, event, report })
}

/// Every role in flow order with its seats, the job running on each and the count of jobs waiting.
pub(super) fn squad_status(conn: &Connection, squad: &Squad) -> Result<SquadStatus, StoreError> {
    let running: Vec<Job> = conn
        .prepare(&format!(
            "SELECT {JOB_COLUMNS} FROM jobs WHERE state = 'running' ORDER BY id"
        ))?
        .query_map((), job_from_row)?
        .collect::<Result<_, _>>()?;

    let waiting: Vec<(String, i64)> = conn
        .prepare("SELECT role, COUNT(*) FROM jobs WHERE state = 'queued' GROUP BY role")?
        .query_map((), |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;

    let roles = Role::ALL
        .into_iter()
        .map(|role| {
            let config = squad.role(role);

            let seats = seat_ids(role, config.seats)
                .map(|id| {
                    let job = running.iter().find(|job| job.seat.as_deref() == Some(&id)).cloned();

                    SeatStatus { id, job }
                })
                .collect();

            let queued = waiting
                .iter()
                .find(|(name, _)| name == role.as_str())
                .map_or(0, |(_, count)| *count);

            RoleStatus {
                role,
                stations: role.station().into_iter().collect(),
                harness: config.harness.as_str().to_owned(),
                model: config.model.clone(),
                effort: config.effort,
                runtime: config.runtime.kind(),
                image: match &config.runtime {
                    Runtime::Process => None,
                    Runtime::Docker { image } => Some(image.clone()),
                },
                agent: config.agent.clone(),
                requires: config.requires.clone(),
                limits: config.limits,
                env: config.env.clone(),
                seats,
                queued,
            }
        })
        .collect();

    Ok(SquadStatus { roles })
}

/// Bumps the job's ticket and appends the `job.*` row for the job as it is now.
pub(super) fn record(
    conn: &Connection,
    actor: Actor,
    kind: &'static str,
    job: &Job,
    summary: String,
    now: i64,
) -> Result<ActivityEvent, StoreError> {
    conn.execute(
        "UPDATE tickets SET updated_at = ?1 WHERE id = ?2",
        params![now, job.ticket_id],
    )?;

    let activity = activity::insert(
        conn,
        now,
        &NewActivity {
            actor,
            ticket_id: Some(job.ticket_id),
            kind,
            station: Some(job.station),
            round: Some(job.round),
            summary,
            data: json!({ "job": job }),
        },
    )?;

    Ok(ActivityEvent {
        activity,
        ticket: Some(tickets::get(conn, job.ticket_id)?.summary),
    })
}

/// Accept plain and Markdown handoffs, including a heading on its own line.
pub(super) fn pm_blocked(summary: &str) -> bool {
    let mut lines = summary
        .lines()
        .map(|line| line.trim_matches(|c: char| c.is_whitespace() || matches!(c, '#' | '*' | '_' | '-' | '`')))
        .filter(|line| !line.is_empty());
    while let Some(line) = lines.next() {
        let (label, value) = line.split_once(':').unwrap_or((line, ""));
        if label.trim_end_matches(['*', '_', ' ']).eq_ignore_ascii_case("outcome") {
            let value = value.trim_matches(['*', '_', ' ', '`']);
            let value = if value.is_empty() {
                lines.next().unwrap_or_default()
            } else {
                value
            };
            return value.trim_end_matches('.').eq_ignore_ascii_case("blocked");
        }
    }
    false
}

#[test]
fn blocked_requires_an_explicit_outcome() {
    for text in ["**Outcome:** blocked", "Outcome: **Blocked**", "## Outcome\n\nBlocked."] {
        assert!(pm_blocked(text));
    }
    for text in [
        "previously blocked",
        "Outcome: complete\nEvidence: blocked",
        "Outcome: blocked yesterday",
    ] {
        assert!(!pm_blocked(text));
    }
}

/// Only the closing line counts, so a verdict quoted earlier in the report cannot advance a ticket.
fn summary_verdict(summary: &str) -> Option<&'static str> {
    let line = summary.lines().rev().find(|line| !line.trim().is_empty())?;
    let line = line.trim_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '_'));

    let (label, value) = line.split_once(':')?;
    if !label.eq_ignore_ascii_case("verdict") {
        return None;
    }

    ["pass", "changes"]
        .into_iter()
        .find(|candidate| value.trim().eq_ignore_ascii_case(candidate))
}

#[test]
fn only_a_verdict_on_the_last_nonempty_line_counts() {
    assert_eq!(summary_verdict("Result\n **VERDICT: PASS** \n \n"), Some("pass"));
    assert_eq!(summary_verdict("Verdict: pass\n_Verdict: Changes_"), Some("changes"));
    assert_eq!(summary_verdict("Verdict: pass\nMore text"), None);
    assert_eq!(summary_verdict("Verdict: passed"), None);
    assert_eq!(summary_verdict("  "), None);
}

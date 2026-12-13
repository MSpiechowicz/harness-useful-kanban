//! Comments on tickets: written in one transaction with their `comment.created` activity row, read oldest first.

use crate::db::{Connection, Row, TransactionBehavior};
use crate::params;
use serde_json::json;

use super::activity::{self, Actor, NewActivity};
use super::{StoreError, jobs, tickets};
use crate::model::{ActivityEvent, Comment, CommentPage, JobState, rfc3339};

/// The most comments one job's agent may write; user and board comments (no job) are not counted.
pub const MAX_COMMENTS_PER_JOB: i64 = 200;

const COMMENT_COLUMNS: &str = "id, ticket_id, at, actor, job_id, body, kind";

/// A comment just written and the activity row that logs it.
pub(super) struct Created {
    pub comment: Comment,
    pub event: ActivityEvent,
}

/// Stores a comment on the ticket and logs `comment.created` with the comment's id (never its body), at the ticket's
/// station and round. The ticket's `updated_at` stays. A missing ticket is [`StoreError::NotFound`].
///
/// A comment written for a job is checked in the same transaction: the job must belong to the ticket and still be
/// running, and it may not already have [`MAX_COMMENTS_PER_JOB`] comments, else [`StoreError::Conflict`].
pub(super) fn create(
    conn: &mut Connection,
    actor: Actor,
    ticket_id: i64,
    job_id: Option<i64>,
    body: &str,
    now: i64,
    kind: &str,
) -> Result<Created, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(job_id) = job_id {
        let job = jobs::get(&tx, job_id)?;

        if job.ticket_id != ticket_id {
            return Err(StoreError::Conflict(format!(
                "{} is not a job of ticket {ticket_id}",
                job.key
            )));
        }

        if job.state != JobState::Running {
            return Err(StoreError::Conflict(format!(
                "{} is {}, not running",
                job.key,
                job.state.as_str()
            )));
        }

        // The job's comments are all on its ticket, so the `comments_ticket` index bounds the count to that ticket.
        let written: i64 = tx.query_row(
            "SELECT COUNT(*) FROM comments WHERE ticket_id = ?1 AND job_id = ?2",
            params![ticket_id, job_id],
            |row| row.get(0),
        )?;

        if written >= MAX_COMMENTS_PER_JOB {
            return Err(StoreError::Conflict(format!(
                "{} already wrote {MAX_COMMENTS_PER_JOB} comments, the most a job may",
                job.key
            )));
        }
    }

    let created = insert(&tx, actor, ticket_id, job_id, body, now, kind)?;
    tx.commit()?;
    Ok(created)
}

/// Closing reports and watcher stops already hold the write lock and do not spend the agent's comment quota.
pub(super) fn insert(
    tx: &Connection,
    actor: Actor,
    ticket_id: i64,
    job_id: Option<i64>,
    body: &str,
    now: i64,
    kind: &str,
) -> Result<Created, StoreError> {
    let ticket = tickets::get(tx, ticket_id)?;
    tx.execute(
        "INSERT INTO comments (ticket_id, at, actor, job_id, body, kind) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![ticket_id, now, actor.label(), job_id, body, kind],
    )?;
    let id = tx.last_insert_rowid();

    let activity = activity::insert(
        tx,
        now,
        &NewActivity {
            actor,
            ticket_id: Some(ticket_id),
            kind: "comment.created",
            station: Some(ticket.summary.station),
            round: Some(ticket.summary.round),
            summary: if kind == "pm_note" {
                format!("PM note on #{ticket_id}")
            } else {
                format!("Commented on #{ticket_id}")
            },
            data: json!({ "comment_id": id }),
        },
    )?;

    Ok(Created {
        comment: Comment {
            kind: kind.to_owned(),
            id,
            ticket_id,
            at: rfc3339(now),
            actor: actor.label(),
            job_id,
            body: body.to_owned(),
        },
        event: ActivityEvent {
            activity,
            ticket: Some(ticket.summary),
        },
    })
}

/// A page of the ticket's comments, oldest first, after `after`. The ticket must exist.
pub(super) fn page(
    conn: &Connection,
    ticket_id: i64,
    after: Option<i64>,
    limit: usize,
) -> Result<CommentPage, StoreError> {
    tickets::get(conn, ticket_id)?;

    let mut statement = conn.prepare(&format!(
        "SELECT {COMMENT_COLUMNS} FROM comments WHERE ticket_id = ?1 AND id > ?2 ORDER BY id LIMIT ?3"
    ))?;

    // One row more than the page tells whether there is a next page.
    let mut items: Vec<Comment> = statement
        .query_map(
            params![ticket_id, after.unwrap_or(0), (limit + 1) as i64],
            comment_from_row,
        )?
        .collect::<Result<_, _>>()?;

    let next_after = if items.len() > limit {
        items.truncate(limit);
        items.last().map(|last| last.id)
    } else {
        None
    };

    Ok(CommentPage { items, next_after })
}

fn comment_from_row(row: &Row<'_>) -> crate::db::Result<Comment> {
    Ok(Comment {
        id: row.get(0)?,
        ticket_id: row.get(1)?,
        at: rfc3339(row.get(2)?),
        actor: row.get(3)?,
        job_id: row.get(4)?,
        body: row.get(5)?,
        kind: row.get(6)?,
    })
}

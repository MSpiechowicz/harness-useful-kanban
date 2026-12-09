//! What a running job's agent did: appended while the job runs, read back oldest first.
//!
//! The rows are not part of the activity log: there are many, and a job's log is capped. An event is at most
//! [`MAX_EVENT_BYTES`] as JSON (longer text is cut), a job keeps at most [`MAX_EVENTS_PER_JOB`] events, and the first one
//! over the cap is replaced by one note that the log was cut.

use crate::db::{Connection, Row};
use crate::params;
use harness_useful_kanban_protocol::JobEvent;
use rusqlite::types::Type;

use super::StoreError;
use super::jobs;
use crate::model::{JobEventNotice, JobEventPage, JobEventRow, JobState, rfc3339};

/// The largest event stored, as JSON in bytes.
pub const MAX_EVENT_BYTES: usize = 16 * 1024;

/// The most events a job keeps, not counting the note that the log was cut.
pub const MAX_EVENTS_PER_JOB: i64 = 5000;

const EVENT_COLUMNS: &str = "id, job_id, at, kind, data";

/// Appends the event of a running job. None when the job is not running (a late event of a cancelled job) or its log
/// is full.
pub(super) fn append(
    conn: &Connection,
    job_id: i64,
    event: JobEvent,
    now: i64,
) -> Result<Option<JobEventNotice>, StoreError> {
    let job = jobs::get(conn, job_id)?;

    if job.state != JobState::Running {
        return Ok(None);
    }

    let stored: i64 = conn.query_row("SELECT COUNT(*) FROM job_events WHERE job_id = ?1", [job_id], |row| {
        row.get(0)
    })?;

    let event = if stored < MAX_EVENTS_PER_JOB {
        fit(event)
    } else if stored == MAX_EVENTS_PER_JOB {
        JobEvent::Progress {
            text: "log truncated: this job sent more events than the board keeps".to_owned(),
        }
    } else {
        return Ok(None);
    };

    let data = serde_json::to_string(&event).map_err(|error| crate::db::Error::Conversion(error.to_string()))?;

    conn.execute(
        "INSERT INTO job_events (job_id, at, kind, data) VALUES (?1, ?2, ?3, ?4)",
        params![job_id, now, event.kind(), data],
    )?;

    let id = conn.last_insert_rowid();
    let row = conn.query_row(
        &format!("SELECT {EVENT_COLUMNS} FROM job_events WHERE id = ?1"),
        [id],
        row_from_row,
    )?;

    Ok(Some(JobEventNotice {
        row,
        ticket_id: job.ticket_id,
    }))
}

/// A page of a job's events oldest first, after `after`. A missing job is [`StoreError::NotFound`].
pub(super) fn page(
    conn: &Connection,
    job_id: i64,
    after: Option<i64>,
    limit: usize,
) -> Result<JobEventPage, StoreError> {
    jobs::get(conn, job_id)?;

    let mut statement = conn.prepare(&format!(
        "SELECT {EVENT_COLUMNS} FROM job_events WHERE job_id = ?1 AND id > ?2 ORDER BY id LIMIT ?3"
    ))?;

    // One row more than the page tells whether there is a next page.
    let mut items: Vec<JobEventRow> = statement
        .query_map(params![job_id, after.unwrap_or(0), (limit + 1) as i64], row_from_row)?
        .collect::<Result<_, _>>()?;

    let next_after = if items.len() > limit {
        items.truncate(limit);
        items.last().map(|last| last.id)
    } else {
        None
    };

    Ok(JobEventPage { items, next_after })
}

fn row_from_row(row: &Row<'_>) -> crate::db::Result<JobEventRow> {
    let data: String = row.get(4)?;

    Ok(JobEventRow {
        id: row.get(0)?,
        job_id: row.get(1)?,
        at: rfc3339(row.get(2)?),
        kind: row.get(3)?,
        data: serde_json::from_str(&data).map_err(|error| {
            crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                4,
                Type::Text,
                Box::new(error),
            ))
        })?,
    })
}

/// The event, with its text cut until it is at most [`MAX_EVENT_BYTES`] as JSON.
fn fit(mut event: JobEvent) -> JobEvent {
    let mut limit = MAX_EVENT_BYTES;

    while serialized_len(&event) > MAX_EVENT_BYTES && limit > 1 {
        limit /= 2;
        cut_text(&mut event, limit);
    }

    event
}

fn serialized_len(event: &JobEvent) -> usize {
    serde_json::to_string(event).map_or(usize::MAX, |json| json.len())
}

/// Cuts every text of the event to at most `limit` bytes, at a character boundary.
fn cut_text(event: &mut JobEvent, limit: usize) {
    match event {
        JobEvent::Progress { text } | JobEvent::Message { text } => cut(text, limit),
        JobEvent::Tool { name, detail } => {
            cut(name, limit);
            cut(detail, limit);
        }
        JobEvent::Ask { question } => cut(question, limit),
        JobEvent::Usage { .. } => {}
    }
}

fn cut(text: &mut String, limit: usize) {
    if text.len() <= limit {
        return;
    }

    let mut end = limit;

    while !text.is_char_boundary(end) {
        end -= 1;
    }

    text.truncate(end);
}

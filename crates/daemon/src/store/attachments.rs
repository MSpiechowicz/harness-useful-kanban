//! Images uploaded for tickets: the bytes with their type, written once and read by id.

use crate::db::{Connection, OptionalExtension};
use crate::params;

use super::StoreError;
use crate::model::{Attachment, AttachmentInfo, attachment_url};

/// Stores an image and says where it is served. The caller has checked the type and the size.
pub(super) fn create(
    conn: &Connection,
    content_type: &str,
    data: Vec<u8>,
    now: i64,
) -> Result<AttachmentInfo, StoreError> {
    let size = data.len() as i64;

    conn.execute(
        "INSERT INTO attachments (content_type, size, data, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![content_type, size, data, now],
    )?;
    let id = conn.last_insert_rowid();

    Ok(AttachmentInfo {
        id,
        url: attachment_url(id),
        content_type: content_type.to_owned(),
        size,
    })
}

/// The image with this id, or [`StoreError::NotFound`].
pub(super) fn get(conn: &Connection, id: i64) -> Result<Attachment, StoreError> {
    conn.query_row(
        "SELECT content_type, data FROM attachments WHERE id = ?1",
        [id],
        |row| {
            Ok(Attachment {
                id,
                content_type: row.get(0)?,
                data: row.get(1)?,
            })
        },
    )
    .optional()?
    .ok_or(StoreError::NotFound)
}

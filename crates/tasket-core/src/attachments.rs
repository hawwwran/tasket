//! Images on tasks. The server keeps their files; the store keeps what they are and which
//! task has each.

use std::collections::BTreeSet;

use rusqlite::{OptionalExtension, Transaction, params};
use tasket_types::{
    Attachment, AttachmentId, ImageType, MAX_TASK_IMAGE_BYTES, MAX_TASK_IMAGES, Millis, TaskId,
};

use crate::rows::{self, ATTACHMENT_COLUMNS};
use crate::{CoreError, Result, Store, now};

/// How long an upload waits for a task to take it.
const UNCLAIMED_FOR: Millis = 24 * 60 * 60 * 1000;

impl Store {
    /// Records an upload, which no task has yet.
    pub fn add_attachment(&mut self, mime: ImageType, size: i64) -> Result<Attachment> {
        Ok(self.conn.query_row(
            &format!(
                "INSERT INTO attachments (mime, size, created_at) VALUES (?1, ?2, ?3) \
                 RETURNING {ATTACHMENT_COLUMNS}"
            ),
            params![mime.as_str(), size, now()],
            rows::attachment,
        )?)
    }

    pub fn attachment(&self, id: AttachmentId) -> Result<Attachment> {
        self.conn
            .query_row(
                &format!("SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE id = ?1"),
                [id],
                rows::attachment,
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound(format!("attachment {id}")))
    }
}

/// Gives the uploads to a new task.
pub(crate) fn claim(tx: &Transaction, task: TaskId, ids: &[AttachmentId]) -> Result<()> {
    let ids: BTreeSet<_> = ids.iter().collect();
    if ids.len() > MAX_TASK_IMAGES {
        return Err(CoreError::Invalid(format!(
            "a task takes at most {MAX_TASK_IMAGES} images"
        )));
    }
    for id in ids {
        let taken = tx.execute(
            "UPDATE attachments SET task = ?1 WHERE id = ?2 AND task IS NULL",
            params![task, id],
        )?;
        if taken == 0 {
            return Err(CoreError::Invalid(format!(
                "attachment {id} does not exist or is on another task"
            )));
        }
    }
    let bytes: i64 = tx.query_row(
        "SELECT COALESCE(SUM(size), 0) FROM attachments WHERE task = ?1",
        [task],
        |row| row.get(0),
    )?;
    if bytes > MAX_TASK_IMAGE_BYTES as i64 {
        return Err(CoreError::Invalid(format!(
            "a task's images take at most {} MiB together",
            MAX_TASK_IMAGE_BYTES >> 20
        )));
    }
    Ok(())
}

pub(crate) fn drop_unclaimed(tx: &Transaction, now: Millis) -> Result<Vec<Attachment>> {
    let mut stmt = tx.prepare(&format!(
        "DELETE FROM attachments WHERE task IS NULL AND created_at < ?1 \
         RETURNING {ATTACHMENT_COLUMNS}"
    ))?;
    let dropped = stmt.query_map([now - UNCLAIMED_FOR], rows::attachment)?;
    Ok(dropped.collect::<rusqlite::Result<_>>()?)
}

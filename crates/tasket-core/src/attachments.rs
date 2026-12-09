//! Files on tasks and their comments. The server keeps the files; the store keeps what
//! they are and what has each.

use std::collections::BTreeSet;

use rusqlite::{OptionalExtension, Transaction, params};
use tasket_types::{Attachment, AttachmentId, CommentId, MAX_TASK_ATTACHMENTS, Millis, TaskId};

use crate::rows::{self, ATTACHMENT_COLUMNS};
use crate::{CoreError, Result, Store, now};

/// How long an upload waits for a task or a comment to take it.
const UNCLAIMED_FOR: Millis = 24 * 60 * 60 * 1000;

impl Store {
    /// Records an upload, which nothing has taken yet. `mime` is an image's type only when
    /// the bytes are that image (`tasket_types::file_type` for any other file), and `pixels`
    /// is that image's width and height.
    pub fn add_attachment(
        &mut self,
        mime: &str,
        name: Option<&str>,
        size: i64,
        pixels: Option<(u32, u32)>,
    ) -> Result<Attachment> {
        let (width, height) = pixels.unzip();
        Ok(self.conn.query_row(
            &format!(
                "INSERT INTO attachments (mime, name, size, width, height, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) RETURNING {ATTACHMENT_COLUMNS}"
            ),
            params![mime, name, size, width, height, now()],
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

/// Gives the uploads to a new task, or to a new comment of the task.
pub(crate) fn claim(
    tx: &Transaction,
    task: TaskId,
    comment: Option<CommentId>,
    ids: &[AttachmentId],
) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    for id in ids.iter().collect::<BTreeSet<_>>() {
        let taken = tx.execute(
            "UPDATE attachments SET task = ?1, comment = ?2 WHERE id = ?3 AND task IS NULL",
            params![task, comment, id],
        )?;
        if taken == 0 {
            return Err(CoreError::Invalid(format!(
                "attachment {id} does not exist or is taken already"
            )));
        }
    }
    let bytes: i64 = tx.query_row(
        "SELECT COALESCE(SUM(size), 0) FROM attachments WHERE task = ?1",
        [task],
        |row| row.get(0),
    )?;
    if bytes > MAX_TASK_ATTACHMENTS as i64 {
        return Err(CoreError::Invalid(format!(
            "a task's attachments take at most {} MiB together, its comments' included",
            MAX_TASK_ATTACHMENTS >> 20
        )));
    }
    Ok(())
}

/// Drops the records of a task's attachments, its comments' included, and returns them.
pub(crate) fn drop_of_task(tx: &Transaction, task: TaskId) -> Result<Vec<Attachment>> {
    let mut stmt = tx.prepare(&format!(
        "DELETE FROM attachments WHERE task = ?1 RETURNING {ATTACHMENT_COLUMNS}"
    ))?;
    let dropped = stmt.query_map([task], rows::attachment)?;
    Ok(dropped.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn drop_unclaimed(tx: &Transaction, now: Millis) -> Result<Vec<Attachment>> {
    let mut stmt = tx.prepare(&format!(
        "DELETE FROM attachments WHERE task IS NULL AND created_at < ?1 \
         RETURNING {ATTACHMENT_COLUMNS}"
    ))?;
    let dropped = stmt.query_map([now - UNCLAIMED_FOR], rows::attachment)?;
    Ok(dropped.collect::<rusqlite::Result<_>>()?)
}

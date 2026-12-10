//! Reading entities from rows. The column lists here and the mappers below must stay
//! in the same order.

use std::str::FromStr;

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row};
use tasket_types::{
    Agent, AgentId, AgentView, Anchor, Attachment, Author, Comment, CommentId, Point, Task,
    TaskBrief, TaskDetail, TaskId, UnknownValue,
};

use crate::{CoreError, Result};

pub(crate) const TASK_SELECT: &str = "SELECT t.id, t.title, t.body, t.done_when, t.status, \
     t.assignee, a.name, t.project, t.position, t.created_by_agent, t.created_by_name, \
     t.source, t.context, t.result, t.created_at, t.claimed_at, t.finished_at, t.updated_at, \
     t.kind, t.anchor, \
     (SELECT COUNT(*) FROM comments c WHERE c.task = t.id AND c.id > t.seen_comment \
      AND c.author_name IS NOT NULL AND c.done = 0), t.points \
     FROM tasks t LEFT JOIN agents a ON a.id = t.assignee";

pub(crate) const AGENT_SELECT: &str = "SELECT id, name, client, session_key, cwd, project, \
     note, auto_take, paused, turn, last_seen, created_at, ended_at FROM agents";

pub(crate) const COMMENT_COLUMNS: &str = "c.id, c.task, c.author_agent, c.author_name, c.body, \
     c.kind, c.created_at, c.reply_to, c.anchor, c.done, c.points";

fn text_enum<T: FromStr<Err = UnknownValue>>(row: &Row, index: usize) -> rusqlite::Result<T> {
    let text: String = row.get(index)?;
    text.parse().map_err(|err: UnknownValue| {
        rusqlite::Error::FromSqlConversionFailure(index, Type::Text, err.into())
    })
}

/// A NULL name marks the user (see the schema).
fn author(agent: Option<AgentId>, name: Option<String>) -> Author {
    match name {
        Some(name) => Author::Agent { id: agent, name },
        None => Author::User,
    }
}

pub(crate) fn task(row: &Row) -> rusqlite::Result<Task> {
    // A context of another shape, as an older server took any JSON, reads as none rather
    // than failing every list the task is in. The stored text stays as it is.
    let context: Option<String> = row.get(12)?;
    let context = context.and_then(|text| serde_json::from_str(&text).ok());
    Ok(Task {
        id: row.get(0)?,
        title: row.get(1)?,
        body: row.get(2)?,
        done_when: row.get(3)?,
        status: text_enum(row, 4)?,
        assignee: row.get(5)?,
        assignee_name: row.get(6)?,
        project: row.get(7)?,
        position: row.get(8)?,
        created_by: author(row.get(9)?, row.get(10)?),
        source: text_enum(row, 11)?,
        context,
        result: row.get(13)?,
        created_at: row.get(14)?,
        claimed_at: row.get(15)?,
        finished_at: row.get(16)?,
        updated_at: row.get(17)?,
        kind: text_enum(row, 18)?,
        anchor: anchor(row, 19)?,
        new_comments: row.get(20)?,
        points: points(row, 21)?,
    })
}

pub(crate) fn agent(row: &Row) -> rusqlite::Result<Agent> {
    Ok(Agent {
        id: row.get(0)?,
        name: row.get(1)?,
        client: text_enum(row, 2)?,
        session_key: row.get(3)?,
        cwd: row.get(4)?,
        project: row.get(5)?,
        note: row.get(6)?,
        auto_take: text_enum(row, 7)?,
        paused: row.get(8)?,
        turn: text_enum(row, 9)?,
        last_seen: row.get(10)?,
        created_at: row.get(11)?,
        ended_at: row.get(12)?,
    })
}

/// Without its attachments, which are rows of their own: `with_attachments` reads them.
pub(crate) fn comment(row: &Row) -> rusqlite::Result<Comment> {
    Ok(Comment {
        id: row.get(0)?,
        task: row.get(1)?,
        author: author(row.get(2)?, row.get(3)?),
        body: row.get(4)?,
        kind: text_enum(row, 5)?,
        created_at: row.get(6)?,
        reply_to: row.get(7)?,
        anchor: anchor(row, 8)?,
        done: row.get(9)?,
        attachments: Vec::new(),
        points: points(row, 10)?,
    })
}

/// A question's points. What does not read as them reads as none, so that the question
/// still shows as its words.
fn points(row: &Row, index: usize) -> rusqlite::Result<Vec<Point>> {
    let text: Option<String> = row.get(index)?;
    Ok(text
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default())
}

pub(crate) fn with_attachments(conn: &Connection, comment: &mut Comment) -> Result<()> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE comment = ?1 ORDER BY id"
    ))?;
    comment.attachments = stmt
        .query_map([comment.id], attachment)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(())
}

/// The column the server wrote an anchor into, as JSON.
fn anchor(row: &Row, index: usize) -> rusqlite::Result<Option<Anchor>> {
    let text: Option<String> = row.get(index)?;
    text.map(|text| {
        serde_json::from_str(&text)
            .map_err(|err| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, err.into()))
    })
    .transpose()
}

pub(crate) fn get_task(conn: &Connection, id: TaskId) -> Result<Task> {
    conn.query_row(&format!("{TASK_SELECT} WHERE t.id = ?1"), [id], task)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("task #{id}")))
}

pub(crate) fn get_detail(conn: &Connection, id: TaskId) -> Result<TaskDetail> {
    let task = get_task(conn, id)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {COMMENT_COLUMNS} FROM comments c WHERE c.task = ?1 ORDER BY c.id"
    ))?;
    let mut comments: Vec<Comment> = stmt
        .query_map([id], comment)?
        .collect::<rusqlite::Result<_>>()?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE task = ?1 ORDER BY id"
    ))?;
    let (mut attachments, mut files) = (Vec::new(), Vec::new());
    for found in stmt.query_map([id], attachment)? {
        let found = found?;
        match found.comment {
            // Comments are in id order, as the query gave them.
            Some(of) => {
                if let Ok(at) = comments.binary_search_by_key(&of, |comment| comment.id) {
                    comments[at].attachments.push(found);
                }
            }
            None if found.inline() => attachments.push(found),
            None => files.push(found),
        }
    }
    Ok(TaskDetail {
        task,
        comments,
        attachments,
        files,
    })
}

pub(crate) const ATTACHMENT_COLUMNS: &str =
    "id, task, comment, name, mime, size, created_at, width, height";

pub(crate) fn attachment(row: &Row) -> rusqlite::Result<Attachment> {
    Ok(Attachment {
        id: row.get(0)?,
        task: row.get(1)?,
        comment: row.get(2)?,
        name: row.get(3)?,
        mime: row.get(4)?,
        size: row.get(5)?,
        created_at: row.get(6)?,
        width: row.get(7)?,
        height: row.get(8)?,
    })
}

pub(crate) fn get_comment(conn: &Connection, id: CommentId) -> Result<Comment> {
    let mut found = conn
        .query_row(
            &format!("SELECT {COMMENT_COLUMNS} FROM comments c WHERE c.id = ?1"),
            [id],
            comment,
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("comment c{id}")))?;
    with_attachments(conn, &mut found)?;
    Ok(found)
}

pub(crate) fn get_agent(conn: &Connection, id: AgentId) -> Result<Agent> {
    conn.query_row(&format!("{AGENT_SELECT} WHERE id = ?1"), [id], agent)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("agent {id}")))
}

pub(crate) fn find_agent_by_name(conn: &Connection, name: &str) -> Result<Option<Agent>> {
    Ok(conn
        .query_row(
            &format!("{AGENT_SELECT} WHERE name = ?1 COLLATE NOCASE"),
            [name],
            agent,
        )
        .optional()?)
}

pub(crate) fn agent_by_name(conn: &Connection, name: &str) -> Result<Agent> {
    find_agent_by_name(conn, name)?.ok_or_else(|| CoreError::NotFound(format!("agent {name:?}")))
}

pub(crate) fn view(conn: &Connection, agent: Agent) -> Result<AgentView> {
    let (queued, questions): (u32, u32) = conn.query_row(
        "SELECT COUNT(*) FILTER (WHERE status = 'queued'), \
                COUNT(*) FILTER (WHERE status = 'blocked') \
         FROM tasks WHERE assignee = ?1",
        [agent.id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let current = held_task(conn, agent.id)?;
    Ok(AgentView {
        agent,
        queued,
        questions,
        current,
    })
}

/// The task the agent has in progress, the oldest claim first.
pub(crate) fn held_task(conn: &Connection, agent: AgentId) -> Result<Option<TaskBrief>> {
    Ok(conn
        .query_row(
            "SELECT id, title FROM tasks WHERE assignee = ?1 AND status = 'in_progress' \
             ORDER BY claimed_at LIMIT 1",
            [agent],
            |row| {
                Ok(TaskBrief {
                    id: row.get(0)?,
                    title: row.get(1)?,
                })
            },
        )
        .optional()?)
}

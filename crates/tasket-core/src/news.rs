//! What moves between the user and an agent outside the queue (plan, Phase 7): the user's
//! comments an agent has not been handed yet, the agents' comments the user has not seen
//! yet, and the questions that wait for the user.
//!
//! Two marks on a task keep them: the last comment handed to its agent, and the last one
//! the user has seen.

use rusqlite::{Connection, Transaction, params};
use tasket_types::{
    AgentId, Anchor, CommentKind, Context, Inbox, News, Question, Task, TaskBrief, TaskId,
    TaskKind, Turn,
};

use crate::rows::{self, COMMENT_COLUMNS, TASK_SELECT};
use crate::tasks::{acted, task_change};
use crate::{Result, Store, projects, record};

/// The Stop hook hands news over as a block, and Claude Code stops honouring a Stop hook
/// after eight blocks in a row without a tool call (plan section 6). News may get a reply
/// in text alone, so past this many in a row it is left to the wake. The user's prompt and
/// a tool call of the agent's start the count again, as they do Claude Code's.
const AT_STOP_IN_A_ROW: i64 = 6;

impl Store {
    /// The agent's news, handed over: `next` gives it before any task, paused or not.
    pub fn take_news(&mut self, agent: AgentId) -> Result<Vec<News>> {
        let tx = self.conn.transaction()?;
        rows::get_agent(&tx, agent)?;
        acted(&tx, agent)?;
        let news = waiting(&tx, agent)?;
        handed(&tx, &news)?;
        tx.commit()?;
        Ok(news)
    }

    /// The news of an agent in the middle of a turn, handed over for its watch to tell it
    /// now, so that a comment on the task it works on reaches it while it works on it.
    /// Nothing for an agent between turns, whose news waits for its `next` or the end of
    /// its turn.
    pub fn hand_news_in_turn(&mut self, agent: AgentId) -> Result<Vec<News>> {
        let tx = self.conn.transaction()?;
        let agent = rows::get_agent(&tx, agent)?;
        if agent.ended_at.is_some() || agent.turn != Turn::Busy {
            return Ok(Vec::new());
        }
        let news = waiting(&tx, agent.id)?;
        handed(&tx, &news)?;
        tx.commit()?;
        Ok(news)
    }

    /// The user opened the task's discussion: its comments are new no longer.
    pub fn seen(&mut self, id: TaskId) -> Result<Task> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let before = rows::get_task(&tx, id)?;
        seen_in(&tx, id)?;
        let task = rows::get_task(&tx, id)?;
        if task != before {
            record(&tx, task_change(&task), &mut out)?;
        }
        tx.commit()?;
        self.events.extend(out);
        Ok(task)
    }

    /// The questions that wait for the user and the tasks with comments the user has not
    /// seen. With a page, only the questions about that page and its elements.
    pub fn inbox(&self, page: Option<&str>) -> Result<Inbox> {
        let mut questions = questions(&self.conn)?;
        let Some(page) = page else {
            return Ok(Inbox {
                questions,
                unseen: unseen(&self.conn)?,
            });
        };
        let page = projects::page_key(page);
        questions.retain(|question| {
            question
                .anchor
                .as_ref()
                .is_some_and(|anchor| projects::page_key(&anchor.page) == page)
        });
        Ok(Inbox {
            questions,
            unseen: Vec::new(),
        })
    }
}

/// A comment `c` of a task `t` that is news for the task's agent.
const NEWS: &str = "c.author_name IS NULL AND c.done = 0 AND c.id > t.handed_comment \
     AND (t.status = 'in_progress' OR t.kind = 'question' \
          OR (t.claimed_at IS NOT NULL AND c.created_at <= t.finished_at))";

/// Whether the task holds news its agent has not been handed: the answer to a question
/// of its own, for one, which closes the question before the agent has read it.
pub(crate) fn waits_on(conn: &Connection, task: TaskId) -> Result<bool> {
    Ok(conn.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM comments c JOIN tasks t ON t.id = c.task \
             WHERE t.id = ?1 AND t.assignee IS NOT NULL AND {NEWS})"
        ),
        [task],
        |row| row.get(0),
    )?)
}

/// The user's comments on the task the agent has in progress and on its questions of
/// their own, which it has not been handed, oldest first. A comment made before the agent
/// closed the task it had claimed still counts: the agent may finish in the turn the
/// comment came in. A later one reopens the task, which takes the discussion along when it
/// is claimed (plan section 7).
pub(crate) fn waiting(conn: &Connection, agent: AgentId) -> Result<Vec<News>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COMMENT_COLUMNS}, t.title, t.kind FROM comments c JOIN tasks t ON t.id = c.task \
         WHERE t.assignee = ?1 AND {NEWS} ORDER BY c.id"
    ))?;
    let mut news: Vec<News> = stmt
        .query_map([agent], |row| {
            let comment = rows::comment(row)?;
            let kind: String = row.get(12)?;
            Ok(News {
                task: TaskBrief {
                    id: comment.task,
                    title: row.get(11)?,
                },
                answers_question: kind == TaskKind::Question.as_str()
                    && comment.kind == CommentKind::Answer,
                comment,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    for piece in &mut news {
        rows::with_attachments(conn, &mut piece.comment)?;
    }
    Ok(news)
}

/// The news for the end of a turn, handed over; none once too much went that way in a row.
/// A task handed over at the same stop brings tool calls, so its block is honoured.
pub(crate) fn hand_at_stop(tx: &Transaction, agent: AgentId, with_task: bool) -> Result<Vec<News>> {
    if with_task {
        moved_on(tx, agent)?;
    }
    let in_a_row: i64 = tx.query_row(
        "SELECT news_handed FROM agents WHERE id = ?1",
        [agent],
        |row| row.get(0),
    )?;
    if in_a_row >= AT_STOP_IN_A_ROW {
        return Ok(Vec::new());
    }
    let news = waiting(tx, agent)?;
    if !news.is_empty() {
        handed(tx, &news)?;
        tx.execute(
            "UPDATE agents SET news_handed = news_handed + 1 WHERE id = ?1",
            [agent],
        )?;
    }
    Ok(news)
}

/// The user typed a prompt or the agent called a tool: the Stop hook's blocks count from
/// none again.
pub(crate) fn moved_on(tx: &Transaction, agent: AgentId) -> Result<()> {
    tx.execute("UPDATE agents SET news_handed = 0 WHERE id = ?1", [agent])?;
    Ok(())
}

fn handed(tx: &Transaction, news: &[News]) -> Result<()> {
    for piece in news {
        tx.execute(
            "UPDATE tasks SET handed_comment = MAX(handed_comment, ?2) WHERE id = ?1",
            params![piece.task.id, piece.comment.id],
        )?;
    }
    Ok(())
}

/// The agent that claims a task gets its whole discussion with it.
pub(crate) fn handed_all(tx: &Transaction, task: TaskId) -> Result<()> {
    tx.execute(
        "UPDATE tasks SET handed_comment = \
         COALESCE((SELECT MAX(id) FROM comments WHERE task = ?1), 0) WHERE id = ?1",
        [task],
    )?;
    Ok(())
}

pub(crate) fn seen_in(tx: &Transaction, task: TaskId) -> Result<()> {
    tx.execute(
        "UPDATE tasks SET seen_comment = \
         COALESCE((SELECT MAX(id) FROM comments WHERE task = ?1), 0) WHERE id = ?1",
        [task],
    )?;
    Ok(())
}

/// The tasks on hold with what they ask, the newest question first.
fn questions(conn: &Connection) -> Result<Vec<Question>> {
    let mut stmt = conn.prepare(&format!("{TASK_SELECT} WHERE t.status = 'blocked'"))?;
    let tasks: Vec<Task> = stmt
        .query_map([], rows::task)?
        .collect::<rusqlite::Result<_>>()?;
    let mut questions = Vec::new();
    for task in tasks {
        questions.push(question(conn, task)?);
    }
    questions.sort_by_key(|question| std::cmp::Reverse((question.asked_at, question.task.id)));
    Ok(questions)
}

fn question(conn: &Connection, task: Task) -> Result<Question> {
    // The element the task was filed on, unless the question names another.
    let filed_on = task
        .context
        .as_ref()
        .and_then(Context::page)
        .map(|capture| Anchor {
            page: capture.page.url.clone(),
            element: capture
                .element
                .as_ref()
                .map(|element| element.selector.clone()),
        });
    if task.kind == TaskKind::Question {
        return Ok(Question {
            text: task.body.clone(),
            comment: None,
            points: task.points.clone(),
            asked_at: task.created_at,
            anchor: task.anchor.clone(),
            task,
        });
    }
    let mut stmt = conn.prepare(&format!(
        "SELECT {COMMENT_COLUMNS} FROM comments c WHERE c.task = ?1 AND c.kind = ?2 \
         ORDER BY c.id DESC LIMIT 1"
    ))?;
    let asked = stmt
        .query_map(
            params![task.id, CommentKind::Question.as_str()],
            rows::comment,
        )?
        .next()
        .transpose()?;
    Ok(match asked {
        Some(asked) => Question {
            text: asked.body,
            comment: Some(asked.id),
            points: asked.points,
            asked_at: asked.created_at,
            anchor: asked.anchor.or(filed_on),
            task,
        },
        // On hold with no question, as nothing here leaves a task: its title has to do.
        None => Question {
            text: task.title.clone(),
            comment: None,
            points: Vec::new(),
            asked_at: task.updated_at,
            anchor: filed_on,
            task,
        },
    })
}

/// The tasks not on hold with comments the user has not seen, the newest comment first.
fn unseen(conn: &Connection) -> Result<Vec<Task>> {
    let mut stmt = conn.prepare(&format!(
        "{TASK_SELECT} WHERE t.status != 'blocked' AND EXISTS (\
             SELECT 1 FROM comments c WHERE c.task = t.id AND c.id > t.seen_comment \
             AND c.author_name IS NOT NULL AND c.done = 0) \
         ORDER BY (SELECT MAX(id) FROM comments WHERE task = t.id) DESC"
    ))?;
    let tasks = stmt
        .query_map([], rows::task)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(tasks)
}

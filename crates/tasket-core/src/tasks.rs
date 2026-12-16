use rusqlite::{Connection, OptionalExtension, Transaction, params};
use tasket_types::{
    Agent, AgentId, Anchor, Attachment, AutoTake, Change, Claim, CommentId, CommentKind, Complete,
    Context, Event, Millis, NewComment, NewTask, Place, Point, StopOutcome, Task, TaskDetail,
    TaskId, TaskKind, TaskPatch, TaskQuery, TaskStatus, Turn, Wake, points,
};

use crate::rows::{self, TASK_SELECT};
use crate::{
    CoreError, Result, Store, attachments, news, non_empty, now, projects, record, settings,
};

const TITLE_LIMIT: usize = 80;
const DAY: Millis = 24 * 60 * 60 * 1000;

impl Store {
    pub fn create_task(&mut self, req: &NewTask) -> Result<Task> {
        let body = req.body.trim();
        if body.is_empty() {
            return Err(CoreError::Invalid("a task needs a body".into()));
        }
        let title = match req.title.as_deref().map(str::trim) {
            Some(title) if !title.is_empty() => title.to_owned(),
            _ => title_from(body),
        };
        if req.question && req.by.is_none() {
            return Err(CoreError::Invalid(
                "questions come from agents; the user files tasks".into(),
            ));
        }
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let assignee = match (req.question, req.by, non_empty(req.assignee.as_deref())) {
            // The asker holds its question, so the answer comes back to it.
            (true, Some(asker), _) => Some(rows::get_agent(&tx, asker)?),
            (_, _, Some(name)) => Some(rows::agent_by_name(&tx, name)?),
            _ => None,
        };
        let project = non_empty(req.project.as_deref())
            .map(str::to_owned)
            .or_else(|| assignee.as_ref().and_then(|agent| agent.project.clone()));
        let (author_id, author_name) = author(&tx, req.by)?;
        let context = req
            .context
            .as_ref()
            .map(|value| serde_json::to_string(value).expect("JSON values serialize"));
        let anchor = anchor(req.page.as_deref(), req.element.as_deref(), None)?;
        let page = anchor
            .as_ref()
            .map(|anchor| anchor.page.as_str())
            .or(req
                .context
                .as_ref()
                .and_then(Context::page)
                .map(|capture| capture.page.url.as_str()))
            .map(projects::page_key);
        let (status, kind) = if req.question {
            (TaskStatus::Blocked, TaskKind::Question)
        } else {
            (TaskStatus::Queued, TaskKind::Task)
        };
        let points = points_json(&req.points, req.question)?;
        let at = now();
        tx.execute(
            // Its number is the next after every task there is or was (`task_numbers`).
            "INSERT INTO tasks (id, title, body, done_when, status, assignee, project, position, \
             created_by_agent, created_by_name, source, context, page, created_at, updated_at, \
             kind, anchor, points) \
             VALUES ((SELECT MAX(COALESCE((SELECT MAX(id) FROM tasks), 0), \
             (SELECT last FROM task_numbers)) + 1), \
             ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, ?14, ?15, ?16)",
            params![
                title,
                body,
                non_empty(req.done_when.as_deref()),
                status.as_str(),
                assignee.as_ref().map(|agent| agent.id),
                project,
                end_position(&tx, Place::Back)?,
                author_id,
                author_name,
                req.source.as_str(),
                context,
                page,
                at,
                kind.as_str(),
                anchor.as_ref().map(to_json),
                points,
            ],
        )?;
        let id = tx.last_insert_rowid();
        attachments::claim(&tx, id, None, &req.attachments)?;
        if let Some(project) = &project {
            projects::note_in(&tx, project, &mut out)?;
        }
        let task = rows::get_task(&tx, id)?;
        record(&tx, task_change(&task), &mut out)?;
        if let Some(id) = req.by {
            acted(&tx, id)?;
        }
        tx.commit()?;
        self.events.extend(out);
        Ok(task)
    }

    pub fn task(&self, id: TaskId) -> Result<TaskDetail> {
        rows::get_detail(&self.conn, id)
    }

    /// Tasks in queue order, or the latest closed first (`TaskQuery::latest`).
    pub fn tasks(&self, query: &TaskQuery) -> Result<Vec<Task>> {
        let statuses = query
            .statuses()
            .map_err(|err| CoreError::Invalid(err.to_string()))?;
        let mut sql = format!("{TASK_SELECT} WHERE 1 = 1");
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if !statuses.is_empty() {
            let marks = vec!["?"; statuses.len()].join(", ");
            sql.push_str(&format!(" AND t.status IN ({marks})"));
            args.extend(
                statuses
                    .iter()
                    .map(|status| status.as_str().to_owned().into()),
            );
        } else if query.open {
            sql.push_str(" AND t.status IN ('queued', 'in_progress', 'blocked')");
        }
        if let Some(agent) = query.assignee {
            sql.push_str(" AND t.assignee = ?");
            args.push(agent.into());
        }
        if let Some(project) = &query.project {
            sql.push_str(" AND t.project = ?");
            args.push(project.clone().into());
        }
        if let Some(page) = query.page.as_ref().filter(|page| !page.trim().is_empty()) {
            sql.push_str(" AND t.page = ?");
            args.push(projects::page_key(page).into());
        }
        match query.latest {
            Some(count) => {
                sql.push_str(" ORDER BY t.finished_at DESC, t.id DESC LIMIT ?");
                args.push(i64::from(count).into());
            }
            None => sql.push_str(" ORDER BY t.position, t.id"),
        }
        let mut stmt = self.conn.prepare(&sql)?;
        let tasks = stmt
            .query_map(rusqlite::params_from_iter(args), rows::task)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tasks)
    }

    pub fn update_task(&mut self, id: TaskId, patch: &TaskPatch) -> Result<Task> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let task = rows::get_task(&tx, id)?;
        let at = now();
        if let Some(title) = &patch.title {
            let title = required(title, "title")?;
            tx.execute(
                "UPDATE tasks SET title = ?2 WHERE id = ?1",
                params![id, title],
            )?;
        }
        if let Some(body) = &patch.body {
            let body = required(body, "body")?;
            tx.execute(
                "UPDATE tasks SET body = ?2 WHERE id = ?1",
                params![id, body],
            )?;
        }
        if let Some(done_when) = &patch.done_when {
            tx.execute(
                "UPDATE tasks SET done_when = ?2 WHERE id = ?1",
                params![id, non_empty(Some(done_when))],
            )?;
        }
        if let Some(name) = &patch.assignee {
            let agent = match non_empty(Some(name)) {
                Some(name) => Some(rows::agent_by_name(&tx, name)?.id),
                None => None,
            };
            if task.kind == TaskKind::Question && agent != task.assignee {
                return Err(CoreError::Conflict(format!(
                    "#{id} is a question: it stays with the agent that asked it"
                )));
            }
            tx.execute(
                "UPDATE tasks SET assignee = ?2 WHERE id = ?1",
                params![id, agent],
            )?;
            // The new agent never claimed it, so it goes back to the queue.
            if task.status == TaskStatus::InProgress && agent != task.assignee {
                tx.execute(
                    "UPDATE tasks SET status = 'queued', claimed_at = NULL WHERE id = ?1",
                    [id],
                )?;
            }
        }
        if let Some(project) = &patch.project {
            let project = non_empty(Some(project));
            tx.execute(
                "UPDATE tasks SET project = ?2 WHERE id = ?1",
                params![id, project],
            )?;
            if let Some(project) = project {
                projects::note_in(&tx, project, &mut out)?;
            }
        }
        if let Some(status) = patch.status {
            set_status(&tx, &task, status, at)?;
        }
        if let Some(place) = patch.place {
            let position = place_position(&tx, id, place, &mut out)?;
            tx.execute(
                "UPDATE tasks SET position = ?2 WHERE id = ?1",
                params![id, position],
            )?;
        }
        tx.execute(
            "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
            params![id, at],
        )?;
        let task = rows::get_task(&tx, id)?;
        record(&tx, task_change(&task), &mut out)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(task)
    }

    /// Adds a comment. A question from an agent puts the task on hold; an answer, or
    /// anything the user writes on a task on hold, puts it back at the front of its
    /// agent's queue (plan section 7). A question of its own is done at the user's answer
    /// instead. Anything the user writes on a done task reopens it, at the front too. With
    /// attachments it may be without words.
    pub fn comment(&mut self, task_id: TaskId, req: &NewComment) -> Result<TaskDetail> {
        let typed = req.body.trim();
        if req.question && req.answer {
            return Err(CoreError::Invalid(
                "a comment is a question or an answer, not both".into(),
            ));
        }
        if req.question && req.by.is_none() {
            return Err(CoreError::Invalid(
                "questions come from agents; the user's comment answers them".into(),
            ));
        }
        if req.question && typed.is_empty() {
            return Err(CoreError::Invalid("a question needs its words".into()));
        }
        let points = points_json(&req.points, req.question)?;
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let task = rows::get_task(&tx, task_id)?;
        // The user's picks stand before what they typed, as the answer's words.
        let picked = picked(&tx, &task, req)?;
        let body = match (picked.as_str(), typed) {
            ("", _) => typed.to_owned(),
            (_, "") => picked,
            _ => format!("{picked}\n\n{typed}"),
        };
        let body = if req.attachments.is_empty() {
            required(&body, "comment")?
        } else {
            body.as_str()
        };
        let (author_id, author_name) = author(&tx, req.by)?;
        if let Some(reply_to) = req.reply_to {
            check_reply(&tx, task_id, reply_to)?;
        }
        let about = anchor(req.page.as_deref(), req.element.as_deref(), Some(&task))?;
        let at = now();
        let kind = if req.question {
            if task.kind == TaskKind::Question {
                return Err(CoreError::Conflict(format!(
                    "#{task_id} is a question itself; ask another with `create` and \
                     question: true"
                )));
            }
            if task.assignee.is_some() && task.assignee != author_id {
                return Err(CoreError::Conflict(format!(
                    "task #{task_id} belongs to {}; only its agent asks on it",
                    task.assignee_name.as_deref().unwrap_or("another agent")
                )));
            }
            if !task.status.is_open() {
                return Err(CoreError::Conflict(format!(
                    "task #{task_id} is {}; ask on an open task",
                    task.status
                )));
            }
            // The asker keeps the task, so the answer comes back to it.
            tx.execute(
                "UPDATE tasks SET status = 'blocked', assignee = COALESCE(assignee, ?2) \
                 WHERE id = ?1",
                params![task_id, author_id],
            )?;
            CommentKind::Question
        } else if req.answer || (req.by.is_none() && task.status == TaskStatus::Blocked) {
            if task.kind == TaskKind::Question && req.by.is_some() {
                return Err(CoreError::Conflict(format!(
                    "#{task_id} is a question for the user: the user's answer closes it"
                )));
            }
            if task.status == TaskStatus::Blocked && task.kind == TaskKind::Question {
                // Answered, it is done: the answer reaches its agent as news.
                set_status(&tx, &task, TaskStatus::Done, at)?;
            } else if task.status == TaskStatus::Blocked {
                let front = end_position(&tx, Place::Front)?;
                tx.execute(
                    "UPDATE tasks SET status = 'queued', claimed_at = NULL, position = ?2 \
                     WHERE id = ?1",
                    params![task_id, front],
                )?;
            }
            CommentKind::Answer
        } else {
            CommentKind::Note
        };
        if req.by.is_none() && task.status == TaskStatus::Done && task.kind == TaskKind::Task {
            // The comment may ask for more, or only say thanks: its agent reads it with the
            // task and decides. The finish time and the summary stay, so the agent knows the
            // task was done before and which comments came since (`Task::reopened`).
            let front = end_position(&tx, Place::Front)?;
            tx.execute(
                "UPDATE tasks SET status = 'queued', claimed_at = NULL, position = ?2 \
                 WHERE id = ?1",
                params![task_id, front],
            )?;
        }
        tx.execute(
            "INSERT INTO comments (task, author_agent, author_name, body, kind, created_at, \
             reply_to, anchor, points) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                task_id,
                author_id,
                author_name,
                body,
                kind.as_str(),
                at,
                req.reply_to,
                about.as_ref().map(to_json),
                points,
            ],
        )?;
        let comment_id = tx.last_insert_rowid();
        attachments::claim(&tx, task_id, Some(comment_id), &req.attachments)?;
        let comment = rows::get_comment(&tx, comment_id)?;
        tx.execute(
            "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
            params![task_id, at],
        )?;
        if req.by.is_none() {
            // Writing under a discussion, the user has read it.
            news::seen_in(&tx, task_id)?;
        }
        let comment = Box::new(comment);
        record(&tx, tasket_types::Change::Comment { comment }, &mut out)?;
        let task = rows::get_task(&tx, task_id)?;
        record(&tx, task_change(&task), &mut out)?;
        if let Some(id) = req.by {
            acted(&tx, id)?;
        }
        let detail = rows::get_detail(&tx, task_id)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(detail)
    }

    /// Removes the task with its comments, and what the event stream kept of them, so
    /// that a client resuming its stream is not sent what was deleted. Returns the
    /// attachments it had, its comments' included: the caller removes their files.
    pub fn delete_task(&mut self, id: TaskId) -> Result<Vec<Attachment>> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        rows::get_task(&tx, id)?;
        let attachments = delete_in(&tx, id, &mut out)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(attachments)
    }

    /// Deletes the tasks done or cancelled longer before `now` than the user's setting
    /// keeps them (`Settings::autodelete_days`), as `delete_task` does. One that holds
    /// news its agent has not been handed stays until it has: the answer to a question
    /// would go unread. Returns each with the attachments it had: the caller removes
    /// their files.
    pub fn delete_expired(&mut self, now: Millis) -> Result<Vec<(TaskId, Vec<Attachment>)>> {
        let days = settings::get(&self.conn)?.autodelete_days;
        if days == 0 {
            return Ok(Vec::new());
        }
        let closed_before = now - Millis::from(days) * DAY;
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let expired: Vec<TaskId> = {
            // A reopened task is open, whatever time it was closed at before.
            let mut stmt = tx.prepare(
                "SELECT id FROM tasks WHERE status IN ('done', 'cancelled') \
                 AND finished_at <= ?1 ORDER BY id",
            )?;
            stmt.query_map([closed_before], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut deleted = Vec::new();
        for id in expired {
            if !news::waits_on(&tx, id)? {
                deleted.push((id, delete_in(&tx, id, &mut out)?));
            }
        }
        tx.commit()?;
        self.events.extend(out);
        Ok(deleted)
    }

    pub fn has_task(&self, id: TaskId) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM tasks WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?)
    }

    /// Closes the task with a summary, which goes into its discussion as a comment marked
    /// `done`, with what is attached to it: so each round's summary stays when a reopened
    /// task is completed again, while `result` holds the last.
    pub fn complete(&mut self, task_id: TaskId, req: &Complete) -> Result<Task> {
        let summary = required(&req.summary, "summary")?;
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let task = rows::get_task(&tx, task_id)?;
        if let Some(id) = req.by {
            rows::get_agent(&tx, id)?;
            if task.assignee.is_some_and(|owner| owner != id) {
                return Err(CoreError::Conflict(format!(
                    "task #{task_id} belongs to {}; only its agent completes it",
                    task.assignee_name.as_deref().unwrap_or("another agent")
                )));
            }
            if task.kind == TaskKind::Question {
                return Err(CoreError::Conflict(format!(
                    "#{task_id} is a question: the user's answer closes it"
                )));
            }
        }
        if !task.status.is_open() {
            return Err(CoreError::Conflict(format!(
                "task #{task_id} is already {}",
                task.status
            )));
        }
        let at = now();
        tx.execute(
            "UPDATE tasks SET status = 'done', result = ?2, finished_at = ?3, updated_at = ?3 \
             WHERE id = ?1",
            params![task_id, summary, at],
        )?;
        let (author_id, author_name) = author(&tx, req.by)?;
        tx.execute(
            "INSERT INTO comments (task, author_agent, author_name, body, kind, created_at, \
             done) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1)",
            params![
                task_id,
                author_id,
                author_name,
                summary,
                CommentKind::Note.as_str(),
                at
            ],
        )?;
        let comment_id = tx.last_insert_rowid();
        attachments::claim(&tx, task_id, Some(comment_id), &req.attachments)?;
        let comment = rows::get_comment(&tx, comment_id)?;
        let comment = Box::new(comment);
        record(&tx, Change::Comment { comment }, &mut out)?;
        let task = rows::get_task(&tx, task_id)?;
        record(&tx, task_change(&task), &mut out)?;
        if let Some(id) = req.by {
            acted(&tx, id)?;
        }
        tx.commit()?;
        self.events.extend(out);
        Ok(task)
    }

    /// The `next` tool: claims a task for the agent (plan section 6), also one that holds
    /// others, as an agent that hands tasks to workers does.
    pub fn claim(
        &mut self,
        agent: AgentId,
        user_asked: bool,
        task: Option<TaskId>,
    ) -> Result<Claim> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let agent = rows::get_agent(&tx, agent)?;
        acted(&tx, agent.id)?;
        let claimed = if agent.paused && !user_asked {
            Err(Claim::Paused)
        } else {
            match task {
                Some(id) => {
                    check_claimable(&tx, &agent, id)?;
                    claim_task(&tx, &agent, id)?
                }
                None => claim_next(&tx, &agent)?,
            }
            .ok_or(Claim::Empty)
        };
        let id = match claimed {
            Ok(id) => id,
            Err(nothing) => {
                tx.commit()?;
                return Ok(nothing);
            }
        };
        news::handed_all(&tx, id)?;
        let detail = rows::get_detail(&tx, id)?;
        record(&tx, task_change(&detail.task), &mut out)?;
        set_turn(&tx, agent.id, Turn::Busy, &mut out)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(Claim::Claimed {
            task: Box::new(detail),
        })
    }

    /// What an agent's monitor wakes it for (plan section 6, Delivery 3). The task is the
    /// one `next` would hand it now: none unless its session runs, it holds no task, its
    /// queue is not paused and it sits idle, or waits for the user who has since queued or
    /// written on a task for it in Tasket. News waits for an agent between turns, paused
    /// or not. Claims and hands over nothing.
    pub fn wake(&self, agent: AgentId) -> Result<Wake> {
        let agent = rows::get_agent(&self.conn, agent)?;
        if agent.ended_at.is_some() || agent.turn == Turn::Busy {
            return Ok(Wake {
                task: None,
                news: Vec::new(),
            });
        }
        let news = news::waiting(&self.conn, agent.id)?;
        let takes = !agent.paused
            && rows::held_task(&self.conn, agent.id)?.is_none()
            && match agent.turn {
                Turn::Idle => true,
                Turn::Waiting => user_queued_since_wait(&self.conn, &agent)?,
                Turn::Busy => false,
            };
        let task = match next_for(&self.conn, &agent)?.filter(|_| takes) {
            Some(id) => Some(rows::get_task(&self.conn, id)?.brief()),
            None => None,
        };
        Ok(Wake { task, news })
    }

    /// The agent's turn ended (Stop hook). Hands over its news, then its next task unless
    /// its queue is paused or it still holds a task: one that holds several takes more with
    /// `next` when it has room for them. After a turn that ended with a
    /// question to the user it hands over nothing, which would bury the question.
    pub fn agent_stop(&mut self, agent: AgentId, question: bool) -> Result<StopOutcome> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let agent = rows::get_agent(&tx, agent)?;
        touch(&tx, agent.id)?;
        // Claude Code waits for the Stop hook, so this is in order whatever the clocks say.
        crate::agents::turn_event(&tx, agent.id, now())?;
        let claimed = if question || agent.paused || rows::held_task(&tx, agent.id)?.is_some() {
            None
        } else {
            claim_next(&tx, &agent)?
        };
        // The claimed task comes with its discussion, which is no news then.
        if let Some(id) = claimed {
            news::handed_all(&tx, id)?;
        }
        let news = if question {
            Vec::new()
        } else {
            news::hand_at_stop(&tx, agent.id, claimed.is_some())?
        };
        let task = match claimed {
            Some(id) => {
                let detail = rows::get_detail(&tx, id)?;
                record(&tx, task_change(&detail.task), &mut out)?;
                Some(detail)
            }
            None => None,
        };
        let turn = match (task.is_some() || !news.is_empty(), question) {
            (true, _) => Turn::Busy,
            (false, true) => Turn::Waiting,
            (false, false) => Turn::Idle,
        };
        set_turn(&tx, agent.id, turn, &mut out)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(StopOutcome { task, news })
    }
}

/// Deletes a task there is, with what hangs on it, and returns its attachments.
fn delete_in(tx: &Transaction, id: TaskId, out: &mut Vec<Event>) -> Result<Vec<Attachment>> {
    let attachments = attachments::drop_of_task(tx, id)?;
    tx.execute("DELETE FROM tasks WHERE id = ?1", [id])?;
    tx.execute("UPDATE task_numbers SET last = MAX(last, ?1)", [id])?;
    tx.execute(
        "DELETE FROM events WHERE \
         (json_extract(payload, '$.kind') = 'task' \
         AND json_extract(payload, '$.task.id') = ?1) \
         OR (json_extract(payload, '$.kind') = 'comment' \
         AND json_extract(payload, '$.comment.task') = ?1)",
        [id],
    )?;
    record(tx, Change::TaskDeleted { task: id }, out)?;
    Ok(attachments)
}

pub(crate) fn task_change(task: &Task) -> Change {
    Change::Task {
        task: Box::new(task.clone()),
    }
}

/// The agent called a tool: it is there, and Claude Code counts the blocks of its Stop
/// hook from none again.
pub(crate) fn acted(tx: &Transaction, agent: AgentId) -> Result<()> {
    touch(tx, agent)?;
    news::moved_on(tx, agent)
}

/// Refreshes `last_seen`: MCP calls and hooks count as signs of life.
pub(crate) fn touch(tx: &Transaction, agent: AgentId) -> Result<()> {
    tx.execute(
        "UPDATE agents SET last_seen = ?2 WHERE id = ?1",
        params![agent, now()],
    )?;
    Ok(())
}

pub(crate) fn set_turn(
    tx: &Transaction,
    agent: AgentId,
    turn: Turn,
    out: &mut Vec<tasket_types::Event>,
) -> Result<()> {
    tx.execute(
        "UPDATE agents SET turn = ?2, last_seen = ?3 WHERE id = ?1",
        params![agent, turn.as_str(), now()],
    )?;
    let agent = rows::get_agent(tx, agent)?;
    record(tx, Change::Agent { agent }, out)
}

/// The first task of an agent's own queue; `?1` is the agent.
const OWN_NEXT: &str = "SELECT id FROM tasks WHERE status = 'queued' AND assignee = ?1 \
                        ORDER BY position, id LIMIT 1";
/// The first unassigned task of a project's pool; `?1` is the project.
const POOL_NEXT: &str = "SELECT id FROM tasks WHERE status = 'queued' AND assignee IS NULL \
                         AND project = ?1 ORDER BY position, id LIMIT 1";
/// Whether the user created a task the agent may take, or wrote on one (which reopens a
/// done task), after the agent's last turn event, the one that set it waiting. What the
/// user writes carries no author name. `?1` is the agent, `?2` its pool's project or NULL.
const QUEUED_BY_USER_SINCE_TURN: &str = "SELECT EXISTS (SELECT 1 FROM tasks t, agents a \
     WHERE a.id = ?1 AND t.status = 'queued' \
     AND (t.assignee = a.id OR (t.assignee IS NULL AND t.project = ?2)) \
     AND ((t.created_by_name IS NULL AND t.created_at > a.turn_at) \
          OR EXISTS (SELECT 1 FROM comments c WHERE c.task = t.id \
                     AND c.author_name IS NULL AND c.created_at > a.turn_at)))";

/// The first queued task of the agent's own queue, then of its project's pool when its
/// scope allows. One statement each, so two agents can never take the same task.
fn claim_next(tx: &Transaction, agent: &Agent) -> Result<Option<TaskId>> {
    let at = now();
    let own = tx
        .query_row(
            &format!(
                "UPDATE tasks SET status = 'in_progress', claimed_at = ?2, updated_at = ?2 \
                 WHERE id = ({OWN_NEXT}) AND status = 'queued' RETURNING id"
            ),
            params![agent.id, at],
            |row| row.get(0),
        )
        .optional()?;
    let Some(project) = pool(agent).filter(|_| own.is_none()) else {
        return Ok(own);
    };
    Ok(tx
        .query_row(
            &format!(
                "UPDATE tasks SET status = 'in_progress', assignee = ?2, claimed_at = ?3, \
                                  updated_at = ?3 \
                 WHERE id = ({POOL_NEXT}) AND status = 'queued' RETURNING id"
            ),
            params![project, agent.id, at],
            |row| row.get(0),
        )
        .optional()?)
}

/// The task [`claim_next`] would take, left queued.
fn next_for(conn: &Connection, agent: &Agent) -> Result<Option<TaskId>> {
    let own = conn
        .query_row(OWN_NEXT, params![agent.id], |row| row.get(0))
        .optional()?;
    let Some(project) = pool(agent).filter(|_| own.is_none()) else {
        return Ok(own);
    };
    Ok(conn
        .query_row(POOL_NEXT, params![project], |row| row.get(0))
        .optional()?)
}

/// A turn that ended with a question to the user, or was cut by a failure, leaves the
/// agent waiting for the user, so that a task does not bury the question or run into the
/// failure again. A task the user queued or wrote on in Tasket since then says the user
/// went on there, as a prompt typed in the terminal does.
fn user_queued_since_wait(conn: &Connection, agent: &Agent) -> Result<bool> {
    Ok(conn.query_row(
        QUEUED_BY_USER_SINCE_TURN,
        params![agent.id, pool(agent)],
        |row| row.get(0),
    )?)
}

/// The project whose pool the agent takes from by itself, when its scope allows.
fn pool(agent: &Agent) -> Option<&str> {
    (agent.auto_take == AutoTake::NamedAndProject)
        .then_some(agent.project.as_deref())
        .flatten()
}

fn claim_task(tx: &Transaction, agent: &Agent, id: TaskId) -> Result<Option<TaskId>> {
    Ok(tx
        .query_row(
            "UPDATE tasks SET status = 'in_progress', assignee = ?2, claimed_at = ?3, \
                              updated_at = ?3 \
             WHERE id = ?1 AND status = 'queued' RETURNING id",
            params![id, agent.id, now()],
            |row| row.get(0),
        )
        .optional()?)
}

/// A named task may be claimed from the agent's own queue or its project's pool.
fn check_claimable(tx: &Transaction, agent: &Agent, id: TaskId) -> Result<()> {
    let task = rows::get_task(tx, id)?;
    if task.status != TaskStatus::Queued {
        return Err(CoreError::Conflict(format!(
            "task #{id} is {}, not queued",
            task.status
        )));
    }
    match (&task.assignee_name, task.assignee) {
        (_, Some(owner)) if owner == agent.id => Ok(()),
        (Some(owner), Some(_)) => Err(CoreError::Conflict(format!(
            "task #{id} is assigned to {owner}; it has to be reassigned first"
        ))),
        _ if task.project.is_some() && task.project == agent.project => Ok(()),
        _ => Err(CoreError::Conflict(format!(
            "task #{id} is not in your queue or your project's pool; assign it first"
        ))),
    }
}

fn set_status(tx: &Transaction, task: &Task, status: TaskStatus, at: i64) -> Result<()> {
    if status == task.status {
        return Ok(());
    }
    match status {
        TaskStatus::Blocked => Err(CoreError::Invalid(
            "a task goes on hold through a comment with question: true".into(),
        )),
        TaskStatus::InProgress => Err(CoreError::Invalid(
            "a task goes in progress when an agent claims it".into(),
        )),
        TaskStatus::Queued if task.kind == TaskKind::Question => Err(CoreError::Invalid(
            "a question is not queued: its agent asks it again".into(),
        )),
        TaskStatus::Queued => {
            tx.execute(
                "UPDATE tasks SET status = 'queued', claimed_at = NULL, finished_at = NULL, \
                 result = NULL WHERE id = ?1",
                [task.id],
            )?;
            // Back from a question, it goes first, however it got unblocked (section 7).
            if task.status == TaskStatus::Blocked {
                let front = end_position(tx, Place::Front)?;
                tx.execute(
                    "UPDATE tasks SET position = ?2 WHERE id = ?1",
                    params![task.id, front],
                )?;
            }
            Ok(())
        }
        TaskStatus::Done | TaskStatus::Cancelled => {
            // Closing a closed task keeps the time it was first closed. A reopened task
            // keeps the time it was done before, so it closes now.
            tx.execute(
                "UPDATE tasks SET status = ?2, finished_at = CASE \
                 WHEN status IN ('done', 'cancelled') THEN COALESCE(finished_at, ?3) ELSE ?3 END \
                 WHERE id = ?1",
                params![task.id, status.as_str(), at],
            )?;
            Ok(())
        }
    }
}

/// A position before every task (`Front`) or after every task (`Back`).
fn end_position(tx: &Transaction, place: Place) -> Result<f64> {
    let (sql, step) = match place {
        Place::Front => ("SELECT MIN(position) FROM tasks", -1.0),
        _ => ("SELECT MAX(position) FROM tasks", 1.0),
    };
    let edge: Option<f64> = tx.query_row(sql, [], |row| row.get(0))?;
    Ok(edge.map_or(0.0, |edge| edge + step))
}

fn place_position(
    tx: &Transaction,
    id: TaskId,
    place: Place,
    out: &mut Vec<tasket_types::Event>,
) -> Result<f64> {
    let (anchor, before) = match place {
        Place::Front | Place::Back => return end_position(tx, place),
        Place::Before(anchor) => (anchor, true),
        Place::After(anchor) => (anchor, false),
    };
    if anchor == id {
        return Err(CoreError::Invalid(
            "a task cannot move next to itself".into(),
        ));
    }
    let at = rows::get_task(tx, anchor)?.position;
    let sql = if before {
        "SELECT MAX(position) FROM tasks WHERE position < ?1 AND id != ?2"
    } else {
        "SELECT MIN(position) FROM tasks WHERE position > ?1 AND id != ?2"
    };
    let neighbour: Option<f64> = tx.query_row(sql, params![at, id], |row| row.get(0))?;
    let Some(neighbour) = neighbour else {
        return Ok(if before { at - 1.0 } else { at + 1.0 });
    };
    let middle = (at + neighbour) / 2.0;
    if middle != at && middle != neighbour {
        return Ok(middle);
    }
    // Repeated moves into one gap used up its precision: spread the queue out again.
    tx.execute(
        "UPDATE tasks SET position = ranked.n \
         FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY position, id) AS n FROM tasks) AS ranked \
         WHERE tasks.id = ranked.id",
        [],
    )?;
    let all: Vec<TaskId> = {
        let mut stmt = tx.prepare("SELECT id FROM tasks")?;
        stmt.query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for task in all {
        record(tx, task_change(&rows::get_task(tx, task)?), out)?;
    }
    place_position(tx, id, place, out)
}

/// The author columns: agent id and name, both NULL for the user.
fn author(tx: &Transaction, by: Option<AgentId>) -> Result<(Option<AgentId>, Option<String>)> {
    match by {
        Some(id) => Ok((Some(id), Some(rows::get_agent(tx, id)?.name))),
        None => Ok((None, None)),
    }
}

/// The element a question is about. A page alone is about the page as a whole; an element
/// without one is on the page its task was filed from.
fn anchor(
    page: Option<&str>,
    element: Option<&str>,
    task: Option<&Task>,
) -> Result<Option<Anchor>> {
    let (page, element) = (non_empty(page), non_empty(element));
    if page.is_none() && element.is_none() {
        return Ok(None);
    }
    let own = task.and_then(|task| {
        let filed_on = task
            .context
            .as_ref()
            .and_then(Context::page)
            .map(|capture| capture.page.url.as_str());
        filed_on.or(task.anchor.as_ref().map(|anchor| anchor.page.as_str()))
    });
    let page = page.or(own).ok_or_else(|| {
        CoreError::Invalid("name the page the element is on, as a URL, with `page`".into())
    })?;
    if !(page.starts_with("http://") || page.starts_with("https://")) {
        return Err(CoreError::Invalid(format!(
            "{page:?} is no page: give its whole URL, as the browser shows it"
        )));
    }
    Ok(Some(Anchor {
        page: page.to_owned(),
        element: element.map(str::to_owned),
    }))
}

fn to_json(anchor: &Anchor) -> String {
    serde_json::to_string(anchor).expect("anchors serialize")
}

/// A question's points as the column holds them: none when it lists none.
fn points_json(points: &[Point], question: bool) -> Result<Option<String>> {
    if points.is_empty() {
        return Ok(None);
    }
    if !question {
        return Err(CoreError::Invalid(
            "only a question lists points to decide".into(),
        ));
    }
    points::check(points).map_err(CoreError::Invalid)?;
    Ok(Some(
        serde_json::to_string(points).expect("points serialize"),
    ))
}

/// The user's picks on the points of the question `task` waits on, as words.
fn picked(tx: &Transaction, task: &Task, req: &NewComment) -> Result<String> {
    if req.picks.is_empty() {
        return Ok(String::new());
    }
    if req.by.is_some() || task.status != TaskStatus::Blocked {
        return Err(CoreError::Conflict(format!(
            "#{} waits for no answer of the user's to pick options in",
            task.id
        )));
    }
    let (asked, points) = if task.kind == TaskKind::Question {
        (None, task.points.clone())
    } else {
        let asked: Option<(CommentId, Option<String>)> = tx
            .query_row(
                "SELECT id, points FROM comments WHERE task = ?1 AND kind = 'question' \
                 ORDER BY id DESC LIMIT 1",
                [task.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (id, points) = asked.unzip();
        let points = points
            .flatten()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        (id, points)
    };
    if req.picks_on != asked {
        return Err(CoreError::Conflict(format!(
            "#{} waits on another question now than the one these options were picked in",
            task.id
        )));
    }
    if points.is_empty() {
        return Err(CoreError::Invalid(
            "the question lists no points to pick options in".into(),
        ));
    }
    points::answer_text(&points, &req.picks).map_err(CoreError::Invalid)
}

fn check_reply(tx: &Transaction, task: TaskId, reply_to: CommentId) -> Result<()> {
    let of: Option<TaskId> = tx
        .query_row(
            "SELECT task FROM comments WHERE id = ?1",
            [reply_to],
            |row| row.get(0),
        )
        .optional()?;
    if of == Some(task) {
        return Ok(());
    }
    Err(CoreError::Invalid(format!(
        "c{reply_to} is no comment of task #{task}"
    )))
}

fn title_from(body: &str) -> String {
    let line = body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if line.chars().count() <= TITLE_LIMIT {
        return line.to_owned();
    }
    let cut: String = line.chars().take(TITLE_LIMIT - 3).collect();
    format!("{}...", cut.trim_end())
}

fn required<'a>(text: &'a str, what: &str) -> Result<&'a str> {
    non_empty(Some(text)).ok_or_else(|| CoreError::Invalid(format!("the {what} is empty")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_come_from_the_first_line() {
        assert_eq!(title_from("\n  Fix the label\nmore"), "Fix the label");
        let long = "x".repeat(100);
        let title = title_from(&long);
        assert_eq!(title.chars().count(), TITLE_LIMIT);
        assert!(title.ends_with("..."));
    }
}

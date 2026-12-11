use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, params};
use tasket_types::{
    Agent, AgentId, AgentPatch, AgentView, Change, Client, Event, Millis, ProcessRef,
    RegisterAgent, SessionSource, TaskId, Turn, USER_NAME,
};

use crate::rows::{self, AGENT_SELECT};
use crate::tasks::{set_turn, task_change};
use crate::{CoreError, Result, Store, names, news, non_empty, now, projects, record};

impl Store {
    /// Registers a session, or refreshes the agent it already has. Idempotent.
    ///
    /// With a Claude Code process, a SessionStart with `source: clear` moves the agent
    /// of the process's previous session to the new session id, so `/clear` keeps the
    /// agent's name, queue and held task (plan section 12, spike 1).
    pub fn register(&mut self, req: &RegisterAgent) -> Result<AgentView> {
        let key = req.session_key.trim();
        if key.is_empty() {
            return Err(CoreError::Invalid("the session key is empty".into()));
        }
        let cwd = non_empty(req.cwd.as_deref());
        let project = non_empty(req.project.as_deref());
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let at = now();
        // Only a session start says which session a process runs now: the bridge may
        // still register with the id it was spawned with, from before a `/clear`.
        if let (Some(process), Some(source)) = (req.process, req.source) {
            if source == SessionSource::Clear {
                move_after_clear(&tx, req.client, process, key)?;
            }
            tx.execute(
                "INSERT INTO processes (pid, start, client, session_key, seen_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (pid, start) DO UPDATE SET client = excluded.client, \
                     session_key = excluded.session_key, seen_at = excluded.seen_at",
                params![process.pid, process.start, req.client.as_str(), key, at],
            )?;
        }
        // A session start leaves the agent waiting for its first prompt; a `register`
        // tool call comes from inside a turn. A compaction happens mid-turn and changes
        // nothing.
        let turn = match req.source {
            Some(SessionSource::Compact) => None,
            Some(_) => Some(Turn::Idle),
            None => Some(Turn::Busy),
        };
        let id = match find_by_session(&tx, req.client, key)? {
            Some(agent) => {
                tx.execute(
                    "UPDATE agents SET cwd = COALESCE(?2, cwd), project = COALESCE(?3, project), \
                     last_seen = ?4, ended_at = NULL, turn = COALESCE(?5, turn) WHERE id = ?1",
                    params![agent.id, cwd, project, at, turn.map(Turn::as_str)],
                )?;
                agent.id
            }
            None => {
                let name = names::pick(&tx, key)?;
                tx.execute(
                    "INSERT INTO agents (name, client, session_key, cwd, project, note, turn, \
                     last_seen, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                    params![
                        name,
                        req.client.as_str(),
                        key,
                        cwd,
                        project,
                        default_note(project.or(cwd)),
                        turn.unwrap_or(Turn::Busy).as_str(),
                        at
                    ],
                )?;
                tx.last_insert_rowid()
            }
        };
        // A session start sets the turn: word of a turn from before it, as from the
        // session a `/clear` ended, is late. Not a `register` call, which comes at any
        // moment of a turn and would make a cut that is on its way look late.
        if req.source.is_some() && turn.is_some() {
            turn_event(&tx, id, at)?;
        }
        if let Some(project) = project {
            projects::note_in(&tx, project, &mut out)?;
        }
        let agent = rows::get_agent(&tx, id)?;
        record(
            &tx,
            Change::Agent {
                agent: agent.clone(),
            },
            &mut out,
        )?;
        let view = rows::view(&tx, agent)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(view)
    }

    pub fn agent(&self, id: AgentId) -> Result<AgentView> {
        rows::view(&self.conn, rows::get_agent(&self.conn, id)?)
    }

    pub fn agent_by_session(&self, client: Client, key: &str) -> Result<Option<AgentView>> {
        find_by_session(&self.conn, client, key)?
            .map(|agent| rows::view(&self.conn, agent))
            .transpose()
    }

    pub fn agent_by_name(&self, name: &str) -> Result<AgentView> {
        rows::view(&self.conn, rows::agent_by_name(&self.conn, name)?)
    }

    /// The agent of the current session of the first process the server knows, or of
    /// `spawn` when it knows none of them yet (a call racing the SessionStart hook).
    pub fn agent_by_process(
        &self,
        client: Client,
        spawn: &str,
        procs: &[ProcessRef],
    ) -> Result<Option<AgentView>> {
        let mut key = spawn.to_owned();
        for process in procs {
            let current: Option<String> = self
                .conn
                .query_row(
                    "SELECT session_key FROM processes WHERE pid = ?1 AND start = ?2 \
                     AND client = ?3",
                    params![process.pid, process.start, client.as_str()],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(current) = current {
                key = current;
                break;
            }
        }
        self.agent_by_session(client, &key)
    }

    /// All agents, the most recently seen first.
    pub fn agents(&self, include_ended: bool) -> Result<Vec<AgentView>> {
        let filter = if include_ended {
            ""
        } else {
            " WHERE ended_at IS NULL"
        };
        let mut stmt = self
            .conn
            .prepare(&format!("{AGENT_SELECT}{filter} ORDER BY last_seen DESC"))?;
        let agents = stmt
            .query_map([], rows::agent)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        agents
            .into_iter()
            .map(|agent| rows::view(&self.conn, agent))
            .collect()
    }

    pub fn update_agent(&mut self, id: AgentId, patch: &AgentPatch) -> Result<AgentView> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        rows::get_agent(&tx, id)?;
        if let Some(name) = &patch.name {
            let name = name.trim();
            if name.is_empty() {
                return Err(CoreError::Invalid("the name is empty".into()));
            }
            if name.eq_ignore_ascii_case(USER_NAME) {
                return Err(CoreError::Invalid(format!(
                    "{USER_NAME:?} stands for the user; pick another name"
                )));
            }
            if rows::find_agent_by_name(&tx, name)?.is_some_and(|other| other.id != id) {
                return Err(CoreError::Conflict(format!(
                    "another agent is called {name}"
                )));
            }
            tx.execute(
                "UPDATE agents SET name = ?2 WHERE id = ?1",
                params![id, name],
            )?;
            // Its tasks carry the assignee's name.
            let assigned: Vec<TaskId> = {
                let mut stmt = tx.prepare("SELECT id FROM tasks WHERE assignee = ?1")?;
                stmt.query_map([id], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            for task in assigned {
                record(&tx, task_change(&rows::get_task(&tx, task)?), &mut out)?;
            }
        }
        if let Some(note) = &patch.note {
            let note = Some(note.trim()).filter(|note| !note.is_empty());
            tx.execute(
                "UPDATE agents SET note = ?2 WHERE id = ?1",
                params![id, note],
            )?;
        }
        if let Some(paused) = patch.paused {
            tx.execute(
                "UPDATE agents SET paused = ?2 WHERE id = ?1",
                params![id, paused],
            )?;
        }
        if let Some(auto_take) = patch.auto_take {
            tx.execute(
                "UPDATE agents SET auto_take = ?2 WHERE id = ?1",
                params![id, auto_take.as_str()],
            )?;
        }
        let agent = rows::get_agent(&tx, id)?;
        record(
            &tx,
            Change::Agent {
                agent: agent.clone(),
            },
            &mut out,
        )?;
        let view = rows::view(&tx, agent)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(view)
    }

    /// The user sent the agent a prompt (UserPromptSubmit hook): it is busy, and no
    /// longer waits for an answer.
    pub fn agent_prompt(&mut self, id: AgentId) -> Result<AgentView> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        rows::get_agent(&tx, id)?;
        news::moved_on(&tx, id)?;
        turn_event(&tx, id, now())?;
        set_turn(&tx, id, Turn::Busy, &mut out)?;
        let view = rows::view(&tx, rows::get_agent(&tx, id)?)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(view)
    }

    /// A turn of the agent began (the `turn.start` of the plugin's hooks module): it is
    /// busy. Claude Code runs no UserPromptSubmit hook for a turn that starts by itself,
    /// as the turn of a prompt typed during the one before it does. Unlike a prompt, this
    /// says nothing of the user having moved on.
    ///
    /// `at` is when the turn began. Nobody waits for the call that says so, and the turn
    /// may be over by then: a start from before the agent's last turn event changes
    /// nothing, or it would leave the agent busy with no end to come.
    pub fn agent_turn(&mut self, id: AgentId, at: Millis) -> Result<AgentView> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let agent = rows::get_agent(&tx, id)?;
        if !turn_event(&tx, id, at)? {
            return rows::view(&tx, agent);
        }
        set_turn(&tx, id, Turn::Busy, &mut out)?;
        let view = rows::view(&tx, rows::get_agent(&tx, id)?)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(view)
    }

    /// The agent's turn ended with no Stop hook (Interrupt and StopFailure hooks), where
    /// nothing can be handed over. Stopped by a person, the agent is idle, and the wake
    /// brings what waits for it. After anything else it waits for the user: woken for a
    /// task after a failed request or a denied permission, it would run into the same
    /// again, each time it is tried. News still wakes it, once for each piece.
    ///
    /// `at` is when the turn ended. Nobody waits for the hook that says so, and the next
    /// turn may be running by then: a cut from before the agent's last turn event changes
    /// nothing.
    pub fn agent_cut(
        &mut self,
        id: AgentId,
        stopped_by_user: bool,
        at: Option<Millis>,
    ) -> Result<AgentView> {
        let turn = if stopped_by_user {
            Turn::Idle
        } else {
            Turn::Waiting
        };
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let agent = rows::get_agent(&tx, id)?;
        if !turn_event(&tx, id, at.unwrap_or_else(now))? {
            return rows::view(&tx, agent);
        }
        set_turn(&tx, id, turn, &mut out)?;
        let view = rows::view(&tx, rows::get_agent(&tx, id)?)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(view)
    }

    /// Its session ended (SessionEnd hook, not for `/clear`).
    pub fn agent_end(&mut self, id: AgentId) -> Result<AgentView> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        rows::get_agent(&tx, id)?;
        tx.execute(
            "UPDATE agents SET ended_at = ?2, last_seen = ?2, turn = 'idle' WHERE id = ?1",
            params![id, now()],
        )?;
        let agent = rows::get_agent(&tx, id)?;
        record(
            &tx,
            Change::Agent {
                agent: agent.clone(),
            },
            &mut out,
        )?;
        let view = rows::view(&tx, agent)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(view)
    }

    /// Deletes the agent. Its tasks lose their assignee, and a task it had in progress
    /// goes back to the queue.
    pub fn forget_agent(&mut self, id: AgentId) -> Result<()> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        rows::get_agent(&tx, id)?;
        forget_in(&tx, id, &mut out)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(())
    }
}

pub(crate) fn forget_in(tx: &Transaction, id: AgentId, out: &mut Vec<Event>) -> Result<()> {
    let tasks: Vec<TaskId> = {
        let mut stmt = tx.prepare("SELECT id FROM tasks WHERE assignee = ?1")?;
        stmt.query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    tx.execute(
        "UPDATE tasks SET status = 'queued', claimed_at = NULL \
         WHERE assignee = ?1 AND status = 'in_progress'",
        [id],
    )?;
    tx.execute(
        "UPDATE tasks SET assignee = NULL, updated_at = ?2 WHERE assignee = ?1",
        params![id, now()],
    )?;
    tx.execute("DELETE FROM agents WHERE id = ?1", [id])?;
    for task in tasks {
        record(tx, task_change(&rows::get_task(tx, task)?), out)?;
    }
    record(tx, Change::AgentForgotten { agent: id }, out)
}

fn move_after_clear(
    tx: &Transaction,
    client: Client,
    process: ProcessRef,
    key: &str,
) -> Result<()> {
    let previous: Option<String> = tx
        .query_row(
            "SELECT session_key FROM processes WHERE pid = ?1 AND start = ?2",
            params![process.pid, process.start],
            |row| row.get(0),
        )
        .optional()?;
    let Some(previous) = previous.filter(|previous| previous != key) else {
        return Ok(());
    };
    if find_by_session(tx, client, key)?.is_some() {
        return Ok(());
    }
    tx.execute(
        "UPDATE agents SET session_key = ?3 WHERE client = ?1 AND session_key = ?2",
        params![client.as_str(), previous, key],
    )?;
    Ok(())
}

fn find_by_session(
    conn: &rusqlite::Connection,
    client: Client,
    key: &str,
) -> Result<Option<Agent>> {
    Ok(conn
        .query_row(
            &format!("{AGENT_SELECT} WHERE client = ?1 AND session_key = ?2"),
            params![client.as_str(), key],
            rows::agent,
        )
        .optional()?)
}

/// "working on shop-web", from the last part of the project or working directory.
fn default_note(path: Option<&str>) -> Option<String> {
    let name = Path::new(path?).file_name()?.to_str()?;
    Some(format!("working on {name}"))
}

/// Whether word of the agent's turn from `at` is in order, and notes its time when it
/// is. The hooks that tell of a turn's start and of a cut are not waited for, so either
/// may come in after word of what happened later; such word is to be dropped. No time
/// counts as later than now, and a noted one that is later, as after the clock was set
/// back, counts for nothing: it must not shut out all word to come.
pub(crate) fn turn_event(tx: &Transaction, id: AgentId, at: Millis) -> Result<bool> {
    let now = now();
    let last: Millis = tx.query_row("SELECT turn_at FROM agents WHERE id = ?1", [id], |row| {
        row.get(0)
    })?;
    let at = at.min(now);
    if last <= now && at < last {
        return Ok(false);
    }
    tx.execute(
        "UPDATE agents SET turn_at = ?2 WHERE id = ?1",
        params![id, at],
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_noted_time_ahead_of_the_clock_shuts_out_nothing() {
        let mut store = Store::open_in_memory().unwrap();
        let paul = store
            .register(&RegisterAgent {
                client: Client::ClaudeCode,
                session_key: "s1".into(),
                cwd: None,
                project: None,
                source: Some(SessionSource::Startup),
                process: None,
            })
            .unwrap()
            .agent;
        // As after the clock was set back an hour.
        let ahead = now() + 3_600_000;
        store
            .conn
            .execute("UPDATE agents SET turn_at = ?1", [ahead])
            .unwrap();

        let began = store.agent_turn(paul.id, now() - 20).unwrap();
        assert_eq!(began.agent.turn, Turn::Busy);
        let cut = store.agent_cut(paul.id, true, Some(now() - 5)).unwrap();
        assert_eq!(cut.agent.turn, Turn::Idle);
    }
}

//! Migrations, applied in order and counted in SQLite's `user_version`.

use rusqlite::Connection;

const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE agents (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    client      TEXT NOT NULL,
    session_key TEXT NOT NULL,
    cwd         TEXT,
    project     TEXT,
    note        TEXT,
    auto_take   TEXT NOT NULL DEFAULT 'named',
    paused      INTEGER NOT NULL DEFAULT 0,
    turn        TEXT NOT NULL DEFAULT 'idle',
    last_seen   INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    ended_at    INTEGER,
    UNIQUE (client, session_key)
);

-- A Claude Code process and the session it runs now (plan section 12, spike 1).
CREATE TABLE processes (
    pid         INTEGER NOT NULL,
    start       INTEGER NOT NULL,
    client      TEXT NOT NULL,
    session_key TEXT NOT NULL,
    seen_at     INTEGER NOT NULL,
    PRIMARY KEY (pid, start)
);

CREATE TABLE tasks (
    id               INTEGER PRIMARY KEY,
    title            TEXT NOT NULL,
    body             TEXT NOT NULL,
    done_when        TEXT,
    status           TEXT NOT NULL,
    assignee         INTEGER REFERENCES agents (id) ON DELETE SET NULL,
    project          TEXT,
    position         REAL NOT NULL,
    -- Both NULL when the user filed it; the name stays after the agent is forgotten.
    created_by_agent INTEGER REFERENCES agents (id) ON DELETE SET NULL,
    created_by_name  TEXT,
    source           TEXT NOT NULL,
    context          TEXT,
    result           TEXT,
    created_at       INTEGER NOT NULL,
    claimed_at       INTEGER,
    finished_at      INTEGER,
    updated_at       INTEGER NOT NULL
);
CREATE INDEX tasks_queue ON tasks (status, assignee, position);
CREATE INDEX tasks_pool ON tasks (status, project, position);

CREATE TABLE comments (
    id           INTEGER PRIMARY KEY,
    task         INTEGER NOT NULL REFERENCES tasks (id) ON DELETE CASCADE,
    -- Both NULL for the user, as in tasks.
    author_agent INTEGER REFERENCES agents (id) ON DELETE SET NULL,
    author_name  TEXT,
    body         TEXT NOT NULL,
    kind         TEXT NOT NULL,
    created_at   INTEGER NOT NULL
);
CREATE INDEX comments_task ON comments (task, id);

CREATE TABLE events (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    at      INTEGER NOT NULL,
    payload TEXT NOT NULL
);
"#,
    r#"
CREATE TABLE pairings (
    id        INTEGER PRIMARY KEY,
    origin    TEXT NOT NULL,
    token     TEXT NOT NULL,
    paired_at INTEGER NOT NULL
);
"#,
    r#"
CREATE TABLE attachments (
    id         INTEGER PRIMARY KEY,
    task       INTEGER REFERENCES tasks (id) ON DELETE CASCADE,
    mime       TEXT NOT NULL,
    size       INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX attachments_task ON attachments (task);
"#,
    r#"
CREATE TABLE projects (
    name       TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL
);
CREATE TABLE project_urls (
    prefix  TEXT PRIMARY KEY,
    project TEXT NOT NULL REFERENCES projects (name) ON DELETE CASCADE
);
INSERT INTO projects (name, created_at)
    SELECT project, MIN(created_at) FROM (
        SELECT project, created_at FROM agents
        UNION ALL SELECT project, created_at FROM tasks
    ) WHERE project IS NOT NULL GROUP BY project;
"#,
    // Nothing to backfill: no client wrote a page's context before this.
    r#"
ALTER TABLE tasks ADD COLUMN page TEXT;
CREATE INDEX tasks_page ON tasks (page);
"#,
    // A forgotten agent's id moves from `id`, which collided with the event's own id, to
    // `agent`, so stored events still replay.
    r#"
UPDATE events
    SET payload = json_set(json_remove(payload, '$.id'), '$.agent', json_extract(payload, '$.id'))
    WHERE json_extract(payload, '$.kind') = 'agent_forgotten';
"#,
    // Phase 7. What is there counts as seen by the user and handed to its agent.
    r#"
ALTER TABLE comments ADD COLUMN reply_to INTEGER REFERENCES comments (id) ON DELETE SET NULL;
ALTER TABLE comments ADD COLUMN anchor TEXT;
ALTER TABLE tasks ADD COLUMN kind TEXT NOT NULL DEFAULT 'task';
ALTER TABLE tasks ADD COLUMN anchor TEXT;
-- The last comment the user has seen, and the last one handed to the task's agent.
ALTER TABLE tasks ADD COLUMN seen_comment INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tasks ADD COLUMN handed_comment INTEGER NOT NULL DEFAULT 0;
-- Stops in a row that handed news over, with no prompt or tool call between.
ALTER TABLE agents ADD COLUMN news_handed INTEGER NOT NULL DEFAULT 0;
UPDATE tasks SET seen_comment =
    COALESCE((SELECT MAX(id) FROM comments WHERE comments.task = tasks.id), 0);
UPDATE tasks SET handed_comment = seen_comment;
"#,
    // Phase 7b. An attachment may be a comment's and any file; `mime` is free text from
    // here on, which the column took all along.
    r#"
ALTER TABLE attachments ADD COLUMN comment INTEGER REFERENCES comments (id) ON DELETE CASCADE;
ALTER TABLE attachments ADD COLUMN name TEXT;
CREATE INDEX attachments_comment ON attachments (comment);
-- The summary a task was completed with.
ALTER TABLE comments ADD COLUMN done INTEGER NOT NULL DEFAULT 0;
"#,
    // An image's size in pixels, which tells whether an agent can be shown it inline. The
    // ones stored before have none: they were refused unless they could.
    r#"
ALTER TABLE attachments ADD COLUMN width INTEGER;
ALTER TABLE attachments ADD COLUMN height INTEGER;
"#,
    // Tasks can be deleted from here on. The highest number a deleted task had is kept,
    // so that no later task gets it: an agent's late call for #20 must not reach another
    // task.
    r#"
CREATE TABLE task_numbers (last INTEGER NOT NULL);
INSERT INTO task_numbers (last) VALUES (0);
"#,
    // The server's settings, a row each; one that has no row has its default.
    r#"
CREATE TABLE settings (
    name  TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#,
    // What a question asks the user to decide, each point with its options, as JSON: a
    // comment's, or a question task's own.
    r#"
ALTER TABLE comments ADD COLUMN points TEXT;
ALTER TABLE tasks ADD COLUMN points TEXT;
"#,
    // When the agent's turn last began or ended, as far as its hooks told: word of what
    // happened before that comes in late and is dropped.
    r#"
ALTER TABLE agents ADD COLUMN turn_at INTEGER NOT NULL DEFAULT 0;
"#,
];

pub(crate) fn migrate(conn: &mut Connection) -> crate::Result<()> {
    let applied: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let known = MIGRATIONS.len() as i64;
    if applied > known {
        return Err(crate::CoreError::Conflict(format!(
            "the database has schema version {applied}; this tasket knows up to {known}"
        )));
    }
    for (version, sql) in (1..).zip(MIGRATIONS).skip(applied as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use tasket_types::Change;

    use super::*;

    #[test]
    fn stored_forgotten_agents_move_to_their_own_field() {
        let mut conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..5] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 5).unwrap();
        conn.execute(
            "INSERT INTO events (at, payload) VALUES (1, ?1)",
            [r#"{"kind":"agent_forgotten","id":3}"#],
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        let payload: String = conn
            .query_row("SELECT payload FROM events", [], |row| row.get(0))
            .unwrap();
        let change: Change = serde_json::from_str(&payload).unwrap();
        assert_eq!(change, Change::AgentForgotten { agent: 3 });
    }

    #[test]
    fn what_was_stored_before_comments_took_attachments_reads_on() {
        let mut conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..7] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 7).unwrap();
        conn.execute_batch(
            "INSERT INTO tasks (id, title, body, status, position, source, created_at, \
                 updated_at) VALUES (1, 'T', 'T', 'done', 1, 'cli', 1, 1);
             INSERT INTO comments (task, author_name, body, kind, created_at) \
                 VALUES (1, 'Paul', 'Looked at it', 'note', 1);
             INSERT INTO attachments (task, mime, size, created_at) \
                 VALUES (1, 'image/png', 10, 1);",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        let detail = crate::rows::get_detail(&conn, 1).unwrap();
        assert!(!detail.comments[0].done);
        // Unseen as before: no summary, so it still counts.
        assert_eq!(detail.task.new_comments, 1);
        let image = &detail.attachments[0];
        assert_eq!((image.comment, image.name.as_deref()), (None, None));
        assert_eq!(image.file_name(), "1.png");
    }
}

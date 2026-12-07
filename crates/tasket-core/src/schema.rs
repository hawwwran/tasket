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

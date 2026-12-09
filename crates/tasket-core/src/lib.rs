//! Tasket's domain logic over one SQLite database.
//!
//! Only the server opens the database; everything else goes through its HTTP API
//! (plan section 4). `Store` methods run each change in one transaction and record
//! an event for it in the same transaction. The server drains those events with
//! `take_events` and streams them to clients.

mod agents;
mod attachments;
mod names;
mod news;
mod pairings;
mod projects;
mod rows;
mod schema;
mod settings;
mod tasks;

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, Transaction};
use tasket_types::{Attachment, Change, Event, EventId, Millis};

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("{0} not found")]
    NotFound(String),
    /// The request itself is wrong.
    #[error("{0}")]
    Invalid(String),
    /// The request is fine but the state does not allow it.
    #[error("{0}")]
    Conflict(String),
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
}

pub type Result<T> = std::result::Result<T, CoreError>;

/// Agents and processes not seen for this long are forgotten (plan section 5).
const FORGET_AFTER: Millis = 30 * 24 * 60 * 60 * 1000;
/// Events older than this are dropped; a client away longer reloads everything.
const KEEP_EVENTS: Millis = 7 * 24 * 60 * 60 * 1000;

/// What a client resuming its event stream gets.
#[derive(Debug)]
pub enum Replay {
    Events(Vec<Event>),
    /// Events it missed were dropped, or it saw another database's events: it has to
    /// load everything again.
    Gap,
}

pub struct Store {
    conn: Connection,
    /// Events committed since the last `take_events`.
    events: Vec<Event>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        schema::migrate(&mut conn)?;
        Ok(Self {
            conn,
            events: Vec::new(),
        })
    }

    /// Events committed since the last call, oldest first.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Stored events after `after`, oldest first, for a client resuming its stream.
    pub fn events_since(&self, after: EventId) -> Result<Replay> {
        let last = self.last_event_id()?;
        let oldest: Option<EventId> =
            self.conn
                .query_row("SELECT MIN(id) FROM events", [], |row| row.get(0))?;
        if after > last || after + 1 < oldest.unwrap_or(last + 1) {
            return Ok(Replay::Gap);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT id, at, payload FROM events WHERE id > ?1 ORDER BY id")?;
        let rows = stmt.query_map([after], |row| {
            let payload: String = row.get(2)?;
            let change = serde_json::from_str(&payload).map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(
                    2,
                    rusqlite::types::Type::Text,
                    err.into(),
                )
            })?;
            Ok(Event {
                id: row.get(0)?,
                at: row.get(1)?,
                change,
            })
        })?;
        Ok(Replay::Events(rows.collect::<rusqlite::Result<_>>()?))
    }

    /// The id of the newest event ever recorded, 0 when there is none. SQLite keeps it
    /// in `sqlite_sequence`, so pruning does not lower it.
    pub fn last_event_id(&self) -> Result<EventId> {
        Ok(self.conn.query_row(
            "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'events'), 0)",
            [],
            |row| row.get(0),
        )?)
    }

    /// Forgets agents and processes unseen for 30 days, drops old events, and drops
    /// uploads no task took within a day. Returns those uploads: the caller removes
    /// their files.
    pub fn housekeeping(&mut self) -> Result<Vec<Attachment>> {
        let now = now();
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let stale: Vec<i64> = {
            let mut stmt = tx.prepare("SELECT id FROM agents WHERE last_seen < ?1")?;
            stmt.query_map([now - FORGET_AFTER], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        for id in stale {
            agents::forget_in(&tx, id, &mut out)?;
        }
        // A process row lives as long as its session's agent is seen.
        tx.execute(
            "DELETE FROM processes WHERE seen_at < ?1 AND NOT EXISTS (\
                 SELECT 1 FROM agents WHERE agents.client = processes.client \
                 AND agents.session_key = processes.session_key AND agents.last_seen >= ?1)",
            [now - FORGET_AFTER],
        )?;
        tx.execute("DELETE FROM events WHERE at < ?1", [now - KEEP_EVENTS])?;
        let dropped = attachments::drop_unclaimed(&tx, now)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(dropped)
    }
}

pub(crate) fn non_empty(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

/// The clock the store stamps what it keeps with: a caller that hands the store a time
/// hands it this one.
pub fn now() -> Millis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as Millis)
}

/// Stores an event in the transaction; it reaches `Store::events` after the commit.
pub(crate) fn record(tx: &Transaction, change: Change, out: &mut Vec<Event>) -> Result<()> {
    let at = now();
    let payload = serde_json::to_string(&change).expect("events serialize");
    tx.execute(
        "INSERT INTO events (at, payload) VALUES (?1, ?2)",
        rusqlite::params![at, payload],
    )?;
    out.push(Event {
        id: tx.last_insert_rowid(),
        at,
        change,
    });
    Ok(())
}

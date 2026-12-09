//! The server's settings: what the user set for this data dir, a row each in `settings`.
//! A setting nobody set has no row and its default.

use rusqlite::{Connection, OptionalExtension, params};
use tasket_types::{MAX_AUTODELETE_DAYS, Settings, SettingsPatch};

use crate::{CoreError, Result, Store};

const AUTODELETE_DAYS: &str = "autodelete_days";

impl Store {
    pub fn settings(&self) -> Result<Settings> {
        get(&self.conn)
    }

    pub fn update_settings(&mut self, patch: &SettingsPatch) -> Result<Settings> {
        if let Some(days) = patch.autodelete_days {
            if days > MAX_AUTODELETE_DAYS {
                return Err(CoreError::Invalid(format!(
                    "tasks are kept for at most {MAX_AUTODELETE_DAYS} days before they are deleted"
                )));
            }
            self.conn.execute(
                "INSERT INTO settings (name, value) VALUES (?1, ?2) \
                 ON CONFLICT (name) DO UPDATE SET value = excluded.value",
                params![AUTODELETE_DAYS, days.to_string()],
            )?;
        }
        get(&self.conn)
    }
}

pub(crate) fn get(conn: &Connection) -> Result<Settings> {
    let days: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE name = ?1",
            [AUTODELETE_DAYS],
            |row| row.get(0),
        )
        .optional()?;
    Ok(Settings {
        // A value this tasket cannot read deletes nothing.
        autodelete_days: days.and_then(|days| days.parse().ok()).unwrap_or(0),
    })
}

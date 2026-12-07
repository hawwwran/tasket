//! The browser extensions the user paired (plan section 4, Security). Their origins are
//! the only ones the server answers.

use rusqlite::{OptionalExtension, Row, params};
use tasket_types::{Pairing, PairingId};

use crate::{CoreError, Result, Store, now};

const COLUMNS: &str = "id, origin, paired_at";

impl Store {
    /// Records a paired extension. One origin may be paired more than once: a store
    /// extension has the same id in every browser profile.
    pub fn pair(&mut self, origin: &str, token: &str) -> Result<Pairing> {
        Ok(self.conn.query_row(
            &format!(
                "INSERT INTO pairings (origin, token, paired_at) VALUES (?1, ?2, ?3) \
                 RETURNING {COLUMNS}"
            ),
            params![origin, token, now()],
            pairing,
        )?)
    }

    /// Every pairing with its token, for the server's guard.
    pub fn pairing_tokens(&self) -> Result<Vec<(Pairing, String)>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {COLUMNS}, token FROM pairings"))?;
        let rows = stmt.query_map([], |row| Ok((pairing(row)?, row.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn pairings(&self) -> Result<Vec<Pairing>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {COLUMNS} FROM pairings ORDER BY id"))?;
        let rows = stmt.query_map([], pairing)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn unpair(&mut self, id: PairingId) -> Result<Pairing> {
        self.conn
            .query_row(
                &format!("DELETE FROM pairings WHERE id = ?1 RETURNING {COLUMNS}"),
                [id],
                pairing,
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound(format!("pairing {id}")))
    }
}

fn pairing(row: &Row) -> rusqlite::Result<Pairing> {
    Ok(Pairing {
        id: row.get(0)?,
        origin: row.get(1)?,
        paired_at: row.get(2)?,
    })
}

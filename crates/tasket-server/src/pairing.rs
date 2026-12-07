//! Pairing the browser extension (plan section 4, Security). `tasket pair` asks for a
//! code; the extension's options page trades it at `POST /pair` for a token of its own,
//! and its origin joins the ones the guard answers.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use tasket_types::{Pairing, PairingId};

use crate::secret;

pub(crate) const CODE_LIFETIME: Duration = Duration::from_secs(120);
/// Wrong codes tolerated before the pending code is cancelled, so that it cannot be
/// guessed: the user then asks for a new one.
const ATTEMPTS: u32 = 5;

pub(crate) struct Pairings {
    codes: Mutex<Codes>,
    /// Origin and token of every pairing, as the store has them.
    extensions: RwLock<HashMap<PairingId, (String, String)>>,
}

#[derive(Default)]
struct Codes {
    /// The code and when it expires. A new code replaces it, so the reset counter never
    /// renews an older one.
    pending: Option<(String, Instant)>,
    failures: u32,
}

impl Pairings {
    pub(crate) fn new(paired: impl IntoIterator<Item = (Pairing, String)>) -> Self {
        let extensions = paired
            .into_iter()
            .map(|(pairing, token)| (pairing.id, (pairing.origin, token)))
            .collect();
        Self {
            codes: Mutex::default(),
            extensions: RwLock::new(extensions),
        }
    }

    /// A new code as the user types it: eight digits in two groups.
    pub(crate) fn issue(&self) -> Result<String, getrandom::Error> {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes)?;
        // The bias of a 64-bit number modulo 10^8 is far below one in a billion.
        let digits = format!("{:08}", u64::from_le_bytes(bytes) % 100_000_000);
        let mut codes = self.codes.lock().unwrap_or_else(PoisonError::into_inner);
        codes.pending = Some((digits.clone(), Instant::now() + CODE_LIFETIME));
        codes.failures = 0;
        Ok(format!("{}-{}", &digits[..4], &digits[4..]))
    }

    /// Takes the pending code, once. `origin` is only for the log.
    pub(crate) fn redeem(&self, typed: &str, origin: &str) -> bool {
        let digits: String = typed.chars().filter(char::is_ascii_digit).collect();
        let mut codes = self.codes.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((code, expires)) = codes.pending.take() else {
            return false;
        };
        if expires <= Instant::now() {
            return false;
        }
        if secret::same(code.as_bytes(), digits.as_bytes()) {
            return true;
        }
        codes.failures += 1;
        if codes.failures < ATTEMPTS {
            codes.pending = Some((code, expires));
        } else {
            tracing::warn!(
                "{ATTEMPTS} wrong pairing codes, the last from {origin}: the pending code is \
                 cancelled"
            );
        }
        false
    }

    pub(crate) fn allows(&self, origin: &str) -> bool {
        self.extensions
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|(known, _)| known == origin)
    }

    /// The pairing whose token this is.
    pub(crate) fn owner(&self, token: &str) -> Option<PairingId> {
        self.extensions
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(_, (_, known))| secret::same(known.as_bytes(), token.as_bytes()))
            .map(|(id, _)| *id)
    }

    pub(crate) fn has(&self, id: PairingId) -> bool {
        self.extensions
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&id)
    }

    /// Call with the store locked, so the store and this copy change in the same order.
    pub(crate) fn add(&self, pairing: Pairing, token: String) {
        self.extensions
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(pairing.id, (pairing.origin, token));
    }

    /// Call with the store locked, as `add`.
    pub(crate) fn remove(&self, id: PairingId) {
        self.extensions
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
}

/// The origin a browser gives an extension's pages and service worker. A web page
/// cannot send one of these.
pub(crate) fn is_extension(origin: &str) -> bool {
    ["chrome-extension://", "moz-extension://"]
        .iter()
        .filter_map(|scheme| origin.strip_prefix(scheme))
        .any(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_works_once() {
        let pairings = Pairings::new([]);
        let code = pairings.issue().unwrap();
        assert_eq!(code.len(), 9);
        assert!(pairings.redeem(&code.replace('-', " "), "test"));
        assert!(!pairings.redeem(&code, "test"));
    }

    #[test]
    fn wrong_codes_cancel_the_pending_one() {
        let pairings = Pairings::new([]);
        let code = pairings.issue().unwrap();
        for _ in 0..ATTEMPTS {
            assert!(!pairings.redeem("0000-000x", "test"));
        }
        assert!(!pairings.redeem(&code, "test"));
    }

    #[test]
    fn a_new_code_replaces_the_old_one() {
        let pairings = Pairings::new([]);
        let old = pairings.issue().unwrap();
        let new = pairings.issue().unwrap();
        assert!(old == new || !pairings.redeem(&old, "test"));
        assert!(pairings.redeem(&new, "test"));
    }

    #[test]
    fn only_extensions_have_extension_origins() {
        assert!(is_extension("chrome-extension://abcdefghijklmnop"));
        assert!(is_extension(
            "moz-extension://0b5e2c6a-1f7d-4c4e-9a43-7d6c1e2f3a4b"
        ));
        assert!(!is_extension("chrome-extension://"));
        assert!(!is_extension("https://example.org"));
        assert!(!is_extension("chrome-extension://abc/../x"));
    }
}

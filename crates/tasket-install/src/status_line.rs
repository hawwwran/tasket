//! The `statusLine` entry of a Claude Code `settings.json` (plan section 5).
//!
//! Install wrote it until the plugin got a hooks module that draws the line on every
//! surface, the terminal's status row included. It now takes out what an earlier install
//! wrote and writes none. An entry with `--keep` is one the user set by hand, for a
//! Claude Code without hooks modules, and stays until Tasket is taken out.

use std::path::Path;

use serde_json::Value;

use crate::binaries::is_tasket;
use crate::shell;

pub(crate) const KEY: &str = "statusLine";
/// After `tasket statusline`, it marks an entry as set by hand.
const KEEP: &str = "--keep";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusLineState {
    Missing,
    /// Runs `tasket statusline`: what an install before the plugin's module wrote.
    Old {
        command: String,
    },
    /// Runs `tasket statusline --keep`: set by hand.
    Kept {
        command: String,
    },
    /// Another tool's status line.
    Taken {
        command: String,
    },
    /// `settings.json` could not be read or is not a JSON object.
    Unreadable {
        reason: String,
    },
}

impl StatusLineState {
    /// Tasket's, which taking Tasket out removes.
    pub fn is_tasket(&self) -> bool {
        matches!(self, Self::Old { .. } | Self::Kept { .. })
    }

    /// What a check says of it; nothing of an entry that is not Tasket's.
    pub fn describe(&self) -> Option<String> {
        match self {
            Self::Missing | Self::Taken { .. } => None,
            Self::Old { command } => Some(format!(
                "status line: `{command}`, from an earlier install; the plugin draws the \
                 line now, and install removes the entry once every config dir that reads \
                 the file gets the plugin"
            )),
            Self::Kept { command } => Some(format!(
                "status line: `{command}`, set by hand and left alone"
            )),
            Self::Unreadable { reason } => Some(format!("settings.json: {reason}")),
        }
    }
}

/// What the entry found in `settings.json` amounts to.
pub(crate) fn state(entry: Option<&Value>) -> StatusLineState {
    let command = match entry {
        None | Some(Value::Null) => return StatusLineState::Missing,
        Some(entry) => match entry.get("command").and_then(Value::as_str) {
            Some(command) => command.to_owned(),
            None => {
                return StatusLineState::Taken {
                    command: entry.to_string(),
                };
            }
        },
    };
    match words_after_statusline(&command) {
        Some(words) if words.iter().any(|word| word == KEEP) => StatusLineState::Kept { command },
        Some(_) => StatusLineState::Old { command },
        None => StatusLineState::Taken { command },
    }
}

/// The words after `statusline` of a command that runs `tasket statusline`; `None` for
/// any other command.
fn words_after_statusline(command: &str) -> Option<Vec<String>> {
    let mut words = shell::split(command)?.into_iter();
    (is_tasket(&words.next()?) && words.next()? == "statusline").then(|| words.collect())
}

/// The command to set by hand where Claude Code has no hooks modules: Claude Code runs it
/// through a shell, so the path is quoted where it needs it.
pub(crate) fn by_hand(tasket: &Path) -> String {
    format!(
        "{} statusline {KEEP}",
        shell::quote(&tasket.to_string_lossy())
    )
}

#[cfg(all(test, unix))]
mod tests {
    use serde_json::json;

    use super::*;

    fn check(command: &str) -> StatusLineState {
        state(Some(&json!({"type": "command", "command": command})))
    }

    #[test]
    fn an_entry_that_runs_tasket_statusline_is_an_earlier_installs() {
        for command in [
            "/home/u/.cargo/bin/tasket statusline",
            "'/home/u/.cargo/bin/tasket' statusline --compact",
            "~/.cargo/bin/tasket statusline",
            "tasket statusline",
            "\"/opt/my apps/tasket\" statusline",
            "/opt/my\\ apps/tasket statusline",
            // Its `tasket` may be gone: it is taken out all the same.
            "/old/tasket statusline",
        ] {
            assert_eq!(
                check(command),
                StatusLineState::Old {
                    command: command.into()
                },
                "{command}"
            );
        }
    }

    #[test]
    fn an_entry_marked_to_keep_is_the_users_and_others_are_another_tools() {
        let kept = by_hand(Path::new("/opt/my apps/tasket"));
        assert_eq!(kept, "'/opt/my apps/tasket' statusline --keep");
        for command in [kept.as_str(), "tasket statusline --compact --keep"] {
            let state = check(command);
            assert_eq!(
                state,
                StatusLineState::Kept {
                    command: command.into()
                }
            );
            assert!(state.is_tasket());
        }
        for command in [
            "~/.claude/statusline.sh",
            "tasket statusline | head -1",
            "npx ccstatusline --keep",
            "tasket hook stop",
            "tasket statusline # later",
        ] {
            let state = check(command);
            assert_eq!(
                state,
                StatusLineState::Taken {
                    command: command.into()
                },
                "{command}"
            );
            assert_eq!(state.describe(), None);
        }
        assert_eq!(state(None), StatusLineState::Missing);
        assert_eq!(state(Some(&Value::Null)), StatusLineState::Missing);
    }
}

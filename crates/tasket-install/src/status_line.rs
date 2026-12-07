//! The `statusLine` entry of a Claude Code `settings.json` (plan section 5).
//!
//! Claude Code runs its `command` through a shell, so the `tasket` path is quoted
//! where it needs it. The quoting is POSIX, right for Linux, macOS and Git Bash on
//! Windows; Windows without Git Bash runs the command in PowerShell, which waits for
//! Phase 6.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::binaries::find_on_path;
use crate::shell;

pub(crate) const KEY: &str = "statusLine";
/// Seconds between runs while the session is idle, so the queue count stays current;
/// without it the command runs only on events such as a new assistant message.
const REFRESH_SECONDS: u64 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusLineState {
    Missing,
    /// Runs `tasket statusline` from a path that exists.
    SetUp {
        tasket: PathBuf,
    },
    /// Runs `tasket statusline` from a path that no longer exists.
    Broken {
        tasket: PathBuf,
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
    pub fn is_set_up(&self) -> bool {
        matches!(self, Self::SetUp { .. })
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Missing => "status line: not set".to_owned(),
            Self::SetUp { tasket } => format!("status line: set up ({})", tasket.display()),
            Self::Broken { tasket } => format!(
                "status line: calls {}, which no longer exists",
                tasket.display()
            ),
            Self::Taken { command } => format!("status line: another tool's (`{command}`)"),
            Self::Unreadable { reason } => format!("status line: settings.json: {reason}"),
        }
    }
}

/// What the entry found in `settings.json` amounts to.
pub(crate) fn state(
    entry: Option<&Value>,
    home: &Path,
    path_var: Option<&OsStr>,
    is_file: &dyn Fn(&Path) -> bool,
) -> StatusLineState {
    let command = match entry {
        None | Some(Value::Null) => return StatusLineState::Missing,
        Some(entry) => match entry.get("command").and_then(Value::as_str) {
            Some(command) => command,
            None => {
                return StatusLineState::Taken {
                    command: entry.to_string(),
                };
            }
        },
    };
    let Some((program, _)) = tasket_words(command) else {
        return StatusLineState::Taken {
            command: command.to_owned(),
        };
    };
    let program = program.as_str();
    // A shell expands `~` only where it is not quoted.
    let tilde = command.trim_start().starts_with("~/");
    let tasket = if let Some(rest) = program.strip_prefix("~/").filter(|_| tilde) {
        Some(home.join(rest))
    } else if program.contains('/') || program.contains('\\') {
        Some(PathBuf::from(program))
    } else {
        find_on_path(program, path_var, is_file)
    };
    match tasket {
        Some(tasket) if is_file(&tasket) => StatusLineState::SetUp { tasket },
        Some(tasket) => StatusLineState::Broken { tasket },
        None => StatusLineState::Broken {
            tasket: PathBuf::from(program),
        },
    }
}

/// The program and the words after `statusline` of a command that runs
/// `tasket statusline`; `None` for any other command.
fn tasket_words(command: &str) -> Option<(String, Vec<String>)> {
    let mut words = shell::split(command)?.into_iter();
    let program = words.next()?;
    let is_tasket = Path::new(&program)
        .file_name()
        .is_some_and(|name| name == "tasket" || name == "tasket.exe");
    (is_tasket && words.next()? == "statusline").then(|| (program, words.collect()))
}

/// The entry Tasket writes: the user's entry with `type` and `command` set, and a
/// `refreshInterval` unless the user chose one. Other keys, such as `padding`, stay,
/// and so do arguments the user added after `tasket statusline`.
pub(crate) fn desired(current: Option<&Value>, tasket: &Path) -> Value {
    let mut entry = match current {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    let extra = entry
        .get("command")
        .and_then(Value::as_str)
        .and_then(tasket_words)
        .map(|(_, extra)| extra)
        .unwrap_or_default();
    entry.insert("type".into(), "command".into());
    entry.insert("command".into(), command(tasket, &extra).into());
    entry
        .entry("refreshInterval")
        .or_insert(REFRESH_SECONDS.into());
    Value::Object(entry)
}

fn command(tasket: &Path, extra: &[String]) -> String {
    let mut command = format!("{} statusline", shell::quote(&tasket.to_string_lossy()));
    for word in extra {
        command.push(' ');
        command.push_str(&shell::quote(word));
    }
    command
}

#[cfg(all(test, unix))]
mod tests {
    use serde_json::json;

    use super::*;

    fn check(entry: Value) -> StatusLineState {
        let is_file = |path: &Path| {
            path == Path::new("/home/u/.cargo/bin/tasket")
                || path == Path::new("/opt/my apps/tasket")
        };
        let var = std::env::join_paths(["/home/u/.cargo/bin"]).unwrap();
        state(Some(&entry), Path::new("/home/u"), Some(&var), &is_file)
    }

    #[test]
    fn recognises_tasket_in_its_usual_spellings() {
        let set_up = |path: &str| StatusLineState::SetUp {
            tasket: path.into(),
        };
        let cargo = "/home/u/.cargo/bin/tasket";
        for command in [
            "/home/u/.cargo/bin/tasket statusline",
            "'/home/u/.cargo/bin/tasket' statusline --compact",
            "~/.cargo/bin/tasket statusline",
            "tasket statusline",
        ] {
            assert_eq!(
                check(json!({"type": "command", "command": command})),
                set_up(cargo)
            );
        }
        assert_eq!(
            check(json!({"command": "\"/opt/my apps/tasket\" statusline"})),
            set_up("/opt/my apps/tasket")
        );
        assert_eq!(
            check(json!({"command": "/opt/my\\ apps/tasket statusline"})),
            set_up("/opt/my apps/tasket")
        );
    }

    #[test]
    fn a_tasket_that_is_gone_is_broken_and_others_are_taken() {
        assert_eq!(
            check(json!({"command": "/old/tasket statusline"})),
            StatusLineState::Broken {
                tasket: "/old/tasket".into()
            }
        );
        for command in [
            "~/.claude/statusline.sh",
            "tasket statusline | head -1",
            "npx ccstatusline",
            "tasket hook stop",
            "\"$HOME/tasket\" statusline",
            "tasket statusline # later",
        ] {
            assert_eq!(
                check(json!({"type": "command", "command": command})),
                StatusLineState::Taken {
                    command: command.into()
                },
                "{command}"
            );
        }
        assert_eq!(
            check(json!({"command": "\"~/.cargo/bin/tasket\" statusline"})),
            StatusLineState::Broken {
                tasket: "~/.cargo/bin/tasket".into()
            }
        );
        assert_eq!(
            state(None, Path::new("/home/u"), None, &|_| false),
            StatusLineState::Missing
        );
    }

    #[test]
    fn the_written_entry_keeps_the_users_keys() {
        let tasket = Path::new("/opt/my apps/tasket");
        let current =
            json!({"type": "command", "command": "x", "padding": 2, "refreshInterval": 30});
        assert_eq!(
            desired(Some(&current), tasket),
            json!({"type": "command", "command": "'/opt/my apps/tasket' statusline", "padding": 2, "refreshInterval": 30})
        );
        assert_eq!(
            desired(None, Path::new("/usr/bin/tasket")),
            json!({"type": "command", "command": "/usr/bin/tasket statusline", "refreshInterval": 5})
        );
        assert_eq!(shell::quote("/a/it's"), r"'/a/it'\''s'");
        assert_eq!(
            shell::split(&command(Path::new("/a/it's/tasket"), &[])).unwrap(),
            ["/a/it's/tasket", "statusline"]
        );
    }

    #[test]
    fn the_users_arguments_after_statusline_stay() {
        let current = json!({"command": "~/old/tasket statusline --compact 'two words'"});
        assert_eq!(
            desired(Some(&current), Path::new("/usr/bin/tasket"))["command"],
            "/usr/bin/tasket statusline --compact 'two words'"
        );
        let other = json!({"command": "npx ccstatusline --compact"});
        assert_eq!(
            desired(Some(&other), Path::new("/usr/bin/tasket"))["command"],
            "/usr/bin/tasket statusline"
        );
    }
}

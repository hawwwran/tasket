//! The Claude Code plugin: the files of `integrations/claude-code`, embedded at build
//! time and written to the data dir with the `tasket` path and version filled in, so
//! the CLI and the app install the same thing without a checkout (plan section 11).
//!
//! The written dir is a one-plugin marketplace. Claude Code loads a plugin of a
//! marketplace added from a local dir in place, so a rewrite reaches every session
//! that starts afterwards.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::files::write_atomic;
use crate::shell;

pub const MARKETPLACE_NAME: &str = "tasket";
/// `<plugin>@<marketplace>`, as `claude plugin` commands name it.
pub const PLUGIN_ID: &str = "tasket@tasket";

const TASKET: &str = "{{TASKET}}";
/// The same path as a word of a POSIX shell command: Claude Code runs a monitor's command
/// through a shell.
const TASKET_SH: &str = "{{TASKET_SH}}";
const VERSION: &str = "{{VERSION}}";

macro_rules! templates {
    ($($path:literal,)+) => {
        &[$(($path, include_str!(concat!("../../../integrations/claude-code/", $path))),)+]
    };
}

/// Every file of the marketplace; a test checks that none in the source dir is missing.
const TEMPLATES: &[(&str, &str)] = templates![
    ".claude-plugin/marketplace.json",
    "plugins/tasket/.claude-plugin/plugin.json",
    "plugins/tasket/.mcp.json",
    "plugins/tasket/hooks/hooks.json",
    "plugins/tasket/hooks/line.tsx",
    "plugins/tasket/hooks/wake.ts",
    "plugins/tasket/monitors/monitors.json",
    "plugins/tasket/skills/workflow/SKILL.md",
    "plugins/tasket/types/index.d.ts",
];

/// The plugin's MCP config, relative to the plugin's root.
const MCP_FILE: &str = ".mcp.json";

/// The marketplace dir: `<data dir>/integrations/claude-code`.
pub fn plugin_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("integrations").join("claude-code")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct File {
    pub path: &'static str,
    pub contents: String,
}

/// The files as they are written for this `tasket` and version.
pub(crate) fn render(tasket: &Path, version: &str) -> Vec<File> {
    let tasket = tasket.to_string_lossy();
    let tasket_sh = json_text(&shell::quote(&tasket));
    let tasket = json_text(&tasket);
    let version = json_text(version);
    TEMPLATES
        .iter()
        .map(|(path, template)| File {
            path,
            contents: template
                .replace(TASKET_SH, &tasket_sh)
                .replace(TASKET, &tasket)
                .replace(VERSION, &version),
        })
        .collect()
}

/// `text` escaped to sit between the quotes of a JSON string: every placeholder is in
/// one, or between the double quotes of a string of the hooks module, which reads the
/// same escapes.
fn json_text(text: &str) -> String {
    let quoted = Value::from(text).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesState {
    /// As this `tasket` writes them.
    Current,
    Missing,
    /// Written by another `tasket` or for another path, or changed since.
    Differ,
}

impl FilesState {
    pub fn describe(&self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Missing => "not written",
            Self::Differ => "out of date",
        }
    }
}

pub(crate) fn state(dir: &Path, files: &[File]) -> io::Result<FilesState> {
    let on_disk = match list_files(dir) {
        Ok(on_disk) => on_disk,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(FilesState::Missing),
        Err(err) => return Err(err),
    };
    if on_disk.is_empty() {
        return Ok(FilesState::Missing);
    }
    let expected: BTreeSet<PathBuf> = files.iter().map(|file| PathBuf::from(file.path)).collect();
    if on_disk != expected {
        return Ok(FilesState::Differ);
    }
    for file in files {
        if fs::read(dir.join(file.path))? != file.contents.as_bytes() {
            return Ok(FilesState::Differ);
        }
    }
    Ok(FilesState::Current)
}

/// Writes the files to `dir` and removes any other file there, such as one an older
/// version shipped.
pub(crate) fn write(dir: &Path, files: &[File]) -> crate::Result<()> {
    for file in files {
        let path = dir.join(file.path);
        write_atomic(&path, file.contents.as_bytes()).map_err(crate::io_error(&path))?;
    }
    let keep: BTreeSet<PathBuf> = files.iter().map(|file| PathBuf::from(file.path)).collect();
    let on_disk = list_files(dir).map_err(crate::io_error(dir))?;
    for extra in on_disk.difference(&keep) {
        let path = dir.join(extra);
        fs::remove_file(&path).map_err(crate::io_error(&path))?;
    }
    Ok(())
}

/// Paths of all files under `dir`, relative to it. Symlinks count as files and are
/// not followed.
fn list_files(dir: &Path) -> io::Result<BTreeSet<PathBuf>> {
    let mut found = BTreeSet::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        for entry in fs::read_dir(dir.join(&relative))? {
            let entry = entry?;
            let path = relative.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                pending.push(path);
            } else {
                found.insert(path);
            }
        }
    }
    Ok(found)
}

/// The `tasket` an installed copy of the plugin calls, read from its MCP entry.
pub(crate) fn called_tasket(plugin_root: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(plugin_root.join(MCP_FILE)).ok()?;
    let config: Value = serde_json::from_str(&text).ok()?;
    let command = config.pointer("/mcpServers/tasket/command")?.as_str()?;
    Some(PathBuf::from(command))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integrations/claude-code")
    }

    /// For working on the hooks module, not for running it: its tests, and what types
    /// them (`.claude-plugin/types` is laid by Claude Code and ignored by git).
    const DEV_ONLY: &[&str] = &[
        "plugins/tasket/.claude-plugin/types",
        "plugins/tasket/tests",
        "plugins/tasket/tsconfig.json",
    ];

    #[test]
    fn every_source_file_is_embedded() {
        let on_disk: BTreeSet<PathBuf> = list_files(&source_dir())
            .unwrap()
            .into_iter()
            .filter(|path| !DEV_ONLY.iter().any(|dev| path.starts_with(dev)))
            .collect();
        let embedded: BTreeSet<PathBuf> = TEMPLATES.iter().map(|(path, _)| path.into()).collect();
        assert_eq!(on_disk, embedded);
    }

    #[test]
    fn rendered_files_are_valid_and_call_the_given_tasket() {
        let tasket = Path::new("/opt/my \"apps\"/tasket");
        let files = render(tasket, "1.2.3");
        for file in &files {
            assert!(
                !file.contents.contains("{{"),
                "{} keeps a placeholder",
                file.path
            );
            if file.path.ends_with(".json") {
                serde_json::from_str::<Value>(&file.contents)
                    .unwrap_or_else(|err| panic!("{}: {err}", file.path));
            }
        }
        let get = |path: &str| -> Value {
            let file = files.iter().find(|file| file.path == path).unwrap();
            serde_json::from_str(&file.contents).unwrap()
        };
        assert_eq!(
            get("plugins/tasket/.claude-plugin/plugin.json")["version"],
            "1.2.3"
        );
        let hooks = get("plugins/tasket/hooks/hooks.json");
        for (event, arg) in [
            ("SessionStart", "session-start"),
            ("UserPromptSubmit", "user-prompt-submit"),
            ("Stop", "stop"),
            ("Interrupt", "interrupt"),
            ("StopFailure", "stop-failure"),
            ("SessionEnd", "session-end"),
        ] {
            let hook = &hooks["hooks"][event][0]["hooks"][0];
            assert_eq!(hook["command"], tasket.to_str().unwrap(), "{event}");
            assert_eq!(hook["args"], serde_json::json!(["hook", arg]), "{event}");
        }
        assert_eq!(hooks["modules"], serde_json::json!(["./line.tsx"]));
        let module = files
            .iter()
            .find(|file| file.path == "plugins/tasket/hooks/line.tsx")
            .unwrap();
        assert!(
            module
                .contents
                .contains(r#"const TASKET = "/opt/my \"apps\"/tasket""#)
        );
        let marketplace = get(".claude-plugin/marketplace.json");
        assert_eq!(marketplace["name"], MARKETPLACE_NAME);
        assert_eq!(
            format!(
                "{}@{}",
                marketplace["plugins"][0]["name"].as_str().unwrap(),
                MARKETPLACE_NAME
            ),
            PLUGIN_ID
        );
    }

    #[test]
    fn the_monitor_runs_tasket_through_the_shell_quoted() {
        let files = render(Path::new("/home/o'brien/my tools/tasket"), "0.1.0");
        let monitors = files
            .iter()
            .find(|file| file.path == "plugins/tasket/monitors/monitors.json")
            .unwrap();
        let monitors: Value = serde_json::from_str(&monitors.contents).unwrap();
        let command = monitors[0]["command"].as_str().unwrap();
        assert_eq!(command, r"exec '/home/o'\''brien/my tools/tasket' watch");
        let words = std::process::Command::new("sh")
            .args(["-c", &command.replacen("exec", "printf '%s\\n'", 1)])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(words.stdout).unwrap(),
            "/home/o'brien/my tools/tasket\nwatch\n"
        );
    }

    #[test]
    fn writes_reads_back_and_cleans_up() {
        let temp = tempfile::tempdir().unwrap();
        let dir = plugin_dir(temp.path());
        let files = render(Path::new("/usr/bin/tasket"), "0.1.0");
        assert_eq!(state(&dir, &files).unwrap(), FilesState::Missing);

        fs::create_dir_all(dir.join("plugins/tasket/commands")).unwrap();
        fs::write(dir.join("plugins/tasket/commands/old.md"), "old").unwrap();
        assert_eq!(state(&dir, &files).unwrap(), FilesState::Differ);

        write(&dir, &files).unwrap();
        assert_eq!(state(&dir, &files).unwrap(), FilesState::Current);
        assert!(!dir.join("plugins/tasket/commands/old.md").exists());
        assert_eq!(
            called_tasket(&dir.join("plugins/tasket")),
            Some(PathBuf::from("/usr/bin/tasket"))
        );

        let newer = render(Path::new("/usr/bin/tasket"), "0.2.0");
        assert_eq!(state(&dir, &newer).unwrap(), FilesState::Differ);
    }
}

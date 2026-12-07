//! Claude Code config dirs: `~/.claude`, and one per further account.
//!
//! A second account runs `claude` with `CLAUDE_CONFIG_DIR=~/.claude-<name>`, and that
//! dir then holds its `.claude.json` and, on Linux and Windows, its
//! `.credentials.json` (plan section 10).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::files::identity;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDir {
    path: PathBuf,
    default: bool,
}

impl ConfigDir {
    /// A dir given by the user, or found by [`detect_config_dirs`]. It is the default
    /// one when it is `~/.claude`, also when spelled through a symlink.
    pub fn new(path: impl Into<PathBuf>, home: &Path) -> Self {
        let path = path.into();
        let dot_claude = home.join(".claude");
        let default = path == dot_claude || identity(&path) == identity(&dot_claude);
        Self { path, default }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `~/.claude`, whose state lives in `~/.claude.json` rather than in the dir.
    pub fn is_default(&self) -> bool {
        self.default
    }

    /// The `CLAUDE_CONFIG_DIR` a `claude` command for this dir runs with. `None` means
    /// the variable is removed: set to `~/.claude`, Claude Code would look for
    /// `~/.claude/.claude.json` instead of `~/.claude.json`.
    pub fn config_env(&self) -> Option<&Path> {
        (!self.default).then_some(self.path.as_path())
    }

    /// The `settings.json` path in this dir, before following any symlink.
    pub fn settings_file(&self) -> PathBuf {
        self.path.join("settings.json")
    }
}

/// `~/.claude` when the default account has been used (the dir or `~/.claude.json`
/// exists), then every `~/.claude-*` dir that holds an account (a `.credentials.json`
/// or a `.claude.json`), by name. A dir that is a symlink to one listed before it is
/// left out: its plugins and settings are that dir's.
pub fn detect_config_dirs(home: &Path) -> io::Result<Vec<ConfigDir>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(home)? {
        let entry = entry?;
        let name = entry.file_name();
        let is_extra = name
            .to_str()
            .is_some_and(|name| name.starts_with(".claude-"));
        let path = entry.path();
        if is_extra && path.is_dir() && holds_account(&path) {
            found.push(path);
        }
    }
    found.sort();
    let default = home.join(".claude");
    let mut seen = vec![identity(&default)];
    let mut dirs = Vec::new();
    if default.is_dir() || home.join(".claude.json").exists() {
        dirs.push(ConfigDir::new(default, home));
    }
    for path in found {
        let key = identity(&path);
        if !seen.contains(&key) {
            seen.push(key);
            dirs.push(ConfigDir::new(path, home));
        }
    }
    Ok(dirs)
}

fn holds_account(dir: &Path) -> bool {
    [".credentials.json", ".claude.json"]
        .iter()
        .any(|name| dir.join(name).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_default_and_account_dirs_only() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        for (dir, file) in [
            (".claude-work", Some(".credentials.json")),
            (".claude-personal", Some(".claude.json")),
            (".claude-empty", None),
            (".claude-backup", Some("settings.json")),
        ] {
            fs::create_dir(home.join(dir)).unwrap();
            if let Some(file) = file {
                fs::write(home.join(dir).join(file), "{}").unwrap();
            }
        }
        fs::write(home.join(".claude-notes"), "a file, not a dir").unwrap();
        #[cfg(unix)]
        {
            fs::create_dir(home.join(".claude")).unwrap();
            fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
            std::os::unix::fs::symlink(home.join(".claude"), home.join(".claude-main")).unwrap();
            std::os::unix::fs::symlink(home.join(".claude-work"), home.join(".claude-x")).unwrap();
        }
        fs::write(home.join(".claude.json"), "{}").unwrap();

        let dirs = detect_config_dirs(home).unwrap();

        let paths: Vec<&Path> = dirs.iter().map(ConfigDir::path).collect();
        assert_eq!(
            paths,
            [
                home.join(".claude"),
                home.join(".claude-personal"),
                home.join(".claude-work"),
            ]
        );
        assert!(dirs[0].is_default());
        assert_eq!(dirs[0].config_env(), None);
        assert!(!dirs[1].is_default());
        assert_eq!(
            dirs[1].config_env(),
            Some(home.join(".claude-personal").as_path())
        );
    }

    #[test]
    fn the_default_dir_is_listed_once_the_default_account_was_used() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        fs::create_dir(home.join(".claude-work")).unwrap();
        fs::write(home.join(".claude-work/.claude.json"), "{}").unwrap();
        let listed = |home: &Path| -> Vec<PathBuf> {
            detect_config_dirs(home)
                .unwrap()
                .iter()
                .map(|dir| dir.path().to_path_buf())
                .collect()
        };

        assert_eq!(listed(home), [home.join(".claude-work")]);
        fs::write(home.join(".claude.json"), "{}").unwrap();
        assert_eq!(
            listed(home),
            [home.join(".claude"), home.join(".claude-work")]
        );
        fs::remove_file(home.join(".claude.json")).unwrap();
        fs::create_dir(home.join(".claude")).unwrap();
        assert_eq!(
            listed(home),
            [home.join(".claude"), home.join(".claude-work")]
        );
    }

    #[test]
    fn a_given_dir_is_the_default_one_when_it_is_dot_claude() {
        let home = Path::new("/home/u");
        assert!(ConfigDir::new("/home/u/.claude/", home).is_default());
        assert!(!ConfigDir::new("/srv/claude", home).is_default());
    }

    #[cfg(unix)]
    #[test]
    fn a_home_reached_through_a_symlink_still_has_its_default_dir() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("data/u");
        fs::create_dir_all(real.join(".claude")).unwrap();
        let home = temp.path().join("home-u");
        std::os::unix::fs::symlink(&real, &home).unwrap();

        assert!(ConfigDir::new(real.join(".claude"), &home).is_default());
        assert!(!ConfigDir::new(real.join(".claude-work"), &home).is_default());
    }
}

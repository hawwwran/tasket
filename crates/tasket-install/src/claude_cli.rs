//! The `claude` commands Tasket runs, behind a trait so tests can fake them.
//!
//! Every command runs for one config dir: with `CLAUDE_CONFIG_DIR` set to it, or
//! removed for `~/.claude` ([`ConfigDir::config_env`]). The parent process is often a
//! Claude Code session of another account with the variable set, so leaving it alone
//! would act on that account.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::config_dirs::ConfigDir;
use crate::{InstallError, Result, shell};

const CONFIG_ENV: &str = "CLAUDE_CONFIG_DIR";

pub trait ClaudeCli {
    /// The `claude` binary, for reports.
    fn program(&self) -> &Path;

    /// Runs `claude <args>` for `dir` and returns its standard output. Fails when it
    /// cannot start or exits unsuccessfully.
    fn run(&self, dir: &ConfigDir, args: &[&str]) -> Result<String>;
}

/// The real `claude`, from [`resolve_claude`](crate::resolve_claude).
#[derive(Debug, Clone)]
pub struct SystemClaude {
    program: PathBuf,
}

impl SystemClaude {
    pub fn new(program: PathBuf) -> Self {
        Self { program }
    }

    /// The `claude` [`resolve_claude`](crate::resolve_claude) finds with this
    /// process's `PATH` and file system.
    pub fn from_env(home: &Path) -> Option<Self> {
        let path_var = std::env::var_os("PATH");
        crate::resolve_claude(path_var.as_deref(), home, &|path| path.is_file()).map(Self::new)
    }
}

impl ClaudeCli for SystemClaude {
    fn program(&self) -> &Path {
        &self.program
    }

    fn run(&self, dir: &ConfigDir, args: &[&str]) -> Result<String> {
        let mut command = Command::new(&self.program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match dir.config_env() {
            Some(path) => command.env(CONFIG_ENV, path),
            None => command.env_remove(CONFIG_ENV),
        };
        // In the config dir, or the home it is in until claude creates it, no project's
        // settings take part, wherever tasket runs: they would show in the lists, and a
        // marketplace remove changes every scope.
        let quiet = [Some(dir.path()), dir.path().parent()]
            .into_iter()
            .flatten();
        if let Some(cwd) = quiet.into_iter().find(|path| path.is_dir()) {
            command.current_dir(cwd);
        }
        let shown = || shown(dir, args);
        let output = command
            .output()
            .map_err(|source| InstallError::ClaudeStart {
                command: shown(),
                source,
            })?;
        if !output.status.success() {
            return Err(InstallError::ClaudeFailed {
                command: shown(),
                status: output.status.to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

/// The command as a user would type it in a POSIX shell, for descriptions and errors.
pub(crate) fn shown(dir: &ConfigDir, args: &[&str]) -> String {
    let env = match dir.config_env() {
        Some(path) => format!("{CONFIG_ENV}={} ", shell::quote(&path.to_string_lossy())),
        None => String::new(),
    };
    let args: Vec<String> = args.iter().map(|arg| shell::quote(arg)).collect();
    format!("{env}claude {}", args.join(" "))
}

/// One entry of `claude plugin list --json`, picked by its `id`.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ListedPlugin {
    pub version: String,
    pub scope: String,
    pub enabled: bool,
    #[serde(rename = "installPath")]
    pub install_path: Option<PathBuf>,
    /// For a plugin loaded in place from a local marketplace: its source dir.
    #[serde(rename = "readFromFolder")]
    pub read_from_folder: Option<PathBuf>,
    /// The version in that dir, which sessions load whatever `version` says.
    #[serde(rename = "folderVersion")]
    pub folder_version: Option<String>,
}

/// One entry of `claude plugin marketplace list --json`, picked by its `name`.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ListedMarketplace {
    /// Set for a marketplace added from a local dir.
    pub path: Option<PathBuf>,
    #[serde(rename = "installLocation")]
    pub install_location: Option<PathBuf>,
}

/// The installs of plugin `id` (`<plugin>@<marketplace>`), one per scope.
pub(crate) fn plugins(
    claude: &dyn ClaudeCli,
    dir: &ConfigDir,
    id: &str,
) -> Result<Vec<ListedPlugin>> {
    entries(claude, dir, &["plugin", "list", "--json"], "id", id)
}

pub(crate) fn marketplaces(
    claude: &dyn ClaudeCli,
    dir: &ConfigDir,
    name: &str,
) -> Result<Vec<ListedMarketplace>> {
    entries(
        claude,
        dir,
        &["plugin", "marketplace", "list", "--json"],
        "name",
        name,
    )
}

/// The entries of the JSON list `claude <args>` prints whose `key` is `value`. Other
/// entries are not parsed further, so an odd one of another plugin cannot fail the
/// check.
fn entries<T: DeserializeOwned>(
    claude: &dyn ClaudeCli,
    dir: &ConfigDir,
    args: &[&str],
    key: &str,
    value: &str,
) -> Result<Vec<T>> {
    let unreadable = |err: serde_json::Error| InstallError::ClaudeOutput {
        command: shown(dir, args),
        reason: err.to_string(),
    };
    let listed: Vec<Value> = serde_json::from_str(&claude.run(dir, args)?).map_err(unreadable)?;
    listed
        .into_iter()
        .filter(|entry| entry.get(key).and_then(Value::as_str) == Some(value))
        .map(|entry| serde_json::from_value(entry).map_err(unreadable))
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A stand-in `claude` that prints its arguments and `CLAUDE_CONFIG_DIR`.
    fn fake_claude(dir: &Path) -> SystemClaude {
        let program = dir.join("claude");
        fs::write(
            &program,
            "#!/bin/sh\necho \"args=$* config=${CLAUDE_CONFIG_DIR-unset}\"\n[ \"$1\" = fail ] && { echo boom >&2; exit 3; }\nexit 0\n",
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        SystemClaude::new(program)
    }

    /// Runs the fake, again while it is busy. Another test thread that forks while
    /// `fake_claude` writes the script hands its child the open file, until the child
    /// execs; running the script meanwhile fails with ETXTBSY.
    fn run(claude: &SystemClaude, dir: &ConfigDir, args: &[&str]) -> Result<String> {
        for _ in 0..50 {
            match claude.run(dir, args) {
                Err(InstallError::ClaudeStart { source, .. })
                    if source.kind() == std::io::ErrorKind::ExecutableFileBusy =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                other => return other,
            }
        }
        claude.run(dir, args)
    }

    #[test]
    fn sets_the_config_dir_or_removes_it_for_the_default_one() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let claude = fake_claude(home);
        let default = ConfigDir::new(home.join(".claude"), home);
        let other = ConfigDir::new(home.join(".claude-work"), home);
        // SAFETY: std's own environment access, such as `Command` spawning in other
        // test threads, takes the lock `set_var` takes, and no test here reads the
        // environment through libc.
        unsafe { std::env::set_var(CONFIG_ENV, "/somewhere/else") };

        let for_default = run(&claude, &default, &["plugin", "list"]).unwrap();
        let for_other = run(&claude, &other, &["plugin", "list"]).unwrap();

        assert_eq!(for_default.trim(), "args=plugin list config=unset");
        assert_eq!(
            for_other.trim(),
            format!(
                "args=plugin list config={}",
                home.join(".claude-work").display()
            )
        );
    }

    #[test]
    fn a_failing_command_reports_its_stderr() {
        let temp = tempfile::tempdir().unwrap();
        let claude = fake_claude(temp.path());
        let dir = ConfigDir::new(temp.path().join(".claude-x"), temp.path());
        match run(&claude, &dir, &["fail"]) {
            Err(InstallError::ClaudeFailed {
                command, stderr, ..
            }) => {
                assert_eq!(stderr, "boom");
                assert!(command.ends_with("claude fail"), "{command}");
            }
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn reads_only_the_asked_for_entries_of_a_list() {
        struct Printed(&'static str);
        impl ClaudeCli for Printed {
            fn program(&self) -> &Path {
                Path::new("claude")
            }
            fn run(&self, _: &ConfigDir, _: &[&str]) -> Result<String> {
                Ok(self.0.to_owned())
            }
        }
        // As Claude Code 2.1.337 prints it, plus an entry missing fields.
        let claude = Printed(
            r#"[
              {"id": "frontend-design@claude-plugins-official", "version": "1.1.1", "scope": "user",
               "enabled": true, "installPath": "/h/.claude/plugins/cache/x/1.1.1",
               "installedAt": "2026-07-13T08:46:09.974Z", "projectEnabled": false},
              {"id": "cc-plugin-easel@builtin", "version": "unknown", "scope": "user", "enabled": true,
               "hasUserConfig": true, "displayName": "Easel"},
              {"id": "broken@somewhere", "errors": ["failed to load"]}
            ]"#,
        );
        let dir = ConfigDir::new("/h/.claude", Path::new("/h"));

        let listed = plugins(&claude, &dir, "cc-plugin-easel@builtin").unwrap();

        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].version, "unknown");
        assert_eq!(listed[0].install_path, None);
        assert!(plugins(&claude, &dir, "tasket@tasket").unwrap().is_empty());
        assert!(plugins(&claude, &dir, "broken@somewhere").is_err());
    }
}

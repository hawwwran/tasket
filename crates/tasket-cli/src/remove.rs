//! `tasket uninstall everything`: takes Tasket off this computer, for the app's *Remove
//! Tasket from this computer* (plan, Phase 3b), since removing a Flatpak runs no clean-up
//! of its own. Claude Code goes first, so no hook or bridge starts the server again, then
//! the service and a server a client started, then the `tasket` the app put on the host,
//! and with --delete-data the data dir last.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, bail};
use tasket_install::{PlanSummary, SkippedSummary, tilde};
use tasket_types::paths::DataDir;

use crate::install::{ClaudeCodeRemoval, dry_run_status};
use crate::output::{self, say};
use crate::service;

pub(crate) struct Options {
    pub(crate) dry_run: bool,
    pub(crate) json: bool,
    pub(crate) yes: bool,
    pub(crate) delete_data: bool,
}

const LEFT_ALONE: &str = "Tasket is not removed from what is left alone";

/// What the data dir may hold for --delete-data to delete it: Tasket's files only, so a
/// `TASKET_DATA_DIR` pointed at a folder with other things in it is never emptied.
fn is_taskets(name: &str) -> bool {
    matches!(name, "token" | "server.lock" | "app.lock" | "attachments")
        || name.starts_with("tasket.db")
        || name.starts_with("server.log")
        // With server.json.partial, which a server that died while writing it leaves.
        || name.starts_with("server.json")
}

/// What `bin/` and `integrations/` may hold. The host's tasket goes through a temporary
/// file beside it.
fn is_taskets_in(folder: &str, name: &str) -> bool {
    match folder {
        "bin" => name == "tasket" || (name.starts_with(".tasket.") && name.ends_with(".new")),
        "integrations" => name == "claude-code",
        _ => false,
    }
}

struct Removal {
    claude_code: ClaudeCodeRemoval,
    /// None when systemd cannot be read; that is left alone.
    service: Option<service::Removal>,
    data_dir: DataDir,
    /// The `tasket` the Flatpak put on the host, when there is one to remove.
    host_tasket: Option<PathBuf>,
    /// The data dir, when it is to be deleted.
    data: Option<PathBuf>,
    /// The data dir stays because --delete-data was not given.
    data_kept: bool,
    /// What stays, besides what Claude Code's removal leaves.
    kept: Vec<SkippedSummary>,
}

impl Removal {
    fn find(delete_data: bool) -> anyhow::Result<Self> {
        let claude_code = ClaudeCodeRemoval::find()?;
        // Absolute, so the lock's path matches the entries read while deleting.
        let data = claude_code.data().clone();
        let data_path = data.path().to_owned();
        let home = claude_code.home().to_owned();
        let shown = |path: &Path| tilde(path, &home);
        let mut kept = Vec::new();
        let blocking = |text: String| SkippedSummary {
            text,
            blocking: true,
            status_line_taken: false,
        };
        // A service that could not be checked may still start a server; the rest goes all
        // the same.
        let service = match service::Removal::find() {
            Ok(service) => Some(service),
            Err(err) => {
                kept.push(blocking(format!(
                    "the server at login: not checked, {err:#}"
                )));
                None
            }
        };

        // A plugin left in Claude Code calls the host's tasket, and its files are in the
        // data dir; a service that could not be checked, or that Tasket did not write, may
        // run that tasket on the data dir. Both stay with any of them.
        let service_stays = service
            .as_ref()
            .and_then(|service| service.left_alone(&home));
        let stays_for = if claude_code.shortfall().is_some() {
            Some("the Claude Code plugin left alone may use it")
        } else if service.is_none() {
            Some("the server at login, not checked, may use it")
        } else if service_stays.is_some() {
            Some("the server at login left alone may use it")
        } else {
            None
        };
        kept.extend(service_stays.map(blocking));
        let host = data.host_tasket();
        let host_tasket = match stays_for {
            _ if !host.exists() => None,
            Some(why) => {
                kept.push(blocking(format!("{} stays: {why}", shown(&host))));
                None
            }
            None => Some(host),
        };

        let data_kept = !delete_data && data_path.exists();
        let delete = if !data_path.exists() {
            None
        } else if !delete_data {
            kept.push(SkippedSummary {
                text: format!(
                    "{} stays, with every task, comment and attachment",
                    shown(&data_path)
                ),
                blocking: false,
                status_line_taken: false,
            });
            None
        } else if let Some(why) = stays_for {
            kept.push(blocking(format!("{} stays: {why}", shown(&data_path))));
            None
        } else if fs::symlink_metadata(&data_path).is_ok_and(|meta| meta.is_symlink()) {
            // Deleting it would take the link and leave every task where it points.
            kept.push(blocking(format!(
                "{} stays: it is a link; delete what it points to yourself",
                shown(&data_path)
            )));
            None
        } else {
            match foreign_entries(&data_path) {
                Ok(foreign) if foreign.is_empty() => Some(data_path),
                Ok(foreign) => {
                    kept.push(blocking(format!(
                        "{} stays: it holds what is not Tasket's ({}); delete it yourself",
                        shown(&data_path),
                        foreign.join(", ")
                    )));
                    None
                }
                Err(err) => {
                    kept.push(blocking(format!(
                        "{} stays: not checked, {err:#}",
                        shown(&data_path)
                    )));
                    None
                }
            }
        };

        Ok(Self {
            claude_code,
            service,
            data_dir: data,
            host_tasket,
            data: delete,
            data_kept,
            kept,
        })
    }

    fn changes(&self) -> Vec<String> {
        let home = self.claude_code.home();
        let mut changes = self.claude_code.summary().changes;
        if let Some(service) = &self.service {
            changes.extend(service.changes(home));
        }
        if let Some(host) = &self.host_tasket {
            changes.push(format!(
                "remove {}, the tasket the app put on the host",
                tilde(host, home)
            ));
        }
        if let Some(data) = &self.data {
            changes.push(format!(
                "delete {}: every task, comment and attachment",
                tilde(data, home)
            ));
        }
        changes
    }

    fn summary(&self) -> PlanSummary {
        let mut skipped = self.claude_code.summary().skipped;
        skipped.extend(self.kept.iter().cloned());
        let shortfall = skipped
            .iter()
            .any(|skip| skip.blocking)
            .then(|| LEFT_ALONE.to_owned());
        PlanSummary {
            changes: self.changes(),
            skipped,
            shortfall,
        }
    }

    /// In the module doc's order. A step that fails stops the rest, so the data dir is
    /// never deleted while a server may still hold it. Gives back Claude Code's removal,
    /// to confirm it.
    fn apply(self) -> anyhow::Result<ClaudeCodeRemoval> {
        self.claude_code
            .apply()
            .context("taking Tasket out of Claude Code")?;
        if let Some(service) = self.service {
            service
                .apply()
                .context("removing the service and stopping the server")?;
        }
        // The host's tasket goes last, inside the data dir or alone: the app runs it to try
        // again after a step fails.
        if let Some(data) = &self.data {
            // Held while the data dir is deleted, so no server starts in it meanwhile.
            let _lock = no_server(&self.data_dir, data)?;
            delete_data_dir(&self.data_dir)?;
        } else if let Some(host) = &self.host_tasket {
            fs::remove_file(host).with_context(|| format!("removing {}", host.display()))?;
            if let Some(bin) = host.parent() {
                // Left when something else is in it.
                let _ = fs::remove_dir(bin);
            }
        }
        Ok(self.claude_code)
    }
}

/// Deletes `bin/`, with the host's tasket, after the rest, so a failure on the way leaves
/// it to try again with. The lock file goes last: a server that starts meanwhile finds it
/// held and ends, where with the file gone it would make a new one and run in a
/// half-deleted dir. One that starts between the lock file's unlink and the dir's removal
/// still runs, and the removal fails on a dir that is not empty.
fn delete_data_dir(data_dir: &DataDir) -> anyhow::Result<()> {
    let data = data_dir.path();
    let (lock, bin) = (data_dir.lock(), data.join("bin"));
    let deleting = || format!("deleting {}", data.display());
    let delete = |path: &Path| {
        if fs::symlink_metadata(path)?.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        }
    };
    for entry in fs::read_dir(data).with_context(deleting)? {
        let path = entry.with_context(deleting)?.path();
        if path != lock && path != bin {
            delete(&path).with_context(|| format!("deleting {}", path.display()))?;
        }
    }
    for last in [bin, lock] {
        match delete(&last) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            done => done.with_context(|| format!("deleting {}", last.display()))?,
        }
    }
    fs::remove_dir(data).with_context(deleting)
}

/// The server's lock, taken: a server that runs or starts holds it. One can, after the
/// service stopped: an open Claude Code session keeps its bridge and hooks until it
/// restarts, and they start a server whenever they need one.
fn no_server(data_dir: &DataDir, data: &Path) -> anyhow::Result<File> {
    let path = data_dir.lock();
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => bail!(
            "a server runs again, likely for a Claude Code session that is still open; {} \
             stays. Restart those sessions, then run this again",
            data.display()
        ),
        Err(TryLockError::Error(err)) => {
            Err(err).with_context(|| format!("locking {}", path.display()))
        }
    }
}

fn foreign_entries(data: &Path) -> anyhow::Result<Vec<String>> {
    let names = |dir: &Path| -> anyhow::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let name = entry
                .with_context(|| format!("reading {}", dir.display()))?
                .file_name();
            names.push(name.to_string_lossy().into_owned());
        }
        Ok(names)
    };
    let mut foreign = Vec::new();
    for name in names(data)? {
        if matches!(name.as_str(), "bin" | "integrations") && data.join(&name).is_dir() {
            for inner in names(&data.join(&name))? {
                if !is_taskets_in(&name, &inner) {
                    foreign.push(format!("{name}/{inner}"));
                }
            }
        } else if !is_taskets(&name) {
            foreign.push(name);
        }
    }
    foreign.sort();
    Ok(foreign)
}

pub(crate) fn run(options: Options) -> anyhow::Result<ExitCode> {
    let removal = Removal::find(options.delete_data)?;
    let summary = removal.summary();
    if options.dry_run && options.json {
        say!("{}", serde_json::to_string(&summary)?);
        return Ok(dry_run_status(summary.shortfall.is_some()));
    }
    show(&summary, removal.data_kept);
    if options.dry_run {
        return Ok(dry_run_status(summary.shortfall.is_some()));
    }
    if summary.changes.is_empty() {
        if let Some(why) = &summary.shortfall {
            bail!("nothing changed: {why}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    if !output::agreed("Apply these changes?", options.yes)? {
        say!("Nothing changed.");
        return Ok(ExitCode::FAILURE);
    }
    let made = summary.changes.len();
    let claude_code = removal.apply()?;
    if summary.shortfall.is_some() {
        bail!("made the {made} changes, but {LEFT_ALONE}");
    }
    claude_code.confirm()?;
    say!(
        "Done. Restart the Claude Code sessions that are open: Tasket's tools in them would \
         start the server again."
    );
    Ok(ExitCode::SUCCESS)
}

/// `data_kept`: the data dir stays only for want of --delete-data.
fn show(summary: &PlanSummary, data_kept: bool) {
    if !summary.changes.is_empty() {
        say!("Changes:");
        for (at, change) in summary.changes.iter().enumerate() {
            say!("  {}. {change}", at + 1);
        }
    }
    if !summary.skipped.is_empty() {
        say!("Left alone:");
        for skip in &summary.skipped {
            say!("  - {}", skip.text);
        }
    }
    match &summary.shortfall {
        Some(why) => say!("{why}."),
        None if summary.changes.is_empty() => say!("Nothing to remove."),
        None if data_kept => say!("--delete-data deletes the data dir too."),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_taskets_own_files_let_the_data_dir_go() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "tasket.db",
            "tasket.db-wal",
            "tasket.db.bak-2026-12-07",
            "token",
        ] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        fs::create_dir(dir.path().join("attachments")).unwrap();
        fs::create_dir_all(dir.path().join("integrations/claude-code")).unwrap();
        fs::create_dir(dir.path().join("bin")).unwrap();
        fs::write(dir.path().join("bin/tasket"), "").unwrap();
        fs::write(dir.path().join("bin/.tasket.42.new"), "").unwrap();
        assert!(foreign_entries(dir.path()).unwrap().is_empty());

        fs::write(dir.path().join("notes.md"), "").unwrap();
        fs::create_dir(dir.path().join("Documents")).unwrap();
        fs::write(dir.path().join("bin/other-tool"), "").unwrap();
        assert_eq!(
            foreign_entries(dir.path()).unwrap(),
            ["Documents", "bin/other-tool", "notes.md"]
        );
    }
}

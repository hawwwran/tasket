//! `tasket install`: sets up the Claude Code plugin and status line (plan section 10),
//! showing every change first and making them only once the user agrees.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, bail};
use clap::{ArgGroup, Args, ValueEnum};
use tasket_install::{
    Change, ClaudeCli, ConfigDir, InstallOptions, Plan, Setup, Skip, SystemClaude, TasketBinary,
    check, detect_config_dirs, plan,
};
use tasket_types::paths::DataDir;

use crate::output::{self, say};

/// The plugin is current when it carries this version.
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Args)]
#[command(group(ArgGroup::new("what").args(["target", "check"]).required(true)))]
#[command(group(ArgGroup::new("reads").args(["check", "dry_run"])))]
pub(crate) struct Install {
    target: Option<Target>,
    /// Show what is set up where and change nothing. Exits with 0 when all of it is.
    #[arg(long)]
    check: bool,
    /// Show what Install would change, and change nothing.
    #[arg(long, requires = "target", conflicts_with = "yes")]
    dry_run: bool,
    /// Print the check or the dry run as JSON, for the desktop app.
    #[arg(long, requires = "reads")]
    json: bool,
    /// Only this Claude Code config dir, instead of every one found.
    #[arg(long, value_name = "DIR")]
    config_dir: Option<PathBuf>,
    /// Replace another tool's status line with Tasket's.
    #[arg(long, conflicts_with = "check")]
    replace_status_line: bool,
    /// Apply the changes without asking.
    #[arg(long, conflicts_with = "check")]
    yes: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum Target {
    /// The plugin (MCP server, hooks, skill) and the status line, in each Claude Code
    /// config dir.
    ClaudeCode,
}

pub(crate) fn run(args: Install) -> anyhow::Result<ExitCode> {
    // The same source as `DataDir`'s default, so `HOME` moves both unless
    // `TASKET_DATA_DIR` is set.
    let home = directories::BaseDirs::new()
        .map(|dirs| dirs.home_dir().to_owned())
        .context("no home directory to find Claude Code's config in")?;
    let data = DataDir::locate().context("no home directory to keep Tasket's data in")?;
    // Claude Code keeps the marketplace's path, which must not depend on where it runs.
    let data = DataDir::at(std::path::absolute(data.path()).context("resolving the data dir")?);
    let exe = std::env::current_exe().ok();
    let tasket = TasketBinary::from_env(exe.as_deref());
    let claude = SystemClaude::from_env(&home);
    let claude = claude.as_ref().map(|claude| claude as &dyn ClaudeCli);
    let dirs = match &args.config_dir {
        Some(dir) => {
            let dir = std::path::absolute(dir).context("resolving --config-dir")?;
            let dir = ConfigDir::new(dir, &home);
            // A mistyped dir would become a new, empty account. `~/.claude` is the
            // default account's even before claude has created it.
            if !dir.is_default() && !dir.path().is_dir() {
                bail!("{} is not a directory", dir.path().display());
            }
            vec![dir]
        }
        None => detect_config_dirs(&home).context("looking for Claude Code config dirs")?,
    };
    let path_var = std::env::var_os("PATH");
    let setup = Setup {
        home: &home,
        data_dir: data.path(),
        version: VERSION,
        tasket: &tasket,
        dirs: &dirs,
        claude,
        path_var: path_var.as_deref(),
    };
    let report = check(&setup);
    let mismatch = tasket
        .path()
        .zip(tasket.mismatched_version(exe.as_deref(), VERSION));

    if args.check {
        let set_up = mismatch.is_none() && report.claude_code.is_set_up(VERSION);
        let other_version = mismatch.as_ref().map(|(path, reported)| {
            format!(
                "{} reports version {reported}, not {VERSION} like this tasket",
                path.display()
            )
        });
        if args.json {
            say!(
                "{}",
                serde_json::to_string(&report.summary(set_up, other_version))?
            );
        } else {
            for line in report.lines().into_iter().chain(other_version) {
                say!("{line}");
            }
        }
        return Ok(if set_up {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }

    if let Some((path, reported)) = mismatch {
        bail!(
            "the plugin would call {}, which reports version {reported}, not {VERSION} like \
             this tasket; put this one on PATH first, or install with that one",
            path.display()
        );
    }
    let planned = plan(
        &report,
        InstallOptions {
            replace_taken_status_line: args.replace_status_line,
        },
    );
    let shortfall = planned.shortfall(&report);
    if args.dry_run {
        if args.json {
            say!("{}", serde_json::to_string(&planned.summary(&report))?);
        } else {
            show(&planned, &home);
            match shortfall {
                Some(why) => say!("{why}."),
                None if planned.is_empty() => say!("Nothing to do."),
                None => {}
            }
        }
        return Ok(dry_run_status(shortfall.is_some()));
    }
    show(&planned, &home);
    if planned.is_empty() {
        if let Some(why) = shortfall {
            bail!("nothing changed: {why}");
        }
        say!("Nothing to do.");
        return Ok(ExitCode::SUCCESS);
    }
    if !output::agreed("Apply these changes?", args.yes)? {
        say!("Nothing changed.");
        return Ok(ExitCode::FAILURE);
    }
    let writes_plugin = planned
        .changes
        .iter()
        .any(|change| matches!(change, Change::WritePluginFiles { .. }));
    if writes_plugin {
        // Created here, with the data dir's own permissions, before the plugin files
        // would create it as a plain parent dir.
        data.create()
            .with_context(|| format!("creating {}", data.path().display()))?;
    }
    if let Err(failed) = planned.apply(claude) {
        bail!(
            "made {} of {} changes; change {} failed: {}",
            failed.done,
            planned.changes.len(),
            failed.done + 1,
            failed.error
        );
    }
    if let Some(why) = shortfall {
        bail!("made the {} changes, but {why}", planned.changes.len());
    }
    // The plan leaves alone what reinstalling does not mend, as for an empty plan above.
    if !check(&setup).claude_code.is_set_up(VERSION) {
        bail!(
            "made the {} changes, but Tasket is still not set up; see tasket install --check",
            planned.changes.len()
        );
    }
    say!("Done. Claude Code sessions load the plugin when they start, or after /reload-plugins.");
    Ok(ExitCode::SUCCESS)
}

/// A dry run exits as the install would: with 1 when Tasket would stay not set up.
pub(crate) fn dry_run_status(falls_short: bool) -> ExitCode {
    if falls_short {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn show(planned: &Plan, home: &Path) {
    if !planned.changes.is_empty() {
        say!("Changes:");
        for (at, change) in planned.changes.iter().enumerate() {
            say!("  {}. {}", at + 1, change.describe(home));
        }
    }
    if !planned.skipped.is_empty() {
        say!("Left alone:");
        for skip in &planned.skipped {
            let hint = match skip {
                Skip::StatusLineTaken { .. } => "; --replace-status-line replaces it",
                _ => "",
            };
            say!("  - {}{hint}", skip.describe(home));
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use crate::Cli;

    #[test]
    fn takes_a_target_or_check_but_not_both() {
        let parses =
            |args: &[&str]| Cli::try_parse_from(["tasket", "install"].iter().chain(args)).is_ok();
        assert!(parses(&["--check"]));
        assert!(parses(&["--check", "--config-dir", "/tmp/x"]));
        assert!(parses(&["claude-code"]));
        assert!(parses(&[
            "claude-code",
            "--config-dir",
            "/tmp/x",
            "--replace-status-line",
            "--yes"
        ]));
        assert!(!parses(&[]));
        assert!(!parses(&["--check", "claude-code"]));
        assert!(!parses(&["--check", "--yes"]));
        assert!(!parses(&["codex"]));
        assert!(parses(&["--check", "--json"]));
        assert!(parses(&["claude-code", "--dry-run", "--json"]));
        assert!(parses(&[
            "claude-code",
            "--dry-run",
            "--replace-status-line"
        ]));
        assert!(!parses(&["--dry-run"]));
        assert!(!parses(&["claude-code", "--dry-run", "--yes"]));
        assert!(!parses(&["claude-code", "--json"]));
    }
}

//! `tasket install` and `tasket uninstall`: set up the Claude Code plugin and status line
//! (plan section 10), or take them out again, showing every change first and making them
//! only once the user agrees. `tasket uninstall everything` is the remove module's.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, bail};
use clap::{ArgGroup, Args, ValueEnum};
use tasket_install::{
    Change, ClaudeCli, ConfigDir, InstallOptions, Plan, PlanSummary, Report, Setup, Skip,
    SystemClaude, TasketBinary, check, detect_config_dirs, plan, removal,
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

#[derive(Args)]
pub(crate) struct Uninstall {
    target: UninstallTarget,
    /// Show what Uninstall would change, and change nothing.
    #[arg(long, conflicts_with = "yes")]
    dry_run: bool,
    /// Print the dry run as JSON, for the desktop app.
    #[arg(long, requires = "dry_run")]
    json: bool,
    /// With everything: delete the data dir too, with every task, comment and attachment.
    #[arg(long)]
    delete_data: bool,
    /// Apply the changes without asking.
    #[arg(long)]
    yes: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum Target {
    /// The plugin (MCP server, hooks, skill) and the status line, in each Claude Code
    /// config dir.
    ClaudeCode,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum UninstallTarget {
    /// The plugin (MCP server, hooks, skill) and the status line, in each Claude Code
    /// config dir.
    ClaudeCode,
    /// All Tasket set up on this computer: Claude Code, the service, a running server and
    /// the `tasket` the app put on the host. The data dir stays without --delete-data.
    Everything,
}

/// What install and uninstall look at.
struct Machine {
    home: PathBuf,
    data: DataDir,
    exe: Option<PathBuf>,
    tasket: TasketBinary,
    claude: Option<SystemClaude>,
    dirs: Vec<ConfigDir>,
    path_var: Option<OsString>,
}

impl Machine {
    /// `config_dir` limits it to that Claude Code config dir.
    fn find(config_dir: Option<&Path>) -> anyhow::Result<Self> {
        // The same source as `DataDir`'s default, so `HOME` moves both unless
        // `TASKET_DATA_DIR` is set.
        let home = directories::BaseDirs::new()
            .map(|dirs| dirs.home_dir().to_owned())
            .context("no home directory to find Claude Code's config in")?;
        let data = DataDir::locate().context("no home directory to keep Tasket's data in")?;
        // Claude Code keeps the marketplace's path, which must not depend on where it runs.
        let data = DataDir::at(std::path::absolute(data.path()).context("resolving the data dir")?);
        let exe = std::env::current_exe().ok();
        let dirs = match config_dir {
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
        Ok(Self {
            tasket: TasketBinary::from_env(exe.as_deref()),
            claude: SystemClaude::from_env(&home),
            path_var: std::env::var_os("PATH"),
            home,
            data,
            exe,
            dirs,
        })
    }

    fn claude(&self) -> Option<&dyn ClaudeCli> {
        self.claude.as_ref().map(|claude| claude as &dyn ClaudeCli)
    }

    fn setup(&self) -> Setup<'_> {
        Setup {
            home: &self.home,
            data_dir: self.data.path(),
            version: VERSION,
            tasket: &self.tasket,
            dirs: &self.dirs,
            claude: self.claude(),
            path_var: self.path_var.as_deref(),
        }
    }

    /// Makes the changes, or says how far they got.
    fn apply(&self, planned: &Plan) -> anyhow::Result<()> {
        if let Err(failed) = planned.apply(self.claude()) {
            bail!(
                "made {} of {} changes; change {} failed: {}",
                failed.done,
                planned.changes.len(),
                failed.done + 1,
                failed.error
            );
        }
        Ok(())
    }
}

pub(crate) fn run(args: Install) -> anyhow::Result<ExitCode> {
    let machine = Machine::find(args.config_dir.as_deref())?;
    let (home, tasket) = (&machine.home, &machine.tasket);
    let setup = machine.setup();
    let report = check(&setup);
    let mismatch = tasket
        .path()
        .zip(tasket.mismatched_version(machine.exe.as_deref(), VERSION));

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
            show(&planned, home);
            match shortfall {
                Some(why) => say!("{why}."),
                None if planned.is_empty() => say!("Nothing to do."),
                None => {}
            }
        }
        return Ok(dry_run_status(shortfall.is_some()));
    }
    show(&planned, home);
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
        let data = &machine.data;
        data.create()
            .with_context(|| format!("creating {}", data.path().display()))?;
    }
    machine.apply(&planned)?;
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

pub(crate) fn uninstall(args: Uninstall) -> anyhow::Result<ExitCode> {
    if args.target == UninstallTarget::Everything {
        return crate::remove::run(crate::remove::Options {
            dry_run: args.dry_run,
            json: args.json,
            yes: args.yes,
            delete_data: args.delete_data,
        });
    }
    if args.delete_data {
        bail!("--delete-data goes with everything");
    }
    let removing = ClaudeCodeRemoval::find()?;
    let shortfall = removing.shortfall();
    if args.dry_run {
        if args.json {
            say!("{}", serde_json::to_string(&removing.summary())?);
        } else {
            removing.show();
            match shortfall {
                Some(why) => say!("{why}."),
                None if removing.is_empty() => say!("Nothing to remove."),
                None => {}
            }
        }
        return Ok(dry_run_status(shortfall.is_some()));
    }
    removing.show();
    if removing.is_empty() {
        if let Some(why) = shortfall {
            bail!("nothing changed: {why}");
        }
        say!("Nothing to remove.");
        return Ok(ExitCode::SUCCESS);
    }
    if !output::agreed("Apply these changes?", args.yes)? {
        say!("Nothing changed.");
        return Ok(ExitCode::FAILURE);
    }
    removing.apply()?;
    removing.confirm()?;
    say!("Done. Restart the Claude Code sessions that are open, or run /reload-plugins in them.");
    Ok(ExitCode::SUCCESS)
}

/// Taking Tasket out of Claude Code, as worked out for this machine.
pub(crate) struct ClaudeCodeRemoval {
    machine: Machine,
    report: Report,
    plan: Plan,
}

impl ClaudeCodeRemoval {
    pub(crate) fn find() -> anyhow::Result<Self> {
        // Every config dir: they share the plugin's files and may share a settings.json.
        let machine = Machine::find(None)?;
        let report = check(&machine.setup());
        let plan = removal(&report);
        Ok(Self {
            machine,
            report,
            plan,
        })
    }

    pub(crate) fn home(&self) -> &Path {
        &self.machine.home
    }

    /// The data dir, as an absolute path.
    pub(crate) fn data(&self) -> &DataDir {
        &self.machine.data
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.plan.is_empty()
    }

    /// Why part of Tasket stays in Claude Code after the changes, when it does.
    pub(crate) fn shortfall(&self) -> Option<&str> {
        self.plan.shortfall(&self.report)
    }

    pub(crate) fn summary(&self) -> PlanSummary {
        self.plan.summary(&self.report)
    }

    pub(crate) fn show(&self) {
        show(&self.plan, self.home());
    }

    pub(crate) fn apply(&self) -> anyhow::Result<()> {
        self.machine.apply(&self.plan)
    }

    /// After [`Self::apply`]: fails unless no part of Tasket is left in Claude Code.
    pub(crate) fn confirm(&self) -> anyhow::Result<()> {
        let made = self.plan.changes.len();
        if let Some(why) = self.shortfall() {
            bail!("made the {made} changes, but {why}");
        }
        let after = check(&self.machine.setup());
        let again = removal(&after);
        if !again.is_empty() || again.shortfall(&after).is_some() {
            bail!(
                "made the {made} changes, but Tasket is still in Claude Code; see tasket install \
                 --check"
            );
        }
        Ok(())
    }
}

/// A dry run exits as the real run would: with 1 when Tasket would stay not set up, or for
/// Uninstall, when part of it would stay.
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

    #[test]
    fn uninstall_takes_a_target_and_json_only_for_a_dry_run() {
        let parses =
            |args: &[&str]| Cli::try_parse_from(["tasket", "uninstall"].iter().chain(args)).is_ok();
        assert!(parses(&["claude-code"]));
        assert!(parses(&["claude-code", "--yes"]));
        assert!(!parses(&["claude-code", "--config-dir", "/tmp/x"]));
        assert!(parses(&["claude-code", "--dry-run", "--json"]));
        assert!(!parses(&[]));
        assert!(!parses(&["--dry-run"]));
        assert!(!parses(&["claude-code", "--json"]));
        assert!(!parses(&["claude-code", "--dry-run", "--yes"]));
        assert!(parses(&[
            "everything",
            "--dry-run",
            "--json",
            "--delete-data"
        ]));
        assert!(parses(&["everything", "--yes"]));
    }
}

//! `tasket install` and `tasket uninstall`: set up the Claude Code plugin and status line,
//! or Codex's MCP server and hooks (plan section 10), or take them out again, showing every
//! change first and making them only once the user agrees. `tasket uninstall everything`
//! is the remove module's.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, bail};
use clap::{ArgGroup, Args, ValueEnum};
use tasket_install::{
    CODEX_HOME_ENV, Change, ClaudeCli, ConfigDir, InstallOptions, Integration, Plan, PlanSummary,
    Report, Setup, Skip, SystemClaude, TasketBinary, Unmade, check, codex_plan, codex_removal,
    detect_config_dirs, plan, removal,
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
    /// Show what is set up where and change nothing. Exits with 0 when Tasket is set up in
    /// each client on this computer.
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
    /// Replace another tool's Claude Code status line with Tasket's.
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

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Target {
    /// The plugin (MCP server, hooks, skill), the status line and the rule that lets it
    /// read attachments without asking, in each Claude Code config dir.
    ClaudeCode,
    /// The MCP server and the hooks in Codex's config.toml, in $CODEX_HOME or ~/.codex.
    Codex,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum UninstallTarget {
    /// The plugin (MCP server, hooks, skill), the status line and the rule that lets it
    /// read attachments without asking, in each Claude Code config dir.
    ClaudeCode,
    /// The MCP server and the hooks in Codex's config.toml.
    Codex,
    /// All Tasket set up on this computer: Claude Code, the service, a running server and
    /// the `tasket` the app put on the host. The data dir stays without --delete-data.
    Everything,
}

/// What install and uninstall look at.
struct Machine {
    home: PathBuf,
    data: DataDir,
    attachments: PathBuf,
    exe: Option<PathBuf>,
    tasket: TasketBinary,
    claude: Option<SystemClaude>,
    dirs: Vec<ConfigDir>,
    path_var: Option<OsString>,
    codex_home: Option<OsString>,
}

impl Machine {
    /// `config_dir` limits it to that Claude Code config dir. Without `claude_code` it
    /// looks for no Claude Code at all, so a change to Codex does not wait for `claude` or
    /// fail on its config dirs.
    fn find(config_dir: Option<&Path>, claude_code: bool) -> anyhow::Result<Self> {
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
            _ if !claude_code => Vec::new(),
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
            claude: SystemClaude::from_env(&home).filter(|_| claude_code),
            path_var: std::env::var_os("PATH"),
            codex_home: std::env::var_os(CODEX_HOME_ENV),
            home,
            attachments: data.attachments(),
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
            attachments: &self.attachments,
            version: VERSION,
            tasket: &self.tasket,
            dirs: &self.dirs,
            claude: self.claude(),
            path_var: self.path_var.as_deref(),
            codex_home: self.codex_home.as_deref(),
        }
    }

    /// Makes the changes, or says how far they got. `before` were made already, of
    /// `total` in all, as the user saw them numbered. Returned are the ones that failed
    /// and that Tasket is set up without.
    fn apply(&self, planned: &Plan, before: usize, total: usize) -> anyhow::Result<Vec<Unmade>> {
        planned.apply(self.claude()).or_else(|failed| {
            let done = before + failed.done;
            bail!(
                "made {done} of {total} changes; change {} failed: {}",
                done + 1,
                failed.error
            );
        })
    }
}

pub(crate) fn run(args: Install) -> anyhow::Result<ExitCode> {
    if args.target == Some(Target::Codex) {
        if args.config_dir.is_some() {
            bail!("--config-dir goes with claude-code");
        }
        if args.replace_status_line {
            bail!("--replace-status-line goes with claude-code");
        }
    }
    let machine = Machine::find(
        args.config_dir.as_deref(),
        args.target != Some(Target::Codex),
    )?;
    let (home, tasket) = (&machine.home, &machine.tasket);
    let setup = machine.setup();
    let report = check(&setup);
    let mismatch = tasket
        .path()
        .zip(tasket.mismatched_version(machine.exe.as_deref(), VERSION));

    if args.check {
        let other_version = mismatch.as_ref().map(|(path, reported)| {
            format!(
                "{} reports version {reported}, not {VERSION} like this tasket",
                path.display()
            )
        });
        let summary = report.summary(other_version.clone());
        let set_up = summary.is_set_up();
        if args.json {
            say!("{}", serde_json::to_string(&summary)?);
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

    let Some(target) = args.target else {
        bail!("give a client to install for, or --check");
    };
    if let Some((path, reported)) = mismatch {
        bail!(
            "Tasket's entries would call {}, which reports version {reported}, not {VERSION} \
             like this tasket; put this one on PATH first, or install with that one",
            path.display()
        );
    }
    let planned = match target {
        Target::ClaudeCode => plan(
            &report,
            InstallOptions {
                replace_taken_status_line: args.replace_status_line,
            },
        ),
        Target::Codex => codex_plan(&report),
    };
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
    let unmade = machine.apply(&planned, 0, planned.changes.len())?;
    let made = planned.changes.len() - unmade.len();
    for unmade in &unmade {
        output::warn(&unmade.to_string());
    }
    if !unmade.is_empty() {
        output::warn("install again to try once more");
    }
    if let Some(why) = shortfall {
        bail!("made the {made} changes, but {why}");
    }
    // The plan leaves alone what reinstalling does not mend, as for an empty plan above.
    let after = check(&setup);
    let set_up = match target {
        Target::ClaudeCode => after.claude_code.is_set_up(VERSION),
        Target::Codex => after.codex.is_set_up(),
    };
    if !set_up {
        bail!(
            "made the {made} changes, but Tasket is still not set up; see tasket install --check"
        );
    }
    if made == 0 {
        // One line, as below. The warnings said what was not done.
        say!("Nothing changed.");
        return Ok(ExitCode::SUCCESS);
    }
    match target {
        Target::ClaudeCode => say!(
            "Done. Claude Code sessions load the plugin when they start, or after \
             /reload-plugins."
        ),
        // The daemon the TUI runs on reads config.toml only when it starts (Phase 0
        // results, spike 4), and Codex runs no hook the user has not trusted.
        // One line: the app shows the last.
        Target::Codex => {
            let hooks = planned.changes_codex_hooks();
            say!(
                "Done. Codex reads its config when its daemon starts: once no Codex session is \
                 working, run `codex app-server daemon restart`.{}",
                if hooks {
                    " The next Codex session asks you to trust Tasket's hooks; it runs them \
                     only once you do."
                } else {
                    ""
                }
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn uninstall(args: Uninstall) -> anyhow::Result<ExitCode> {
    let integration = match args.target {
        UninstallTarget::Everything => {
            return crate::remove::run(crate::remove::Options {
                dry_run: args.dry_run,
                json: args.json,
                yes: args.yes,
                delete_data: args.delete_data,
            });
        }
        UninstallTarget::ClaudeCode => Integration::ClaudeCode,
        UninstallTarget::Codex => Integration::Codex,
    };
    if args.delete_data {
        bail!("--delete-data goes with everything");
    }
    let removing = ClientRemoval::find(&[integration])?;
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
    match integration {
        Integration::ClaudeCode => say!(
            "Done. Restart the Claude Code sessions that are open, or run /reload-plugins in \
             them."
        ),
        // As after an install: the daemon keeps the config it started with.
        Integration::Codex => say!(
            "Done. Codex keeps Tasket's server until its daemon restarts: once no Codex \
             session is working, run `codex app-server daemon restart`."
        ),
    }
    Ok(ExitCode::SUCCESS)
}

/// Taking Tasket out of clients, as worked out for this machine from one check.
pub(crate) struct ClientRemoval {
    machine: Machine,
    report: Report,
    /// One per client, in the order they are applied.
    plans: Vec<Plan>,
}

impl ClientRemoval {
    pub(crate) fn find(integrations: &[Integration]) -> anyhow::Result<Self> {
        // Every config dir: they share the plugin's files and may share a settings.json.
        let machine = Machine::find(None, integrations.contains(&Integration::ClaudeCode))?;
        let report = check(&machine.setup());
        let plans = integrations
            .iter()
            .map(|&integration| removing(integration, &report))
            .collect();
        Ok(Self {
            machine,
            report,
            plans,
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
        self.plans.iter().all(Plan::is_empty)
    }

    /// Whether it changes anything in this client.
    pub(crate) fn changes(&self, integration: Integration) -> bool {
        self.plans
            .iter()
            .any(|plan| plan.integration == integration && !plan.is_empty())
    }

    /// Why part of Tasket stays in a client after the changes, when it does.
    pub(crate) fn shortfall(&self) -> Option<&str> {
        self.plans
            .iter()
            .find_map(|plan| plan.shortfall(&self.report))
    }

    pub(crate) fn summary(&self) -> PlanSummary {
        let mut summary = PlanSummary {
            changes: Vec::new(),
            skipped: Vec::new(),
            shortfall: self.shortfall().map(str::to_owned),
        };
        for plan in &self.plans {
            let part = plan.summary(&self.report);
            summary.changes.extend(part.changes);
            summary.skipped.extend(part.skipped);
        }
        summary
    }

    pub(crate) fn show(&self) {
        let all = Plan {
            changes: self
                .plans
                .iter()
                .flat_map(|plan| plan.changes.clone())
                .collect(),
            skipped: self
                .plans
                .iter()
                .flat_map(|plan| plan.skipped.clone())
                .collect(),
            ..Plan::default()
        };
        show(&all, self.home());
    }

    pub(crate) fn apply(&self) -> anyhow::Result<()> {
        let total = self.plans.iter().map(|plan| plan.changes.len()).sum();
        let mut before = 0;
        for plan in &self.plans {
            // Nothing comes back unmade: a removal has no change it goes on without.
            self.machine.apply(plan, before, total)?;
            before += plan.changes.len();
        }
        Ok(())
    }

    /// After [`Self::apply`]: fails unless no part of Tasket is left in the clients.
    pub(crate) fn confirm(&self) -> anyhow::Result<()> {
        let made: usize = self.plans.iter().map(|plan| plan.changes.len()).sum();
        if let Some(why) = self.shortfall() {
            bail!("made the {made} changes, but {why}");
        }
        let after = check(&self.machine.setup());
        for plan in &self.plans {
            let again = removing(plan.integration, &after);
            if !again.is_empty() || again.shortfall(&after).is_some() {
                bail!(
                    "made the {made} changes, but Tasket is still in {}; see tasket install \
                     --check",
                    client_name(plan.integration)
                );
            }
        }
        Ok(())
    }
}

fn client_name(integration: Integration) -> &'static str {
    match integration {
        Integration::ClaudeCode => "Claude Code",
        Integration::Codex => "Codex",
    }
}

fn removing(integration: Integration, report: &Report) -> Plan {
    match integration {
        Integration::ClaudeCode => removal(report),
        Integration::Codex => codex_removal(report),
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
        assert!(parses(&["codex", "--dry-run", "--json"]));
        assert!(!parses(&["--check", "codex"]));
        assert!(!parses(&["cursor"]));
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
        assert!(parses(&["codex", "--dry-run", "--json"]));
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

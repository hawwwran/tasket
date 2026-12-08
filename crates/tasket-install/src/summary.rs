//! The JSON the CLI prints for the desktop app: `tasket install --check --json`,
//! `tasket install <client> --dry-run --json`, `tasket uninstall <client>|everything
//! --dry-run --json`, `tasket service status --json`, `tasket service install --dry-run
//! --json`, `tasket extension status --json` and `tasket extension install --dry-run
//! --json`.
//! The app reads it from the host's `tasket` rather than running the checks itself, as
//! inside the Flatpak it sees neither `~/.claude*`, `claude` nor the host's systemd (plan,
//! Phase 3b).

use serde::{Deserialize, Serialize};

use crate::{Plan, Report, Skip};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSummary {
    /// The version of the `tasket` that checked, which Install writes for.
    pub version: String,
    pub claude_code: ClientSummary,
    // Codex joins here in Phase 4.
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientSummary {
    /// The client is on this machine, so the app's banner covers it.
    pub present: bool,
    pub set_up: bool,
    /// Set up by a `tasket` of another version, as an update of the app leaves it.
    #[serde(default)]
    pub outdated: bool,
    /// What is set up where, as `tasket install --check` prints it.
    pub lines: Vec<String>,
}

/// What Install, Uninstall or the service's install would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanSummary {
    /// What it changes, in order.
    pub changes: Vec<String>,
    /// What it leaves alone, and why.
    pub skipped: Vec<SkippedSummary>,
    /// Why Tasket stays not set up after the changes, when it does; for Uninstall, why
    /// part of it stays.
    pub shortfall: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedSummary {
    pub text: String,
    /// Tasket is not set up while this is left alone.
    pub blocking: bool,
    /// Another tool's status line, which `--replace-status-line` replaces.
    pub status_line_taken: bool,
}

/// Whether Chrome is told to install the released extension: `tasket extension status
/// --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionSummary {
    /// Chrome is on this machine.
    pub present: bool,
    /// The file that tells Chrome is in place.
    pub set_up: bool,
    /// What `tasket extension status` prints.
    pub lines: Vec<String>,
}

/// Whether the server starts at login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceSummary {
    /// The unit is the one install writes and is enabled, and the service runs the server
    /// of this version.
    pub set_up: bool,
    /// All that but the version: the service runs a server of another version, as an
    /// update of the app leaves it. Install restarts it.
    #[serde(default)]
    pub outdated: bool,
    /// What `tasket service status` prints.
    pub lines: Vec<String>,
}

impl Report {
    /// `extra` lines follow the report's own: what else keeps Tasket from being set up,
    /// such as a `tasket` of another version, which no update of the plugin mends.
    pub fn summary(&self, set_up: bool, extra: impl IntoIterator<Item = String>) -> CheckSummary {
        let mut lines = self.lines();
        let reported = lines.len();
        lines.extend(extra);
        CheckSummary {
            version: self.version.clone(),
            claude_code: ClientSummary {
                present: self.claude_code.is_present(),
                set_up,
                outdated: !set_up
                    && lines.len() == reported
                    && self.claude_code.is_outdated(&self.version),
                lines,
            },
        }
    }
}

impl Plan {
    /// `report` is the one the plan was made from.
    pub fn summary(&self, report: &Report) -> PlanSummary {
        let home = &report.home;
        PlanSummary {
            changes: self
                .changes
                .iter()
                .map(|change| change.describe(home))
                .collect(),
            skipped: self
                .skipped
                .iter()
                .map(|skip| SkippedSummary {
                    text: skip.describe(home),
                    blocking: skip.is_blocking(),
                    status_line_taken: matches!(skip, Skip::StatusLineTaken { .. }),
                })
                .collect(),
            shortfall: self.shortfall(report).map(str::to_owned),
        }
    }
}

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
    /// Missing from a `tasket` older than Phase 4, which knows no Codex.
    #[serde(default)]
    pub codex: ClientSummary,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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

/// Whether Chrome and Brave are told to install the released extension: `tasket extension
/// status --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionSummary {
    /// Chrome or Brave is on this machine.
    pub present: bool,
    /// The file that tells each of them is in place.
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
    /// `other_version`: the `tasket` the entries would call reports another version, which
    /// keeps every client from being set up and no update of the entries mends.
    pub fn summary(&self, other_version: Option<String>) -> CheckSummary {
        let fits = other_version.is_none();
        let client = |present: bool, set_up: bool, outdated: bool, own: Vec<String>| {
            let set_up = fits && set_up;
            let mut lines = vec![self.tasket.describe()];
            lines.extend(own);
            lines.extend(other_version.clone());
            ClientSummary {
                present,
                set_up,
                outdated: fits && !set_up && outdated,
                lines,
            }
        };
        let (cc, codex) = (&self.claude_code, &self.codex);
        CheckSummary {
            version: self.version.clone(),
            claude_code: client(
                cc.is_present(),
                cc.is_set_up(&self.version),
                cc.is_outdated(&self.version),
                self.claude_code_lines(),
            ),
            codex: client(
                codex.is_present(),
                codex.is_set_up(),
                codex.is_outdated(),
                codex.lines(&self.home),
            ),
        }
    }
}

impl CheckSummary {
    /// Tasket is set up in each client on this machine, and there is one: what
    /// `tasket install --check` exits with 0 for.
    pub fn is_set_up(&self) -> bool {
        let present: Vec<&ClientSummary> = [&self.claude_code, &self.codex]
            .into_iter()
            .filter(|client| client.present)
            .collect();
        !present.is_empty() && present.iter().all(|client| client.set_up)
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

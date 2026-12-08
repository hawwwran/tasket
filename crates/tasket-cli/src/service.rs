//! `tasket service install|uninstall|status`: the server starts at login (plan section 4,
//! process model). On Linux a systemd user unit runs `tasket serve`; macOS and Windows
//! follow in Phase 6, once Linux works completely.

#[cfg(target_os = "linux")]
mod systemd;
#[cfg(target_os = "linux")]
use systemd as platform;

use std::path::Path;
use std::process::ExitCode;

use clap::{Args, Subcommand};

/// The exit status of a `tasket serve` that finds another server holding the data dir's
/// lock. The service does not restart a server that ended with it: a server a client
/// started runs, and the service takes over at the next login.
pub(crate) const ALREADY_RUNNING: u8 = 75;

#[derive(Args)]
pub(crate) struct Service {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Start the server at login, and now, in place of one a client started.
    Install {
        /// Apply the changes without asking.
        #[arg(long)]
        yes: bool,
        /// Show the changes and make none.
        #[arg(long, conflicts_with = "yes")]
        dry_run: bool,
        /// Print the dry run as JSON, for the desktop app.
        #[arg(long, requires = "dry_run")]
        json: bool,
    },
    /// Stop starting the server at login. The server stops; the next client starts one.
    Uninstall,
    /// Whether the server starts at login, and whether the service runs it now. Exits
    /// with 0 when both are so.
    Status {
        /// Print it as JSON, for the desktop app.
        #[arg(long)]
        json: bool,
    },
}

/// What takes the service away, for `tasket uninstall everything`: it stops, no longer
/// starts at login and is removed, and a server a client started stops too.
pub(crate) struct Removal(platform::Removal);

impl Removal {
    pub(crate) fn find() -> anyhow::Result<Self> {
        platform::removal(true).map(Self)
    }

    /// Paths under `home` show with `~`.
    pub(crate) fn changes(&self, home: &Path) -> Vec<String> {
        self.0.changes(home)
    }

    /// Why the service stays, when it does; what it runs may need the host's tasket.
    pub(crate) fn left_alone(&self, home: &Path) -> Option<String> {
        self.0.left_alone(home)
    }

    pub(crate) fn apply(self) -> anyhow::Result<()> {
        self.0.apply()
    }
}

pub(crate) fn run(service: Service) -> anyhow::Result<ExitCode> {
    match service.action {
        Action::Install { yes, dry_run, json } => platform::install(yes, dry_run, json),
        Action::Uninstall => platform::uninstall(),
        Action::Status { json } => platform::status(json),
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use std::process::ExitCode;

    const LATER: &str = "tasket service runs on Linux only so far; macOS and Windows follow";

    pub(super) fn install(_yes: bool, _dry_run: bool, _json: bool) -> anyhow::Result<ExitCode> {
        anyhow::bail!(LATER)
    }

    pub(super) fn uninstall() -> anyhow::Result<ExitCode> {
        anyhow::bail!(LATER)
    }

    pub(super) fn status(_json: bool) -> anyhow::Result<ExitCode> {
        anyhow::bail!(LATER)
    }

    pub(super) enum Removal {}

    pub(super) fn removal(_everything: bool) -> anyhow::Result<Removal> {
        anyhow::bail!(LATER)
    }

    impl Removal {
        pub(super) fn changes(&self, _home: &std::path::Path) -> Vec<String> {
            match *self {}
        }

        pub(super) fn left_alone(&self, _home: &std::path::Path) -> Option<String> {
            match *self {}
        }

        pub(super) fn apply(self) -> anyhow::Result<()> {
            match self {}
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use crate::Cli;

    #[test]
    fn json_goes_with_a_dry_run_or_the_status() {
        let parses =
            |args: &[&str]| Cli::try_parse_from(["tasket", "service"].iter().chain(args)).is_ok();
        assert!(parses(&["install"]));
        assert!(parses(&["install", "--dry-run", "--json"]));
        assert!(parses(&["status", "--json"]));
        assert!(!parses(&["install", "--json"]));
        assert!(!parses(&["install", "--dry-run", "--yes"]));
    }
}

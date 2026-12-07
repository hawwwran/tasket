//! `tasket service install|uninstall|status`: the server starts at login (plan section 4,
//! process model). On Linux a systemd user unit runs `tasket serve`; macOS and Windows
//! follow in Phase 6, once Linux works completely.

#[cfg(target_os = "linux")]
mod systemd;
#[cfg(target_os = "linux")]
use systemd as platform;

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
    },
    /// Stop starting the server at login. The server stops; the next client starts one.
    Uninstall,
    /// Whether the server starts at login, and whether the service runs it now. Exits
    /// with 0 when both are so.
    Status,
}

pub(crate) fn run(service: Service) -> anyhow::Result<ExitCode> {
    match service.action {
        Action::Install { yes } => platform::install(yes),
        Action::Uninstall => platform::uninstall(),
        Action::Status => platform::status(),
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use std::process::ExitCode;

    const LATER: &str = "tasket service runs on Linux only so far; macOS and Windows follow";

    pub(super) fn install(_yes: bool) -> anyhow::Result<ExitCode> {
        anyhow::bail!(LATER)
    }

    pub(super) fn uninstall() -> anyhow::Result<ExitCode> {
        anyhow::bail!(LATER)
    }

    pub(super) fn status() -> anyhow::Result<ExitCode> {
        anyhow::bail!(LATER)
    }
}

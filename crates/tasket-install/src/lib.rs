//! Checks and installs Tasket's integrations with coding agents (plan section 10).
//!
//! For Claude Code that is the `tasket` plugin, a one-plugin marketplace written to
//! the data dir from the files embedded from `integrations/claude-code`, and in each
//! config dir's `settings.json` the rule that lets an agent read attachments. The
//! plugin's hooks module draws the agent's line, so the `statusLine` entry an earlier
//! install wrote there is taken out. The CLI
//! (`tasket install claude-code`, `tasket install --check`) and the desktop app share
//! this code:
//!
//! 1. [`TasketBinary::resolve`] and [`resolve_claude`] pick the binaries, and
//!    [`detect_config_dirs`] the config dirs.
//! 2. [`check`] reports what is set up where. It only reads: files, and
//!    `claude plugin list --json`.
//! 3. [`plan`] turns the report into a list of [`Change`]s with a description each,
//!    for the caller to show before anything happens.
//! 4. [`Plan::apply`] (or [`Change::apply`] one by one) carries them out.
//!
//! For Codex it is the MCP server and the hooks in its `config.toml`: the report's
//! [`CodexReport`], and [`codex_plan`] and [`codex_removal`] for its changes.

mod binaries;
mod claude_cli;
mod codex;
mod config_dirs;
mod files;
mod json_edit;
mod plan;
mod plugin;
mod read_rule;
mod report;
mod shell;
mod status_line;
mod summary;

use std::path::PathBuf;

pub use binaries::{TasketBinary, resolve_claude, resolve_codex};
pub use claude_cli::{ClaudeCli, SystemClaude};
pub use codex::{
    CodexReport, ConfigState as CodexConfigState, Entry as CodexEntry, HOME_ENV as CODEX_HOME_ENV,
    HookEvent as CodexHookEvent, HookState as CodexHookState, Part as CodexPart,
    ServerState as CodexServerState,
};
pub use config_dirs::{ConfigDir, detect_config_dirs};
pub use plan::{
    ApplyError, Change, Integration, Plan, Skip, Unmade, codex_plan, codex_removal, plan, removal,
};
pub use plugin::{FilesState, MARKETPLACE_NAME, PLUGIN_ID, plugin_dir};
pub use read_rule::ReadRuleState;
pub use report::{
    ClaudeCodeReport, DirReport, InstalledPlugin, MarketplaceState, PluginState, ReadRuleReport,
    Report, Setup, StatusLineReport, check,
};
pub use status_line::StatusLineState;
pub use summary::{
    BrowserSummary, CheckSummary, ClientSummary, ExtensionSummary, PlanSummary, ServiceState,
    ServiceSummary, SkippedSummary,
};

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("`{command}` could not start: {source}")]
    ClaudeStart {
        command: String,
        source: std::io::Error,
    },
    #[error("`{command}` failed ({status}): {stderr}")]
    ClaudeFailed {
        command: String,
        status: String,
        stderr: String,
    },
    #[error("`{command}` printed output Tasket cannot read: {reason}")]
    ClaudeOutput { command: String, reason: String },
    #[error("{}: {reason}", path.display())]
    Settings { path: PathBuf, reason: String },
    #[error("claude was not found on PATH or in ~/.local/bin")]
    NoClaude,
}

pub type Result<T> = std::result::Result<T, InstallError>;

pub(crate) fn io_error(path: &std::path::Path) -> impl FnOnce(std::io::Error) -> InstallError {
    let path = path.to_path_buf();
    move |source| InstallError::Io { path, source }
}

/// `path` with the home dir shown as `~`, for descriptions.
pub fn tilde(path: &std::path::Path, home: &std::path::Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

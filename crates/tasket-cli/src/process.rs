//! Processes as the server knows them: a pid with its start time, so a reused pid
//! counts as a new process (Phase 0 results, spike 1). Linux reads `/proc`; elsewhere
//! there is no chain, and the server goes by the session id alone.

use tasket_types::ProcessRef;

/// Far more than a wrapper chain between Claude Code and the bridge ever has.
const MAX_ANCESTORS: usize = 16;

/// Set by Claude Code for hooks and the Bash tool's commands: its own pid, which
/// survives `/clear`. Not given to the MCP servers it spawns (seen in 2.1.337).
pub(crate) const CLAUDE_PID_ENV: &str = "CLAUDE_PID";

/// The Claude Code process this command runs under, when Claude Code named it and it
/// can be read.
pub(crate) fn claude_code() -> Option<ProcessRef> {
    let pid = std::env::var(CLAUDE_PID_ENV).ok()?.parse().ok()?;
    stat(pid).map(|(_, start)| ProcessRef { pid, start })
}

/// Whether the process still runs: its pid, started at the same time.
pub(crate) fn is_running(process: &ProcessRef) -> bool {
    stat(process.pid).is_some_and(|(_, start)| start == process.start)
}

/// This process's ancestors, parent first, up to init.
pub(crate) fn ancestors() -> Vec<ProcessRef> {
    let mut chain = Vec::new();
    let mut pid = parent_id();
    while pid > 1 && chain.len() < MAX_ANCESTORS {
        let Some((parent, start)) = stat(pid) else {
            break;
        };
        chain.push(ProcessRef { pid, start });
        pid = parent;
    }
    chain
}

#[cfg(unix)]
fn parent_id() -> u32 {
    std::os::unix::process::parent_id()
}

#[cfg(not(unix))]
fn parent_id() -> u32 {
    0
}

/// Parent pid and start time (in clock ticks after boot) from `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
fn stat(pid: u32) -> Option<(u32, i64)> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name, field 2, sits in parentheses and may hold spaces or ")".
    let rest = &text[text.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // `fields[0]` is field 3 (state): the parent is field 4, the start time field 22.
    Some((fields.get(1)?.parse().ok()?, fields.get(19)?.parse().ok()?))
}

#[cfg(not(target_os = "linux"))]
fn stat(_pid: u32) -> Option<(u32, i64)> {
    None
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn this_process_and_its_parent_are_found() {
        assert!(stat(std::process::id()).is_some());
        assert!(stat(u32::MAX).is_none());
        let chain = ancestors();
        if parent_id() > 1 {
            assert_eq!(chain.first().map(|parent| parent.pid), Some(parent_id()));
        }
    }
}

//! `tasket statusline`: the row under Claude Code's prompt (plan section 5). It runs
//! on every refresh, so it answers fast and never fails: when the server cannot tell,
//! it says so in one dim word.

use std::io::Read;
use std::time::Duration;

use serde::Deserialize;
use tasket_client::Client;
use tasket_types::paths::DataDir;
use tasket_types::{AgentView, Client as Kind};

/// Claude Code waits for the status line; a server that does not answer within this
/// counts as offline (plan section 5).
const BUDGET: Duration = Duration::from_millis(150);

const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const RESET: &str = "\x1b[0m";

#[derive(Deserialize)]
struct Input {
    session_id: String,
}

pub(crate) fn offline() -> String {
    format!("{DIM}Tasket offline{RESET}")
}

pub(crate) async fn line(data: &DataDir) -> String {
    let mut raw = String::new();
    let input = std::io::stdin()
        .read_to_string(&mut raw)
        .ok()
        .and_then(|_| serde_json::from_str::<Input>(&raw).ok());
    let Some(input) = input else {
        return format!("{DIM}Tasket{RESET}");
    };
    let lookup = async {
        let client = Client::connect(data).await.ok()?;
        client
            .agent_by_session(Kind::ClaudeCode, &input.session_id)
            .await
            .ok()
    };
    match tokio::time::timeout(BUDGET, lookup).await {
        Ok(Some(Some(agent))) if agent.agent.ended_at.is_none() => render(&agent),
        // Not registered yet, or ended before a resume: SessionStart is on its way.
        Ok(Some(_)) => format!("{DIM}Tasket{RESET}"),
        Ok(None) | Err(_) => offline(),
    }
}

/// `Tasket  Paul · working on shop-web · 2 queued · #14 in progress`
fn render(view: &AgentView) -> String {
    let agent = &view.agent;
    let mut parts = vec![format!("{BOLD}{}{RESET}", printable(&agent.name))];
    if let Some(note) = &agent.note {
        parts.push(printable(note));
    }
    if view.queued > 0 {
        parts.push(format!("{} queued", view.queued));
    }
    if let Some(task) = &view.current {
        parts.push(format!("#{} in progress", task.id));
    }
    if view.questions > 0 {
        let noun = if view.questions == 1 {
            "question"
        } else {
            "questions"
        };
        parts.push(format!("{} {noun} for you", view.questions));
    }
    if agent.paused {
        parts.push("paused".into());
    }
    format!("{DIM}Tasket{RESET}  {}", parts.join(" · "))
}

/// Agents write their notes, and a newline or an escape sequence in one would break
/// the row or drive the terminal.
fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

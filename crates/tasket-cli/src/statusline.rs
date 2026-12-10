//! `tasket statusline`: the row under Claude Code's prompt (plan section 5). It runs
//! on every refresh, so it answers fast and never fails: when the server cannot tell,
//! it says so in one dim word. With `--json` it prints the same for the plugin's module,
//! which draws the line on the surfaces that never run the status line command.

use std::io::Read;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use tasket_client::Client;
use tasket_mcp::brief;
use tasket_types::paths::DataDir;
use tasket_types::{AgentView, Client as Kind};

/// Claude Code waits for the status line; a server that does not answer within this
/// counts as offline (plan section 5).
const BUDGET: Duration = Duration::from_millis(150);
/// The plugin's module waits longer for `--json`, and draws anew at every change: a
/// server that is only slow must not read as offline there.
const MODULE_BUDGET: Duration = Duration::from_secs(2);

const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const RESET: &str = "\x1b[0m";

#[derive(Deserialize)]
struct Input {
    session_id: String,
}

/// What the server said about the session's agent.
pub(crate) enum Seen {
    Agent(Box<AgentView>),
    /// Not registered yet, or ended before a resume: SessionStart is on its way.
    Unknown,
    /// No server, or none that answered in time.
    Offline,
}

pub(crate) async fn seen(data: &DataDir, for_module: bool) -> Seen {
    let mut raw = String::new();
    let input = std::io::stdin()
        .read_to_string(&mut raw)
        .ok()
        .and_then(|_| serde_json::from_str::<Input>(&raw).ok());
    let Some(input) = input else {
        return Seen::Unknown;
    };
    let lookup = async {
        let client = Client::connect(data).await.ok()?;
        client
            .agent_by_session(Kind::ClaudeCode, &input.session_id)
            .await
            .ok()
    };
    let budget = if for_module { MODULE_BUDGET } else { BUDGET };
    match tokio::time::timeout(budget, lookup).await {
        Ok(Some(Some(agent))) if agent.agent.ended_at.is_none() => Seen::Agent(Box::new(agent)),
        Ok(Some(_)) => Seen::Unknown,
        Ok(None) | Err(_) => Seen::Offline,
    }
}

impl Seen {
    /// `Tasket  Paul · working on shop-web · 2 queued · #14 in progress`
    pub(crate) fn line(&self) -> String {
        match self {
            Self::Agent(view) => {
                let mut parts = vec![format!(
                    "{BOLD}{}{RESET}",
                    brief::printable(&view.agent.name)
                )];
                parts.extend(brief::status_parts(view));
                format!("{DIM}Tasket{RESET}  {}", parts.join(" · "))
            }
            Self::Unknown => format!("{DIM}Tasket{RESET}"),
            Self::Offline => format!("{DIM}Tasket offline{RESET}"),
        }
    }

    /// The same for the plugin's module, which draws the line itself: the name, and
    /// what follows it. Without an agent the name is null and `detail` is empty or
    /// `offline`.
    pub(crate) fn json(&self) -> String {
        let (name, detail) = match self {
            Self::Agent(view) => (
                Some(brief::printable(&view.agent.name)),
                brief::status_parts(view).join(" · "),
            ),
            Self::Unknown => (None, String::new()),
            Self::Offline => (None, "offline".to_owned()),
        };
        json!({ "name": name, "detail": detail }).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use tasket_types::{Agent, AutoTake, TaskBrief, Turn};

    fn agent() -> Seen {
        Seen::Agent(Box::new(AgentView {
            agent: Agent {
                id: 3,
                name: "Paul".into(),
                client: Kind::ClaudeCode,
                session_key: "abc".into(),
                cwd: None,
                project: None,
                note: Some("checkout\u{1b}[2J \"button\"".into()),
                paused: false,
                auto_take: AutoTake::Named,
                turn: Turn::Idle,
                last_seen: 0,
                created_at: 0,
                ended_at: None,
            },
            queued: 2,
            questions: 0,
            current: Some(TaskBrief {
                id: 14,
                title: "t".into(),
            }),
        }))
    }

    #[test]
    fn the_module_gets_the_name_and_the_rest_apart() {
        let said = |seen: Seen| serde_json::from_str::<Value>(&seen.json()).unwrap();
        assert_eq!(
            said(agent()),
            json!({
                "name": "Paul",
                "detail": "checkout[2J \"button\" · 2 queued · #14 in progress",
            })
        );
        assert_eq!(said(Seen::Unknown), json!({ "name": null, "detail": "" }));
        assert_eq!(
            said(Seen::Offline),
            json!({ "name": null, "detail": "offline" })
        );
    }

    #[test]
    fn the_terminal_line_names_the_agent_in_bold_after_a_dim_tasket() {
        assert_eq!(
            agent().line(),
            "\x1b[2mTasket\x1b[0m  \x1b[1mPaul\x1b[0m · checkout[2J \"button\" · 2 queued · #14 in progress"
        );
        assert_eq!(Seen::Offline.line(), "\x1b[2mTasket offline\x1b[0m");
        assert_eq!(Seen::Unknown.line(), "\x1b[2mTasket\x1b[0m");
    }
}

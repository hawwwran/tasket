//! `tasket hook <event>`: Claude Code's hooks (plan sections 5 and 6, Phase 0 results,
//! spikes 1 and 2). Each reads the hook's JSON on standard input. A hook must never break
//! the user's session, so a failure goes to standard error and the exit code stays 0.

use std::io::{Read, Write};
use std::path::Path;

use serde::Deserialize;
use serde_json::json;
use tasket_client::{Client, ClientError};
use tasket_mcp::brief;
use tasket_types::paths::DataDir;
use tasket_types::{
    AgentView, Client as Kind, ProcessQuery, ProcessRef, RegisterAgent, SessionSource, StopRequest,
};

use crate::process;
use crate::project::project_of;

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub(crate) enum Event {
    SessionStart,
    UserPromptSubmit,
    Stop,
    SessionEnd,
}

#[derive(Debug, Deserialize)]
struct Input {
    session_id: String,
    #[serde(default)]
    cwd: Option<String>,
    /// SessionStart: startup, resume, clear or compact.
    #[serde(default)]
    source: Option<String>,
    /// SessionEnd: why the session ended.
    #[serde(default)]
    reason: Option<String>,
    /// Stop: the text that ended the turn.
    #[serde(default)]
    last_assistant_message: Option<String>,
}

pub(crate) async fn run(data: &DataDir, exe: &Path, event: Event) -> anyhow::Result<()> {
    let mut raw = String::new();
    std::io::stdin().read_to_string(&mut raw)?;
    let input: Input = serde_json::from_str(&raw)?;
    match event {
        Event::SessionStart => {
            // Started here at the latest, so the status line has a name from the first frame.
            let client = Client::connect_or_start(data, exe).await?;
            let agent = session_start(&client, &input).await?;
            print_context("SessionStart", &start_context(&agent));
        }
        Event::UserPromptSubmit => {
            let Some(client) = running(data).await? else {
                return Ok(());
            };
            let agent = agent_of(&client, &input).await?;
            client.agent_prompt(agent.agent.id).await?;
        }
        Event::Stop => {
            let Some(client) = running(data).await? else {
                return Ok(());
            };
            let agent = agent_of(&client, &input).await?;
            let question = input
                .last_assistant_message
                .as_deref()
                .is_some_and(ends_with_question);
            let outcome = client
                .agent_stop(agent.agent.id, &StopRequest { question })
                .await?;
            if let Some(task) = outcome.task {
                print_context("Stop", &brief::claimed(&task));
            }
        }
        Event::SessionEnd => {
            let Some(client) = running(data).await? else {
                return Ok(());
            };
            // A `/clear` ends the session only to start the next one, whose SessionStart
            // takes the agent over when the server ties this process to the session.
            if input.reason.as_deref() == Some("clear") && carried_over(&client, &input).await? {
                return Ok(());
            }
            if let Some(agent) = client
                .agent_by_session(Kind::ClaudeCode, &input.session_id)
                .await?
            {
                client.agent_end(agent.agent.id).await?;
            }
        }
    }
    Ok(())
}

/// The server, when one runs: only SessionStart starts one.
async fn running(data: &DataDir) -> anyhow::Result<Option<Client>> {
    match Client::connect(data).await {
        Ok(client) => Ok(Some(client)),
        Err(ClientError::NotRunning(_)) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

async fn session_start(client: &Client, input: &Input) -> Result<AgentView, ClientError> {
    // An unknown source from a newer Claude Code counts as a fresh start.
    let source = input
        .source
        .as_deref()
        .and_then(|source| source.parse().ok())
        .unwrap_or(SessionSource::Startup);
    let process = process::claude_code();
    client
        .register(&registration(input, Some(source), process))
        .await
}

/// Whether the server ties this Claude Code process to the ending session, so that the
/// next SessionStart moves its agent. Not when SessionStart never registered the process.
async fn carried_over(client: &Client, input: &Input) -> Result<bool, ClientError> {
    let Some(process) = process::claude_code() else {
        return Ok(false);
    };
    // No spawn key: the server must find the process itself, not fall back to a session.
    let query = ProcessQuery {
        client: Kind::ClaudeCode,
        spawn: String::new(),
        procs: ProcessRef::join(&[process]),
    };
    Ok(client
        .agent_by_process(&query)
        .await?
        .is_some_and(|agent| agent.agent.session_key == input.session_id))
}

/// The session's agent, registered here when its SessionStart never reached Tasket.
async fn agent_of(client: &Client, input: &Input) -> Result<AgentView, ClientError> {
    match client
        .agent_by_session(Kind::ClaudeCode, &input.session_id)
        .await?
    {
        Some(agent) if agent.agent.ended_at.is_none() => Ok(agent),
        // Registering again also revives an agent ended while its session was away.
        _ => client.register(&registration(input, None, None)).await,
    }
}

fn registration(
    input: &Input,
    source: Option<SessionSource>,
    process: Option<ProcessRef>,
) -> RegisterAgent {
    let cwd = input.cwd.clone().filter(|cwd| !cwd.is_empty());
    RegisterAgent {
        client: Kind::ClaudeCode,
        session_key: input.session_id.clone(),
        project: cwd.as_deref().map(Path::new).and_then(project_of),
        cwd,
        source,
        process,
    }
}

fn start_context(agent: &AgentView) -> String {
    let mut text = brief::welcome(agent);
    if let Some(task) = &agent.current {
        text.push_str(&format!(
            " You hold task #{} {}: carry on with it, and finish it with Tasket `complete`.",
            task.id, task.title
        ));
    }
    text
}

/// Claude Code reads `additionalContext` and carries on with it: after a Stop, as
/// "Stop hook says" (Phase 0 results, spike 2).
fn print_context(event: &str, text: &str) {
    let output = json!({
        "hookSpecificOutput": {
            "hookEventName": event,
            "additionalContext": text,
        }
    });
    // A hook exits 0 whatever happens; a closed pipe means Claude Code no longer reads.
    let _ = writeln!(std::io::stdout(), "{output}");
}

/// Whether the turn ended by asking the user something: its last non-empty line ends
/// with "?" once trailing Markdown emphasis, quotes and brackets are stripped. Chaining
/// a task then would bury the question (spike 2).
fn ends_with_question(message: &str) -> bool {
    message
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .is_some_and(|line| {
            line.trim_end_matches(|c: char| c.is_whitespace() || "*_~'\"”’»)]}>".contains(c))
                .ends_with(['?', '？'])
        })
}

#[cfg(test)]
mod tests {
    use super::ends_with_question;

    #[test]
    fn questions_to_the_user_are_recognised() {
        assert!(ends_with_question(
            "Done.\n\nShould I also update the tests?"
        ));
        assert!(ends_with_question("Which one do you want: **A or B?**\n\n"));
        assert!(ends_with_question("Shall I go on? (yes/no?)"));
        assert!(ends_with_question("He asked \"why?\""));
        assert!(ends_with_question("もう一度試しますか？"));
        assert!(!ends_with_question(
            "Why? Because the header overlapped.\nFixed it."
        ));
        assert!(!ends_with_question("Fixed. See `foo?`."));
        assert!(!ends_with_question("Renamed it to `is_valid?`"));
        assert!(!ends_with_question(""));
    }
}

//! `tasket hook <event>`: Claude Code's hooks, and with `--client codex` Codex's (plan
//! sections 5 and 6, Phase 0 results, spikes 1, 2 and 4). Each reads the hook's JSON on
//! standard input. A hook must never break the user's session, so a failure goes to
//! standard error and the exit code stays 0.
//!
//! The two clients send the same fields this reads. They differ in the answer: Codex
//! refuses fields it does not know, so a task handed over at Stop goes back to it as the
//! reason of a block, where Claude Code takes it as context. Codex knows no process to
//! carry an agent across a `/clear`, so each of its sessions is an agent of its own.

use std::io::{Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::json;
use tasket_client::{Client, ClientError};
use tasket_mcp::brief;
use tasket_types::paths::DataDir;
use tasket_types::{
    AgentView, Client as Kind, CutRequest, Millis, ProcessQuery, ProcessRef, RegisterAgent,
    SessionSource, StopRequest, TurnRequest,
};

use crate::process;
use crate::project::project_of;

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub(crate) enum Event {
    SessionStart,
    UserPromptSubmit,
    /// Claude Code: a turn began, as the plugin's hooks module hears each one. The turn
    /// of a prompt typed during the one before it runs no UserPromptSubmit hook.
    TurnStart,
    Stop,
    /// Claude Code: an interrupt ended the turn, which runs no Stop hook.
    Interrupt,
    /// Claude Code: a failed request ended the turn, which runs no Stop hook either.
    StopFailure,
    SessionEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum HookClient {
    ClaudeCode,
    Codex,
}

impl HookClient {
    fn kind(self) -> Kind {
        match self {
            Self::ClaudeCode => Kind::ClaudeCode,
            Self::Codex => Kind::Codex,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Input {
    session_id: String,
    #[serde(default)]
    cwd: Option<String>,
    /// SessionStart: startup, resume, clear or compact. Interrupt: who stopped the turn,
    /// user, session or system.
    #[serde(default)]
    source: Option<String>,
    /// SessionEnd: why the session ended. Interrupt: what ended the turn, stop (Esc,
    /// Ctrl+C), permission_denied, rewind or other.
    #[serde(default)]
    reason: Option<String>,
    /// Stop: the text that ended the turn.
    #[serde(default)]
    last_assistant_message: Option<String>,
    /// TurnStart: when the plugin's module heard the turn begin, which is earlier than
    /// this process started by as long as it took to start.
    #[serde(default)]
    at: Option<Millis>,
}

pub(crate) async fn run(
    data: &DataDir,
    exe: &Path,
    event: Event,
    from: HookClient,
) -> anyhow::Result<()> {
    // Before anything that takes time: the server orders a turn's start and the end of
    // the one before it by when their hooks started.
    let at = clock();
    let mut raw = String::new();
    std::io::stdin().read_to_string(&mut raw)?;
    let input: Input = serde_json::from_str(&raw)?;
    let kind = from.kind();
    match event {
        Event::SessionStart => {
            // Started here at the latest, so the agent's line has a name at its first polls.
            let client = Client::connect_or_start(data, exe).await?;
            let agent = session_start(&client, &input, from).await?;
            print(&context("SessionStart", &start_context(&agent)));
        }
        Event::UserPromptSubmit => {
            let Some(client) = running(data).await? else {
                return Ok(());
            };
            let agent = agent_of(&client, &input, kind).await?;
            client.agent_prompt(agent.agent.id).await?;
        }
        Event::TurnStart => {
            let Some(client) = running(data).await? else {
                return Ok(());
            };
            if let Some(agent) = live_agent(&client, &input, kind).await? {
                let began = TurnRequest {
                    at: input.at.unwrap_or(at),
                };
                client.agent_turn(agent.agent.id, &began).await?;
            }
        }
        Event::Stop => {
            let Some(client) = running(data).await? else {
                return Ok(());
            };
            let agent = agent_of(&client, &input, kind).await?;
            let question = input
                .last_assistant_message
                .as_deref()
                .is_some_and(ends_with_question);
            let outcome = client
                .agent_stop(agent.agent.id, &StopRequest { question })
                .await?;
            let mut handed = String::new();
            if !outcome.news.is_empty() {
                handed.push_str(&brief::news(&outcome.news, &data.attachments()));
            }
            if let Some(task) = &outcome.task {
                if !handed.is_empty() {
                    handed.push('\n');
                }
                handed.push_str(&brief::claimed(task, &data.attachments()));
            }
            if !handed.is_empty() {
                print(&handed_over(from, &handed));
            }
        }
        Event::Interrupt | Event::StopFailure => {
            let Some(client) = running(data).await? else {
                return Ok(());
            };
            let Some(agent) = live_agent(&client, &input, kind).await? else {
                return Ok(());
            };
            let cut = CutRequest {
                stopped_by_user: matches!(event, Event::Interrupt) && stopped_by_user(&input),
                at: Some(at),
            };
            client.agent_cut(agent.agent.id, &cut).await?;
        }
        Event::SessionEnd => {
            let Some(client) = running(data).await? else {
                return Ok(());
            };
            // A `/clear` ends the session only to start the next one, whose SessionStart
            // takes the agent over when the server ties this process to the session.
            if from == HookClient::ClaudeCode
                && input.reason.as_deref() == Some("clear")
                && carried_over(&client, &input).await?
            {
                return Ok(());
            }
            if let Some(agent) = client.agent_by_session(kind, &input.session_id).await? {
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

async fn session_start(
    client: &Client,
    input: &Input,
    from: HookClient,
) -> Result<AgentView, ClientError> {
    // An unknown source from a newer client, such as Codex's fork, counts as a fresh start.
    let source = input
        .source
        .as_deref()
        .and_then(|source| source.parse().ok())
        .unwrap_or(SessionSource::Startup);
    // Codex run from a Claude Code session inherits its `CLAUDE_PID`, which is not Codex.
    let process = match from {
        HookClient::ClaudeCode => process::claude_code(),
        HookClient::Codex => None,
    };
    client
        .register(&registration(input, from.kind(), Some(source), process))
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

/// The session's agent while its session runs. Unlike `agent_of` it registers nothing: a
/// hook nobody waits for may come in after the session's end, as when a second Ctrl+C
/// quits, and must not bring the agent back.
async fn live_agent(
    client: &Client,
    input: &Input,
    kind: Kind,
) -> Result<Option<AgentView>, ClientError> {
    let agent = client.agent_by_session(kind, &input.session_id).await?;
    Ok(agent.filter(|agent| agent.agent.ended_at.is_none()))
}

fn clock() -> Millis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as Millis)
}

/// The session's agent, registered here when its SessionStart never reached Tasket.
async fn agent_of(client: &Client, input: &Input, kind: Kind) -> Result<AgentView, ClientError> {
    match client.agent_by_session(kind, &input.session_id).await? {
        Some(agent) if agent.agent.ended_at.is_none() => Ok(agent),
        // Registering again also revives an agent ended while its session was away.
        _ => {
            client
                .register(&registration(input, kind, None, None))
                .await
        }
    }
}

fn registration(
    input: &Input,
    kind: Kind,
    source: Option<SessionSource>,
    process: Option<ProcessRef>,
) -> RegisterAgent {
    let cwd = input.cwd.clone().filter(|cwd| !cwd.is_empty());
    RegisterAgent {
        client: kind,
        session_key: input.session_id.clone(),
        project: cwd.as_deref().map(Path::new).and_then(project_of),
        cwd,
        source,
        process,
    }
}

fn start_context(agent: &AgentView) -> String {
    let mut text = brief::welcome(agent, true);
    if let Some(task) = &agent.current {
        text.push_str(&format!(
            " You hold task #{} {}: carry on with it, and finish it with Tasket `complete`.",
            task.id, task.title
        ));
    }
    text
}

/// Claude Code reads `additionalContext` and carries on with it: after a Stop, as
/// "Stop hook says" (Phase 0 results, spike 2). Codex reads it at SessionStart.
fn context(event: &str, text: &str) -> serde_json::Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": event,
            "additionalContext": text,
        }
    })
}

/// The Stop hook's answer that hands a task or news over. Codex refuses any field it does not
/// know, so it gets the block it goes on from, with the task as its next instruction
/// (spike 4).
fn handed_over(from: HookClient, task: &str) -> serde_json::Value {
    match from {
        HookClient::ClaudeCode => context("Stop", task),
        HookClient::Codex => json!({"decision": "block", "reason": task}),
    }
}

fn print(output: &serde_json::Value) {
    // A hook exits 0 whatever happens; a closed pipe means the client no longer reads.
    let _ = writeln!(std::io::stdout(), "{output}");
}

/// Whether a person stopped the turn and left the session free: Esc or Ctrl+C. Not a
/// denied permission or a return to an earlier prompt, after which the user has the
/// word, nor a stop by another session or a program, which may come again at each try.
fn stopped_by_user(interrupt: &Input) -> bool {
    interrupt.source.as_deref() == Some("user") && interrupt.reason.as_deref() == Some("stop")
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
    use serde_json::json;

    use super::{HookClient, Input, context, ends_with_question, handed_over, stopped_by_user};

    #[test]
    fn each_client_gets_a_task_in_the_answer_it_reads() {
        assert_eq!(
            handed_over(HookClient::ClaudeCode, "Do #3."),
            json!({"hookSpecificOutput": {"hookEventName": "Stop", "additionalContext": "Do #3."}})
        );
        // Exactly these two fields: Codex refuses an answer with any other.
        assert_eq!(
            handed_over(HookClient::Codex, "Do #3."),
            json!({"decision": "block", "reason": "Do #3."})
        );
        assert_eq!(
            context("SessionStart", "Hi."),
            json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": "Hi."}})
        );
    }

    #[test]
    fn only_a_persons_stop_leaves_the_session_free() {
        let interrupt = |source: &str, reason: &str| -> Input {
            serde_json::from_value(json!({
                "session_id": "s1",
                "hook_event_name": "Interrupt",
                "source": source,
                "reason": reason,
                "via": "terminal",
            }))
            .unwrap()
        };
        assert!(stopped_by_user(&interrupt("user", "stop")));
        assert!(!stopped_by_user(&interrupt("user", "permission_denied")));
        assert!(!stopped_by_user(&interrupt("user", "rewind")));
        assert!(!stopped_by_user(&interrupt("system", "stop")));
        assert!(!stopped_by_user(&interrupt("session", "stop")));
        // A StopFailure names neither.
        let failure: Input = serde_json::from_value(json!({"session_id": "s1"})).unwrap();
        assert!(!stopped_by_user(&failure));
    }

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

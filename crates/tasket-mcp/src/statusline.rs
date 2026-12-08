//! Codex's status line (plan section 5): the bridge is the provider for Codex's
//! experimental `tui_extensions_statusline` feature, as the Codex source defines it (Phase
//! 0 results, spike 4). The `register` tool advertises a `ui://` resource; once the user
//! picks it in `/statusline`, the TUI reads it every second with a snapshot of the thread
//! it shows. The first read that fails or takes a second stops the reading until the user
//! picks the provider again, so every read gets an answer, within [`BUDGET`].

use std::time::Duration;

use rmcp::model::{JsonObject, MetaObject, ReadResourceResult, ResourceContents};
use serde_json::{Value, json};
use tasket_types::AgentView;

use crate::brief;

pub const URI: &str = "ui://tasket/statusline";

/// For the server's answer: Codex gives a read one second, and the rest of it goes to the
/// trip through Codex and to the bridge.
pub(crate) const BUDGET: Duration = Duration::from_millis(500);

/// Where the read's `_meta` carries the snapshot.
const STATE: &str = "com.openai/codex-statusline-state";

/// The tool `_meta` that makes the tool's server a provider. Codex's picker lists it under
/// the tool's title.
pub(crate) fn advertisement() -> MetaObject {
    let mut meta = JsonObject::new();
    meta.insert(
        "openai/ui".into(),
        json!({ "entrypoints": [{ "type": "statusline", "resourceUri": URI }] }),
    );
    MetaObject::from(meta)
}

/// The id of the thread the TUI shows. A root thread's id is its session's
/// (`SessionId::from(thread_id)` in Codex), so it names the agent unless the thread is a
/// subagent's.
pub(crate) fn thread(meta: &JsonObject) -> Option<&str> {
    meta.get(STATE)?.get("thread")?.get("id")?.as_str()
}

/// What the server said about the thread's agent.
pub(crate) enum Seen {
    Agent(Box<AgentView>),
    /// Not registered yet, or its session ended.
    Unknown,
    /// No server, or none that answered in time.
    Offline,
}

/// The resource as Codex takes it: one text content, the advertised URI, a JSON UI tree.
pub(crate) fn answer(seen: &Seen) -> ReadResourceResult {
    ReadResourceResult::new(vec![ResourceContents::TextResourceContents {
        uri: URI.into(),
        mime_type: Some("application/json".into()),
        text: tree(seen).to_string(),
        meta: None,
    }])
}

/// `Tasket  Paul · working on shop-web · 2 queued · #14 in progress`, the name in bold, as
/// in Claude Code's status line.
fn tree(seen: &Seen) -> Value {
    let view = match seen {
        Seen::Agent(view) if view.agent.ended_at.is_none() => view,
        Seen::Agent(_) | Seen::Unknown => return json!("Tasket"),
        Seen::Offline => return json!("Tasket offline"),
    };
    let mut children = vec![
        json!("Tasket  "),
        json!({ "type": "bold", "children": [brief::printable(&view.agent.name)] }),
    ];
    let rest: String = brief::status_parts(view)
        .iter()
        .map(|part| format!(" · {part}"))
        .collect();
    if !rest.is_empty() {
        children.push(json!(rest));
    }
    json!({
        "type": "text",
        // Without it the TUI splits the strings at spaces and may drop those at their ends.
        "props": { "preserveWhitespace": true },
        "children": children,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasket_types::{Agent, AutoTake, Client, TaskBrief, Turn};

    fn view() -> AgentView {
        AgentView {
            agent: Agent {
                id: 3,
                name: "Paul".into(),
                client: Client::Codex,
                session_key: "019a".into(),
                cwd: None,
                project: None,
                note: Some("checkout\u{1b}[2J button".into()),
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
        }
    }

    #[test]
    fn the_thread_comes_from_the_snapshot() {
        let meta = json!({ STATE: { "thread": { "id": "019a", "name": null } } });
        assert_eq!(thread(meta.as_object().unwrap()), Some("019a"));
        assert_eq!(thread(&JsonObject::new()), None);
    }

    #[test]
    fn the_answer_is_one_json_text_under_the_advertised_uri() {
        let answer = serde_json::to_value(answer(&Seen::Agent(Box::new(view())))).unwrap();
        let contents = answer["contents"].as_array().unwrap();
        assert_eq!(contents.len(), 1);
        assert_eq!(contents[0]["uri"], URI);
        assert_eq!(contents[0]["mimeType"], "application/json");
        let tree: Value = serde_json::from_str(contents[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            tree["children"],
            json!([
                "Tasket  ",
                { "type": "bold", "children": ["Paul"] },
                " · checkout[2J button · 2 queued · #14 in progress",
            ])
        );
        let advertised = serde_json::to_value(advertisement()).unwrap();
        assert_eq!(
            advertised["openai/ui"]["entrypoints"][0]["resourceUri"],
            URI
        );
    }

    #[test]
    fn an_unknown_or_ended_agent_and_no_server_still_get_a_line() {
        let mut ended = view();
        ended.agent.ended_at = Some(1);
        for (seen, line) in [
            (Seen::Unknown, "Tasket"),
            (Seen::Agent(Box::new(ended)), "Tasket"),
            (Seen::Offline, "Tasket offline"),
        ] {
            assert_eq!(tree(&seen), json!(line));
        }
    }
}

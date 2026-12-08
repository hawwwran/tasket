//! `tasket watch`: the Claude Code plugin's monitor (plan section 6, Delivery 3; Phase 0
//! results, spike 3). Claude Code runs it for the length of an interactive session and
//! hands each line it prints to the session as a prompt, which an idle session acts on.
//! It prints one when the session's agent sits idle with a task it can take, so a task
//! queued for an idle agent starts with nobody typing. Every line on standard output
//! reaches the agent: errors go to standard error.

use std::time::Duration;

use tasket_client::{Client, ClientError, EventStream, StreamItem};
use tasket_mcp::brief;
use tasket_types::paths::DataDir;
use tasket_types::{Client as Kind, ProcessQuery, ProcessRef, TaskBrief, TaskId};

use crate::output::say;
use crate::process;

/// Set by Claude Code for the processes it starts (Phase 0 results, spike 1).
const CLAUDE_SESSION_ENV: &str = "CLAUDE_CODE_SESSION_ID";
/// Between tries to reach a server that does not run, and between checks that Claude Code
/// still does.
const PAUSE: Duration = Duration::from_secs(5);
/// Changes that come in a burst, such as a reordered queue, are looked at once.
const SETTLE: Duration = Duration::from_millis(200);

pub(crate) async fn run(data: &DataDir) -> anyhow::Result<()> {
    let spawn = std::env::var(CLAUDE_SESSION_ENV).unwrap_or_default();
    anyhow::ensure!(
        !spawn.is_empty(),
        "{CLAUDE_SESSION_ENV} is not set: Claude Code runs this as the plugin's monitor"
    );
    // The Claude Code process, through which the server finds the session it runs now,
    // after a `/clear` too (plan section 5, Identity). Without `CLAUDE_PID`, the processes
    // above, and the watch lasts as long as its parent.
    let (claude, procs) = match process::claude_code() {
        Some(claude) => (Some(claude), vec![claude]),
        None => {
            let procs = process::ancestors();
            (procs.first().copied(), procs)
        }
    };
    let mut watcher = Watcher {
        query: ProcessQuery {
            client: Kind::ClaudeCode,
            spawn,
            procs: ProcessRef::join(&procs),
        },
        told: None,
    };
    let mut failed = None;
    loop {
        if gone(claude.as_ref()) {
            return Ok(());
        }
        let error = match Client::connect(data).await {
            Ok(client) => match watcher.follow(&client, claude.as_ref()).await {
                Ok(Ended::Claude) => return Ok(()),
                Ok(Ended::Server) => None,
                Err(err) => Some(format!("{err:#}")),
            },
            // The session-start hook starts it; a watch only waits for one.
            Err(ClientError::NotRunning(_)) => None,
            Err(err) => Some(format!("{err:#}")),
        };
        // A server of another version may fail the same way on every try: an error is not
        // repeated while the tries keep failing with it.
        if let Some(error) = error
            .as_ref()
            .filter(|&error| failed.as_ref() != Some(error))
        {
            eprintln!("tasket watch: {error}");
        }
        failed = error;
        tokio::time::sleep(PAUSE).await;
    }
}

/// Claude Code stops its monitors when the session ends; this is for one that ended
/// without a word, so that the watch does not outlive it.
fn gone(claude: Option<&ProcessRef>) -> bool {
    claude.is_some_and(|claude| !process::is_running(claude))
}

enum Ended {
    /// The Claude Code process is gone.
    Claude,
    /// The server stopped: connect again.
    Server,
}

struct Watcher {
    query: ProcessQuery,
    /// The session last told of a task, and the task. It is not told of that task again
    /// until its agent has been seen busy, waiting or paused. A `/clear` starts another
    /// session, which never saw the line.
    told: Option<(String, TaskId)>,
}

impl Watcher {
    async fn follow(
        &mut self,
        client: &Client,
        claude: Option<&ProcessRef>,
    ) -> Result<Ended, ClientError> {
        let mut stream = client.events(None, false).await?;
        let mut alive = tokio::time::interval(PAUSE);
        loop {
            // One read across the liveness checks, so that its silence timeout runs on.
            let item = {
                let next = stream.next();
                tokio::pin!(next);
                loop {
                    tokio::select! {
                        item = &mut next => break item?,
                        _ = alive.tick() => if gone(claude) {
                            return Ok(Ended::Claude);
                        },
                    }
                }
            };
            match item {
                None => return Ok(Ended::Server),
                // Each change may be the one that queues a task or frees the agent.
                Some(StreamItem::Ready(_) | StreamItem::Change(_) | StreamItem::Reload(_)) => {
                    settle(&mut stream).await?;
                    if let Some(task) = self.check(client).await? {
                        // Ends the watch once nobody reads.
                        say!("{}", brief::wake(&task));
                    }
                }
                Some(StreamItem::Focus) => {}
            }
        }
    }

    /// The task to wake the agent for, unless it was told of it already.
    async fn check(&mut self, client: &Client) -> Result<Option<TaskBrief>, ClientError> {
        let woken = match client.agent_by_process(&self.query).await? {
            Some(agent) => client
                .agent_wake(agent.agent.id)
                .await?
                .task
                .map(|task| (agent.agent.session_key, task)),
            None => None,
        };
        Ok(self.wakes(woken))
    }

    fn wakes(&mut self, woken: Option<(String, TaskBrief)>) -> Option<TaskBrief> {
        let Some((session, task)) = woken else {
            self.told = None;
            return None;
        };
        let told = Some((session, task.id));
        (std::mem::replace(&mut self.told, told.clone()) != told).then_some(task)
    }
}

/// Reads on while changes keep coming, a moment apart at most.
async fn settle(stream: &mut EventStream) -> Result<(), ClientError> {
    while let Ok(item) = tokio::time::timeout(SETTLE, stream.next()).await {
        if item?.is_none() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_agent_is_woken_once_until_it_is_seen_busy() {
        let mut watcher = Watcher {
            query: ProcessQuery {
                client: Kind::ClaudeCode,
                spawn: "s".into(),
                procs: String::new(),
            },
            told: None,
        };
        let woken = |session: &str, id| {
            Some((
                session.to_owned(),
                TaskBrief {
                    id,
                    title: "t".into(),
                },
            ))
        };
        assert_eq!(watcher.wakes(woken("s1", 1)).map(|t| t.id), Some(1));
        // Still idle with the same task first in line: told once is enough.
        assert_eq!(watcher.wakes(woken("s1", 1)), None);
        // It went busy, or was paused, then idle again with a task: told again.
        assert_eq!(watcher.wakes(None), None);
        assert_eq!(watcher.wakes(woken("s1", 1)).map(|t| t.id), Some(1));
        // Another task first in line: it took the last one, even if no check saw it busy.
        assert_eq!(watcher.wakes(woken("s1", 2)).map(|t| t.id), Some(2));
        // After a `/clear` the conversation is a new one, told afresh.
        assert_eq!(watcher.wakes(woken("s2", 2)).map(|t| t.id), Some(2));
    }
}

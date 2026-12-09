//! `tasket mcp`: the stdio MCP server an agent's client spawns, serving the tools of
//! `tasket-mcp` over the HTTP API. Nothing but MCP may go to standard output.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use rmcp::ServiceExt;
use tasket_client::{Client, ClientError};
use tasket_mcp::{ApiResult, Call, Failure, TasketApi, TasketTools};
use tasket_types::paths::DataDir;
use tasket_types::{
    AgentId, AgentPatch, AgentQuery, AgentView, Attachment, AttachmentId, Claim, Client as Kind,
    Complete, NewComment, NewTask, News, NextRequest, ProcessQuery, ProcessRef, RegisterAgent,
    Task, TaskDetail, TaskId, TaskPatch, TaskQuery,
};

use crate::process;
use crate::project::project_of;

/// Set by Claude Code for the MCP servers it spawns (Phase 0 results, spike 1).
const CLAUDE_SESSION_ENV: &str = "CLAUDE_CODE_SESSION_ID";

pub(crate) async fn run(client: Client, data: DataDir, exe: PathBuf) -> anyhow::Result<()> {
    let cwd = std::env::current_dir().ok();
    let attachments = data.attachments();
    let bridge = Bridge {
        client: Mutex::new(client),
        data,
        exe,
        identity: Identity::from_env(),
        project: cwd.as_deref().and_then(project_of),
        cwd: cwd.map(|cwd| cwd.display().to_string()),
    };
    TasketTools::new(bridge, attachments)
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}

/// How the bridge tells which agent a call comes from (plan section 5, Identity).
enum Identity {
    /// The session Claude Code spawned the bridge in, and the processes above the
    /// bridge, one of which is Claude Code. The server maps them to the process's
    /// current session, which `/clear` and an in-session `/resume` change.
    ClaudeCode {
        spawn: String,
        procs: Vec<ProcessRef>,
    },
    /// Not spawned by Claude Code: Codex names its session on every call, and other
    /// clients get one session per bridge process.
    PerCall { own: String },
}

impl Identity {
    fn from_env() -> Self {
        let session = std::env::var(CLAUDE_SESSION_ENV).unwrap_or_default();
        // A bridge that has `CLAUDE_PID` was not spawned by Claude Code but by another
        // client running under it, which passed the session id down without being that
        // session.
        if !session.is_empty() && std::env::var_os(process::CLAUDE_PID_ENV).is_none() {
            return Self::ClaudeCode {
                spawn: session,
                procs: process::ancestors(),
            };
        }
        // A random id, as pids are reused (plan section 5: a UUID per bridge process).
        let mut bytes = [0u8; 16];
        let own = match getrandom::fill(&mut bytes) {
            Ok(()) => bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
            Err(_) => format!("{}-{}", std::process::id(), now_nanos()),
        };
        Self::PerCall {
            own: format!("bridge-{own}"),
        }
    }
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos())
}

struct Bridge {
    /// Replaced when the server went away and the bridge started a new one.
    client: Mutex<Client>,
    data: DataDir,
    exe: PathBuf,
    identity: Identity,
    cwd: Option<String>,
    project: Option<String>,
}

fn failed(err: ClientError) -> Failure {
    Failure(err.to_string())
}

/// The server is gone: refused, or a kept-alive connection to it closed. The calls this
/// guards only read and register, so sending them again is safe.
fn unreachable(err: &ClientError) -> bool {
    matches!(err, ClientError::Http(err) if err.is_connect() || err.is_request())
}

impl Bridge {
    fn client(&self) -> Client {
        self.client
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    async fn identify(&self, call: &Call) -> Result<AgentView, ClientError> {
        // Codex names its session on every call and Claude Code never does (spike 1), so
        // a named session wins over a Claude session id inherited from a Claude Code
        // that started this client.
        match (&call.session_id, &self.identity) {
            (Some(session), _) => self.register(Kind::Codex, session).await,
            (None, Identity::ClaudeCode { spawn, procs }) => {
                let session = self.claude_session(spawn, procs).await?;
                self.register(Kind::ClaudeCode, &session).await
            }
            (None, Identity::PerCall { own }) => self.register(Kind::Other, own).await,
        }
    }

    /// Registers on every call: registering is idempotent, and so each call counts as
    /// a sign of life and revives an agent the server had marked ended.
    async fn register(&self, kind: Kind, key: &str) -> Result<AgentView, ClientError> {
        // One Codex bridge serves all of Codex's chats, so its own directory says nothing
        // about a thread's project; Codex's hooks report that.
        let (cwd, project) = match kind {
            Kind::Codex => (None, None),
            _ => (self.cwd.clone(), self.project.clone()),
        };
        self.client()
            .register(&RegisterAgent {
                client: kind,
                session_key: key.to_owned(),
                cwd,
                project,
                source: None,
                process: None,
            })
            .await
    }

    /// The session Claude Code's process runs now: after a `/clear` or an in-session
    /// `/resume`, no longer the one the bridge was spawned in.
    async fn claude_session(
        &self,
        spawn: &str,
        procs: &[ProcessRef],
    ) -> Result<String, ClientError> {
        let query = ProcessQuery {
            client: Kind::ClaudeCode,
            spawn: spawn.to_owned(),
            procs: ProcessRef::join(procs),
        };
        Ok(match self.client().agent_by_process(&query).await? {
            Some(agent) => agent.agent.session_key,
            None => spawn.to_owned(),
        })
    }
}

impl TasketApi for Bridge {
    /// Every tool call starts here, so this is where a server that went away is started
    /// again, as at launch.
    async fn caller(&self, call: &Call) -> ApiResult<AgentView> {
        match self.identify(call).await {
            Err(err) if unreachable(&err) => {
                let fresh = Client::connect_or_start(&self.data, &self.exe)
                    .await
                    .map_err(failed)?;
                *self.client.lock().unwrap_or_else(PoisonError::into_inner) = fresh;
                self.identify(call).await.map_err(failed)
            }
            identified => identified.map_err(failed),
        }
    }

    /// Codex's status line asks this every second, with no tool call to come between, so
    /// a server that went away is looked for again here; one is never started for it.
    async fn agent_by_session(&self, kind: Kind, session: &str) -> ApiResult<Option<AgentView>> {
        match self.client().agent_by_session(kind, session).await {
            Err(err) if unreachable(&err) => {
                let fresh = Client::connect(&self.data).await.map_err(failed)?;
                *self.client.lock().unwrap_or_else(PoisonError::into_inner) = fresh.clone();
                fresh.agent_by_session(kind, session).await.map_err(failed)
            }
            found => found.map_err(failed),
        }
    }

    async fn agents(&self) -> ApiResult<Vec<AgentView>> {
        self.client()
            .agents(&AgentQuery::default())
            .await
            .map_err(failed)
    }

    async fn agent_by_name(&self, name: &str) -> ApiResult<AgentView> {
        self.client().agent_by_name(name).await.map_err(failed)
    }

    async fn update_agent(&self, id: AgentId, patch: &AgentPatch) -> ApiResult<AgentView> {
        self.client().update_agent(id, patch).await.map_err(failed)
    }

    async fn next(&self, req: &NextRequest) -> ApiResult<Claim> {
        self.client().next(req).await.map_err(failed)
    }

    async fn news(&self, id: AgentId) -> ApiResult<Vec<News>> {
        self.client().agent_news(id).await.map_err(failed)
    }

    async fn tasks(&self, query: &TaskQuery) -> ApiResult<Vec<Task>> {
        self.client().tasks(query).await.map_err(failed)
    }

    async fn task(&self, id: TaskId) -> ApiResult<TaskDetail> {
        self.client().task(id).await.map_err(failed)
    }

    async fn attachment_file(&self, id: AttachmentId) -> ApiResult<Vec<u8>> {
        self.client().attachment_file(id).await.map_err(failed)
    }

    async fn upload_attachment(&self, name: &str, bytes: Vec<u8>) -> ApiResult<Attachment> {
        self.client()
            .upload_attachment(Some(name), bytes)
            .await
            .map_err(failed)
    }

    async fn create_task(&self, req: &NewTask) -> ApiResult<Task> {
        self.client().create_task(req).await.map_err(failed)
    }

    async fn update_task(&self, id: TaskId, patch: &TaskPatch) -> ApiResult<Task> {
        self.client().update_task(id, patch).await.map_err(failed)
    }

    async fn comment(&self, id: TaskId, req: &NewComment) -> ApiResult<TaskDetail> {
        self.client().comment(id, req).await.map_err(failed)
    }

    async fn complete(&self, id: TaskId, req: &Complete) -> ApiResult<Task> {
        self.client().complete(id, req).await.map_err(failed)
    }
}

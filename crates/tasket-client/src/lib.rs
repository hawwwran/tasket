//! The HTTP client of the Tasket server, for every process but the server: the CLI,
//! the MCP bridge, hooks, the status line and the desktop app.

mod events;
mod start;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

pub use events::{EventStream, StreamItem};
use reqwest::{Method, RequestBuilder, StatusCode, Url};
use serde::de::DeserializeOwned;
use tasket_types::paths::DataDir;
use tasket_types::{
    AgentId, AgentPatch, AgentQuery, AgentView, ApiError, AppFocus, AppId, Attachment,
    AttachmentId, Claim, Client as AgentClient, Complete, ConnectedApp, CutRequest, Health, Inbox,
    InboxQuery, NewComment, NewProject, NewTask, News, NextRequest, PairCode, Pairing, PairingId,
    ProcessQuery, Project, ProjectPatch, ProjectQuery, RegisterAgent, ServerInfo, Settings,
    SettingsPatch, StopOutcome, StopRequest, Task, TaskDetail, TaskId, TaskPatch, TaskQuery,
    TurnRequest, UploadQuery, Wake,
};

/// The server is local: when it does not answer this fast, it does not run.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("no Tasket server runs for {0}")]
    NotRunning(String),
    /// The server answered with an error.
    #[error("{message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    #[error("talking to the Tasket server: {0}")]
    Http(#[from] reqwest::Error),
    #[error("{what}: {source}")]
    Io {
        what: String,
        #[source]
        source: std::io::Error,
    },
    #[error("the Tasket server did not answer within {seconds} s; its log is {log}")]
    StartTimeout { seconds: u64, log: String },
    #[error("the Tasket server stopped as it started; its log {log} says why")]
    StartFailed { log: String },
    #[error("following the Tasket server's events: {0}")]
    Stream(String),
}

impl ClientError {
    /// The `code` of an error answer, such as `not_found` or `conflict`.
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Api { code, .. } => Some(code),
            _ => None,
        }
    }
}

pub type Result<T, E = ClientError> = std::result::Result<T, E>;

pub(crate) fn io_error(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> ClientError {
    let what = what.into();
    move |source| ClientError::Io { what, source }
}

#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    base: Url,
    token: String,
}

impl Client {
    /// Connects to the server running for `data`.
    pub async fn connect(data: &DataDir) -> Result<Self> {
        let http = http_client()?;
        let Some(base) = running(&http, data).await else {
            return Err(ClientError::NotRunning(data.path().display().to_string()));
        };
        let token = std::fs::read_to_string(data.token())
            .map_err(io_error(format!("reading {}", data.token().display())))?;
        Ok(Self {
            http,
            base,
            token: token.trim().to_owned(),
        })
    }

    /// Connects, first starting `exe serve` in the background when no server runs.
    pub async fn connect_or_start(data: &DataDir, exe: &Path) -> Result<Self> {
        Self::connect_or_start_with(data, Command::new(exe)).await
    }

    /// As [`connect_or_start`](Self::connect_or_start), with `tasket` a command that runs
    /// the `tasket` binary and takes `serve` as its next argument: from inside the Flatpak
    /// one that starts it on the host.
    pub async fn connect_or_start_with(data: &DataDir, tasket: Command) -> Result<Self> {
        match Self::connect(data).await {
            Err(ClientError::NotRunning(_)) => {
                start::start(data, tasket).await?;
                Self::connect(data).await
            }
            connected => connected,
        }
    }

    pub async fn health(&self) -> Result<Health> {
        reply(self.request(Method::GET, &["health"])).await
    }

    /// Asks a running desktop app to bring its window forward.
    pub async fn focus_app(&self) -> Result<AppFocus> {
        reply(self.request(Method::POST, &["app", "focus"])).await
    }

    /// Asks an app with tasket-probe to let the user pick a widget in it.
    pub async fn pick_in_app(&self, id: AppId) -> Result<ConnectedApp> {
        reply(self.request(Method::POST, &["apps", &id.to_string(), "pick"])).await
    }

    pub async fn tasks(&self, query: &TaskQuery) -> Result<Vec<Task>> {
        reply(self.request(Method::GET, &["tasks"]).query(query)).await
    }

    pub async fn create_task(&self, req: &NewTask) -> Result<Task> {
        reply(self.request(Method::POST, &["tasks"]).json(req)).await
    }

    pub async fn task(&self, id: TaskId) -> Result<TaskDetail> {
        reply(self.request(Method::GET, &["tasks", &id.to_string()])).await
    }

    /// Uploads a file for a task or a comment to take, under the name to show it by. The
    /// server tells an image from the bytes.
    pub async fn upload_attachment(
        &self,
        name: Option<&str>,
        bytes: Vec<u8>,
    ) -> Result<Attachment> {
        let query = UploadQuery {
            name: name.map(str::to_owned),
        };
        reply(
            self.request(Method::POST, &["attachments"])
                .query(&query)
                .body(bytes),
        )
        .await
    }

    pub async fn attachment_file(&self, id: AttachmentId) -> Result<Vec<u8>> {
        let response = self
            .request(Method::GET, &["attachments", &id.to_string()])
            .send()
            .await?;
        if response.status().is_success() {
            Ok(response.bytes().await?.to_vec())
        } else {
            Err(failure(response).await)
        }
    }

    pub async fn update_task(&self, id: TaskId, patch: &TaskPatch) -> Result<Task> {
        reply(
            self.request(Method::PATCH, &["tasks", &id.to_string()])
                .json(patch),
        )
        .await
    }

    pub async fn comment(&self, id: TaskId, req: &NewComment) -> Result<TaskDetail> {
        reply(
            self.request(Method::POST, &["tasks", &id.to_string(), "comments"])
                .json(req),
        )
        .await
    }

    /// Marks the task's comments as seen by the user.
    pub async fn seen(&self, id: TaskId) -> Result<Task> {
        reply(self.request(Method::POST, &["tasks", &id.to_string(), "seen"])).await
    }

    pub async fn inbox(&self, query: &InboxQuery) -> Result<Inbox> {
        reply(self.request(Method::GET, &["inbox"]).query(query)).await
    }

    pub async fn complete(&self, id: TaskId, req: &Complete) -> Result<Task> {
        reply(
            self.request(Method::POST, &["tasks", &id.to_string(), "complete"])
                .json(req),
        )
        .await
    }

    pub async fn next(&self, req: &NextRequest) -> Result<Claim> {
        reply(self.request(Method::POST, &["tasks", "next"]).json(req)).await
    }

    pub async fn projects(&self, query: &ProjectQuery) -> Result<Vec<Project>> {
        reply(self.request(Method::GET, &["projects"]).query(query)).await
    }

    pub async fn create_project(&self, req: &NewProject) -> Result<Project> {
        reply(self.request(Method::POST, &["projects"]).json(req)).await
    }

    pub async fn update_project(&self, name: &str, patch: &ProjectPatch) -> Result<Project> {
        reply(self.request(Method::PATCH, &["projects", name]).json(patch)).await
    }

    pub async fn settings(&self) -> Result<Settings> {
        reply(self.request(Method::GET, &["settings"])).await
    }

    pub async fn update_settings(&self, patch: &SettingsPatch) -> Result<Settings> {
        reply(self.request(Method::PATCH, &["settings"]).json(patch)).await
    }

    pub async fn agents(&self, query: &AgentQuery) -> Result<Vec<AgentView>> {
        reply(self.request(Method::GET, &["agents"]).query(query)).await
    }

    pub async fn register(&self, req: &RegisterAgent) -> Result<AgentView> {
        reply(
            self.request(Method::POST, &["agents", "register"])
                .json(req),
        )
        .await
    }

    pub async fn agent(&self, id: AgentId) -> Result<AgentView> {
        reply(self.request(Method::GET, &["agents", &id.to_string()])).await
    }

    pub async fn agent_by_name(&self, name: &str) -> Result<AgentView> {
        reply(self.request(Method::GET, &["agents", "by-name", name])).await
    }

    pub async fn agent_by_session(
        &self,
        client: AgentClient,
        key: &str,
    ) -> Result<Option<AgentView>> {
        reply(self.request(Method::GET, &["agents", "by-session", client.as_str(), key])).await
    }

    pub async fn agent_by_process(&self, query: &ProcessQuery) -> Result<Option<AgentView>> {
        reply(
            self.request(Method::GET, &["agents", "by-process"])
                .query(query),
        )
        .await
    }

    pub async fn update_agent(&self, id: AgentId, patch: &AgentPatch) -> Result<AgentView> {
        reply(
            self.request(Method::PATCH, &["agents", &id.to_string()])
                .json(patch),
        )
        .await
    }

    /// A code for the browser extension to pair with.
    pub async fn pair_code(&self) -> Result<PairCode> {
        reply(self.request(Method::POST, &["pair", "codes"])).await
    }

    pub async fn pairings(&self) -> Result<Vec<Pairing>> {
        reply(self.request(Method::GET, &["pairings"])).await
    }

    pub async fn unpair(&self, id: PairingId) -> Result<Pairing> {
        reply(self.request(Method::DELETE, &["pairings", &id.to_string()])).await
    }

    /// Deletes the task for good, with its comments and its files.
    pub async fn delete_task(&self, id: TaskId) -> Result<()> {
        let response = self
            .request(Method::DELETE, &["tasks", &id.to_string()])
            .send()
            .await?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(failure(response).await)
        }
    }

    pub async fn forget_agent(&self, id: AgentId) -> Result<()> {
        let response = self
            .request(Method::DELETE, &["agents", &id.to_string()])
            .send()
            .await?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(failure(response).await)
        }
    }

    pub async fn agent_stop(&self, id: AgentId, req: &StopRequest) -> Result<StopOutcome> {
        reply(
            self.request(Method::POST, &["agents", &id.to_string(), "stop"])
                .json(req),
        )
        .await
    }

    pub async fn agent_wake(&self, id: AgentId) -> Result<Wake> {
        reply(self.request(Method::GET, &["agents", &id.to_string(), "wake"])).await
    }

    /// The agent's news, which this call hands over.
    pub async fn agent_news(&self, id: AgentId) -> Result<Vec<News>> {
        reply(self.request(Method::POST, &["agents", &id.to_string(), "news"])).await
    }

    /// The news of an agent in the middle of a turn, which this call hands over; none for
    /// an agent between turns.
    pub async fn agent_news_in_turn(&self, id: AgentId) -> Result<Vec<News>> {
        reply(self.request(
            Method::POST,
            &["agents", &id.to_string(), "news", "in-turn"],
        ))
        .await
    }

    pub async fn agent_prompt(&self, id: AgentId) -> Result<AgentView> {
        reply(self.request(Method::POST, &["agents", &id.to_string(), "prompt"])).await
    }

    pub async fn agent_turn(&self, id: AgentId, req: &TurnRequest) -> Result<AgentView> {
        reply(
            self.request(Method::POST, &["agents", &id.to_string(), "turn"])
                .json(req),
        )
        .await
    }

    pub async fn agent_cut(&self, id: AgentId, req: &CutRequest) -> Result<AgentView> {
        reply(
            self.request(Method::POST, &["agents", &id.to_string(), "cut"])
                .json(req),
        )
        .await
    }

    pub async fn agent_end(&self, id: AgentId) -> Result<AgentView> {
        reply(self.request(Method::POST, &["agents", &id.to_string(), "end"])).await
    }

    fn request(&self, method: Method, path: &[&str]) -> RequestBuilder {
        self.http
            .request(method, self.url(path))
            .bearer_auth(&self.token)
    }

    fn url(&self, path: &[&str]) -> Url {
        let mut url = self.base.clone();
        // Each segment is percent-encoded: names may hold spaces ("Paul 2").
        url.path_segments_mut()
            .expect("an http URL has a path")
            .pop_if_empty()
            .extend(path);
        url
    }
}

fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        // A proxy from the environment would see the token, and cannot reach
        // the user's loopback anyway.
        .no_proxy()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()?)
}

/// The URL of the server running for `data`: the one at the port in the data dir's
/// discovery file, answering as the process that wrote it. Another Tasket, serving
/// another data dir, may answer on a port too.
pub(crate) async fn running(http: &reqwest::Client, data: &DataDir) -> Option<Url> {
    let info: ServerInfo = serde_json::from_slice(&std::fs::read(data.server_info()).ok()?).ok()?;
    let base = Url::parse(&format!("http://127.0.0.1:{}/", info.port)).ok()?;
    let response = http.get(base.join("health").ok()?).send().await.ok()?;
    if response.status() != StatusCode::OK {
        return None;
    }
    let health: Health = response.json().await.ok()?;
    (health.name == "tasket" && health.pid == info.pid).then_some(base)
}

async fn reply<T: DeserializeOwned>(request: RequestBuilder) -> Result<T> {
    let response = request.send().await?;
    if response.status().is_success() {
        Ok(response.json().await?)
    } else {
        Err(failure(response).await)
    }
}

async fn failure(response: reqwest::Response) -> ClientError {
    let status = response.status();
    let bytes = match response.bytes().await {
        Ok(bytes) => bytes,
        Err(err) => return err.into(),
    };
    match serde_json::from_slice::<ApiError>(&bytes) {
        Ok(err) => ClientError::Api {
            status: status.as_u16(),
            code: err.code,
            message: err.error,
        },
        Err(_) => ClientError::Api {
            status: status.as_u16(),
            code: "http".into(),
            message: format!("{status}: {}", String::from_utf8_lossy(&bytes).trim()),
        },
    }
}

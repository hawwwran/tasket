//! Request and response bodies of the REST API.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    AgentId, AppCapture, AppId, AppInfo, Attachment, AttachmentId, AutoTake, Client, CommentId,
    Context, Millis, News, Pick, Point, SessionSource, Source, TaskBrief, TaskDetail, TaskId,
    TaskStatus, UnknownValue,
};

/// Reply of `POST /pair/codes`: what the user types into the extension's options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairCode {
    /// Eight digits in two groups of four.
    pub code: String,
    pub port: u16,
    /// Seconds the code stays valid.
    pub expires_in: u64,
}

/// Body of `POST /pair`, sent by the extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PairRequest {
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PairReply {
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Health {
    pub name: String,
    pub version: String,
    /// Matched against `server.json`, so a client knows the server is its data dir's.
    pub pid: u32,
}

/// The most days `Settings::autodelete_days` takes: ten years.
pub const MAX_AUTODELETE_DAYS: u32 = 3650;

/// The server's settings (`GET, PATCH /settings`), which only the user reads and changes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// A task is deleted for good, with its comments and files, this many days after it
    /// was done or cancelled. 0, the default, deletes none.
    #[serde(default)]
    pub autodelete_days: u32,
}

/// Body of `PATCH /settings`: what is left out stays as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autodelete_days: Option<u32>,
}

/// Answer of `POST /app/focus` (plan section 10, One instance).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppFocus {
    /// An app follows the event stream and was asked to bring its window forward.
    pub running: bool,
}

/// `server.json` in the data dir: how clients find the running server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub port: u16,
    pub pid: u32,
    pub version: String,
}

/// A running server's file in the servers folder (`paths::ServersFolder`), through which
/// the tasket-probe crate finds every server, whichever data dir it serves. It holds no
/// token: a client reads that from the data dir. The crate, licensed apart, keeps a copy
/// of this type; both test against `crates/tasket-probe/src/server-entry.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerEntry {
    /// Absolute, with no symlink in it.
    pub data_dir: PathBuf,
    pub port: u16,
    pub pid: u32,
    pub version: String,
    /// [`PROBE_CALLS`] of the server that wrote it.
    pub probe: u32,
}

/// The calls the server answers for tasket-probe (`/apps`), counted up when they change so
/// that the crate skips a server that does not know them. Not the version: a dev build
/// carries the version of the release before it.
pub const PROBE_CALLS: u32 = 1;

/// The longest `GET /apps/{id}/requests` waits for a request before it answers that there
/// is none. The crate waits longer for the answer, so the server sees the app still there.
pub const APP_WAIT_SECS: u64 = 25;

/// An app with tasket-probe built in, while it waits for Tasket's requests (`GET /apps`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedApp {
    pub id: AppId,
    pub app: AppInfo,
}

/// Reply of `GET /apps/{id}/requests`: what Tasket asks of the app, after a wait of up to
/// [`APP_WAIT_SECS`] when nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRequests {
    /// Start picking a widget.
    pub pick: bool,
}

/// Body of `POST /apps/{id}/captures`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewCapture {
    pub capture: AppCapture,
    /// Uploaded first, such as the screenshot cut to the widget, and not taken yet.
    #[serde(default)]
    pub attachments: Vec<AttachmentId>,
}

/// What the user picked in an app, as the desktop app's event stream brings it in
/// `picked`: the new task the user files takes the capture and the uploads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppPick {
    pub capture: AppCapture,
    pub attachments: Vec<Attachment>,
}

/// Body of every error answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ApiError {
    pub code: String,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(optional_fields))]
pub struct NewTask {
    /// The first line of the body when left out.
    #[serde(default)]
    pub title: Option<String>,
    pub body: String,
    #[serde(default)]
    pub done_when: Option<String>,
    /// An agent's name; nobody when left out.
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    pub source: Source,
    #[serde(default)]
    pub context: Option<Context>,
    /// Uploads the task takes; none may be on another task.
    #[serde(default)]
    #[cfg_attr(test, ts(optional = nullable))]
    pub attachments: Vec<AttachmentId>,
    /// The agent filing it; the user when left out.
    #[serde(default)]
    pub by: Option<AgentId>,
    /// A question of its own from the agent in `by`, with the question as the body. It
    /// waits for the user's answer from the start and is never queued.
    #[serde(default)]
    pub question: bool,
    /// What a question asks the user to decide, each point with its options.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub points: Vec<Point>,
    /// The page a question is about, with `element`.
    #[serde(default)]
    pub page: Option<String>,
    /// A CSS selector on that page, or a source location.
    #[serde(default)]
    pub element: Option<String>,
}

/// Fields left out stay as they are. For `done_when`, `assignee` and `project` an
/// empty string clears the field.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_when: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<TaskStatus>,
    /// An agent's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

/// Where a task moves in the queue order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Front,
    Back,
    Before(TaskId),
    After(TaskId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(optional_fields))]
pub struct NewComment {
    pub body: String,
    /// The agent commenting; the user when left out.
    #[serde(default)]
    pub by: Option<AgentId>,
    /// Puts the task on hold until the user answers.
    #[serde(default)]
    pub question: bool,
    /// Records the user's answer and puts the task back in the queue.
    #[serde(default)]
    pub answer: bool,
    /// The comment of the same task this one answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<CommentId>,
    /// The page a question is about, with `element`; the task's own page when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// A CSS selector on that page, or a source location.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    /// Uploads the comment takes. With any, the body may be empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub attachments: Vec<AttachmentId>,
    /// What a question asks the user to decide, each point with its options.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub points: Vec<Point>,
    /// The user's picks on the points of the question this answers. The server writes
    /// them out as the answer's words, before `body`; with any, the body may be empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub picks: Vec<Pick>,
    /// The question the picks were made on: the comment that asks it, none for a
    /// question of its own. Picks made on another question than the one the task waits
    /// on now are refused, as their places would name its options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picks_on: Option<CommentId>,
}

/// Body of `POST /tasks/{id}/complete`. The summary is filed as a comment marked `done`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Complete {
    pub summary: String,
    #[serde(default)]
    pub by: Option<AgentId>,
    /// Uploads that comment takes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentId>,
}

/// Query of `POST /attachments`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadQuery {
    /// The file's name, for showing; its extension may name the stored file's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Body of `POST /projects`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct NewProject {
    pub name: String,
    #[serde(default)]
    #[cfg_attr(test, ts(optional = nullable))]
    pub urls: Vec<String>,
}

/// Body of `PATCH /projects/{name}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProjectPatch {
    /// Replaces its URL prefixes. A prefix another project has moves to this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub urls: Option<Vec<String>>,
    /// Maps this page here, besides `urls`: the prefix that gave the page its project
    /// before this patch moves to this one, or the page's origin does when none did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

/// Query of `GET /projects`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectQuery {
    /// Only the project this page belongs to: the one with the longest URL prefix of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Query of `GET /tasks`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskQuery {
    /// Comma-separated statuses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Only the tasks filed from this page. Its query does not count, nor its fragment
    /// unless that is a hash router's route (`#/orders`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Only queued, in-progress and blocked tasks.
    #[serde(default)]
    pub open: bool,
    /// Ordered by when they closed, the latest first, in place of queue order, and only
    /// this many: with `status` naming the closed ones, the last to close, which pile up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<u32>,
}

impl TaskQuery {
    pub fn statuses(&self) -> Result<Vec<TaskStatus>, UnknownValue> {
        match &self.status {
            None => Ok(Vec::new()),
            Some(list) => list
                .split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(str::parse)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextRequest {
    pub agent: AgentId,
    /// The user asked for a task, so a paused queue does not stop it.
    #[serde(default)]
    pub user_asked: bool,
    /// Claim this task rather than the next in the queue.
    #[serde(default)]
    pub task: Option<TaskId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Claim {
    Claimed {
        task: Box<TaskDetail>,
    },
    /// Nothing the agent may take.
    Empty,
    Paused,
    /// The agent still holds a task in progress: only from a server of 0.2.0 or older, which
    /// let an agent hold one task at a time.
    Holding {
        task: TaskBrief,
    },
}

/// Query of `GET /agents`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentQuery {
    /// Also agents whose session ended.
    #[serde(default)]
    pub ended: bool,
}

/// A Claude Code process, which keeps its pid while its session id changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProcessRef {
    pub pid: u32,
    /// Start time as the OS reports it; with the pid it names one process.
    pub start: i64,
}

impl ProcessRef {
    /// Format of the `procs` query parameter: `pid:start,pid:start`.
    pub fn join(procs: &[ProcessRef]) -> String {
        procs
            .iter()
            .map(|proc_ref| format!("{}:{}", proc_ref.pid, proc_ref.start))
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn split(list: &str) -> Option<Vec<ProcessRef>> {
        list.split(',')
            .filter(|part| !part.is_empty())
            .map(|part| {
                let (pid, start) = part.split_once(':')?;
                Some(ProcessRef {
                    pid: pid.parse().ok()?,
                    start: start.parse().ok()?,
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterAgent {
    pub client: Client,
    pub session_key: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    /// Set by the SessionStart hook.
    #[serde(default)]
    pub source: Option<SessionSource>,
    /// The Claude Code process the session runs in.
    #[serde(default)]
    pub process: Option<ProcessRef>,
}

/// Query of `GET /agents/by-process`: the agent of a Claude Code process's current
/// session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessQuery {
    pub client: Client,
    /// The session id the caller was spawned with; used until the process is known.
    pub spawn: String,
    /// Candidate processes, nearest first, in `ProcessRef::join` format.
    #[serde(default)]
    pub procs: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_take: Option<AutoTake>,
}

/// Body of `POST /agents/{id}/stop`, sent when the agent's turn ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopRequest {
    /// The turn ended with a question to the user.
    #[serde(default)]
    pub question: bool,
}

/// Body of `POST /agents/{id}/turn`, sent when a turn of the agent begins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnRequest {
    /// When it began, by the sender's clock.
    pub at: Millis,
}

/// Body of `POST /agents/{id}/cut`, sent when the agent's turn ended with no Stop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CutRequest {
    /// A person stopped the turn, as with Esc. Not when a request failed, a permission
    /// was denied, the user went back to an earlier prompt, or a program cut the turn.
    #[serde(default)]
    pub stopped_by_user: bool,
    /// When the turn ended, by the sender's clock. A cut from before the agent's last
    /// turn began is dropped: Claude Code does not wait for the hook that sends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Millis>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StopOutcome {
    /// The task handed over for the next turn.
    pub task: Option<TaskDetail>,
    /// The user's comments handed over with it, or without one.
    #[serde(default)]
    pub news: Vec<News>,
}

/// What `GET /agents/{id}/wake` answers `tasket watch`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wake {
    /// The task to wake the idle agent for, left queued for its `next`.
    pub task: Option<TaskBrief>,
    /// The news that waits for an agent between turns, left for its `next` to hand over.
    #[serde(default)]
    pub news: Vec<News>,
}

/// Query of `GET /inbox`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxQuery {
    /// Only the questions about elements of this page, and none of the unseen tasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_probe_reads_the_server_entry_as_the_server_writes_it() {
        let entry = ServerEntry {
            data_dir: "/home/user/.local/share/tasket".into(),
            port: 7787,
            pid: 4242,
            version: "0.5.0".into(),
            probe: PROBE_CALLS,
        };
        let sample: serde_json::Value =
            serde_json::from_str(include_str!("../../tasket-probe/src/server-entry.json")).unwrap();
        assert_eq!(serde_json::to_value(&entry).unwrap(), sample);
    }

    #[test]
    fn process_list_round_trips() {
        let procs = [
            ProcessRef {
                pid: 12,
                start: 345,
            },
            ProcessRef { pid: 6, start: 7 },
        ];
        assert_eq!(ProcessRef::split(&ProcessRef::join(&procs)).unwrap(), procs);
        assert_eq!(ProcessRef::split("").unwrap(), []);
        assert!(ProcessRef::split("12").is_none());
    }

    #[test]
    fn place_json() {
        assert_eq!(serde_json::to_string(&Place::Front).unwrap(), "\"front\"");
        assert_eq!(
            serde_json::to_string(&Place::Before(3)).unwrap(),
            "{\"before\":3}"
        );
    }

    #[test]
    fn statuses_parse() {
        let query = TaskQuery {
            status: Some("queued,blocked".into()),
            ..TaskQuery::default()
        };
        assert_eq!(
            query.statuses().unwrap(),
            [TaskStatus::Queued, TaskStatus::Blocked]
        );
    }
}

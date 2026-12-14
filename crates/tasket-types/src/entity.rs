use serde::{Deserialize, Serialize};

use crate::{
    AgentId, AttachmentId, AutoTake, Client, CommentId, CommentKind, Context, Millis, PairingId,
    Point, Source, TaskId, TaskKind, TaskStatus, Turn, USER_NAME,
};

/// Who wrote a task or comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Author {
    User,
    Agent {
        /// `None` once the agent is forgotten.
        id: Option<AgentId>,
        /// Its name when it wrote.
        name: String,
    },
}

impl Author {
    pub fn is_user(&self) -> bool {
        matches!(self, Self::User)
    }

    pub fn name(&self) -> &str {
        match self {
            Self::User => USER_NAME,
            Self::Agent { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Task {
    pub id: TaskId,
    pub title: String,
    /// The user's words, in Markdown.
    pub body: String,
    /// Optional acceptance check.
    pub done_when: Option<String>,
    pub status: TaskStatus,
    pub assignee: Option<AgentId>,
    pub assignee_name: Option<String>,
    /// The project the task belongs to: the name of its git root's directory.
    pub project: Option<String>,
    /// Queue order: lower comes first.
    pub position: f64,
    pub created_by: Author,
    pub source: Source,
    /// What the browser extension or tasket-probe captured with the task.
    pub context: Option<Context>,
    /// The agent's one-line summary when it completed the task. The user's comment on the
    /// done task reopens it and keeps the summary, as the earlier result: see `reopened`.
    pub result: Option<String>,
    pub created_at: Millis,
    pub claimed_at: Option<Millis>,
    /// When it was done or cancelled. A reopened task keeps the time it was done last.
    pub finished_at: Option<Millis>,
    pub updated_at: Millis,
    // The fields below default, so that events stored before they came still replay.
    #[serde(default)]
    pub kind: TaskKind,
    /// Where a question of its own points, when it is about an element.
    #[serde(default)]
    pub anchor: Option<Anchor>,
    /// Agents' comments the user has not seen yet.
    #[serde(default)]
    pub new_comments: u32,
    /// What a question of its own asks the user to decide, when it lists that.
    #[serde(default)]
    pub points: Vec<Point>,
}

impl Task {
    /// Open again after it was done, through the user's comment (plan section 7): its
    /// finish time and result are the earlier ones until it is done again. Reopen in the
    /// app starts it over instead, without either.
    pub fn reopened(&self) -> bool {
        self.status.is_open() && self.finished_at.is_some()
    }

    pub fn brief(&self) -> TaskBrief {
        TaskBrief {
            id: self.id,
            title: self.title.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TaskBrief {
    pub id: TaskId,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Comment {
    /// Shown as `c31`.
    pub id: CommentId,
    pub task: TaskId,
    pub author: Author,
    pub body: String,
    pub kind: CommentKind,
    pub created_at: Millis,
    /// The earlier comment of the same task that this one answers.
    #[serde(default)]
    pub reply_to: Option<CommentId>,
    /// The element a question is about, when not the task's own.
    #[serde(default)]
    pub anchor: Option<Anchor>,
    /// The summary its author completed the task with. Its kind is `note`, so that a
    /// client from before summaries were comments reads it as one.
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// What a question asks the user to decide, when it lists that.
    #[serde(default)]
    pub points: Vec<Point>,
}

/// An element of a page that a question is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Anchor {
    /// The page's URL.
    pub page: String,
    /// A CSS selector, or a source location such as `src/orders/SaveButton.tsx:12`. None
    /// when it is about the page as a whole.
    pub element: Option<String>,
}

/// A question that waits for the user's answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Question {
    pub task: Task,
    /// The task's last question, or the body of a question of its own.
    pub text: String,
    /// The comment that asks it; none for a question of its own.
    pub comment: Option<CommentId>,
    /// What it asks the user to decide, when it lists that.
    #[serde(default)]
    pub points: Vec<Point>,
    pub asked_at: Millis,
    /// The element it is about: the one the question names, else the one its task was
    /// filed on.
    pub anchor: Option<Anchor>,
}

/// What waits for the user (`GET /inbox`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Inbox {
    /// The open questions, the newest first.
    pub questions: Vec<Question>,
    /// The other tasks with comments the user has not seen, the newest comment first.
    pub unseen: Vec<Task>,
}

/// The user's comment that its task's agent has not been handed yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct News {
    pub task: TaskBrief,
    /// The task is a question of the agent's own, and the comment its answer.
    pub answers_question: bool,
    pub comment: Comment,
}

/// A task with its discussion, oldest comment first, and what is attached to the task
/// itself. Each comment carries its own attachments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TaskDetail {
    pub task: Task,
    pub comments: Vec<Comment>,
    /// The task's own images that an agent can be shown inside a tool's answer
    /// (`Attachment::inline`), and nothing else: a bridge from before other files could be
    /// attached reads every entry's type as an image's and sends them all to its agent.
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// The rest of the task's own attachments: files that are no images, and images too
    /// large to show an agent inline.
    #[serde(default)]
    pub files: Vec<Attachment>,
}

/// A file on a task or on one of its comments, such as the screenshot of the element the
/// user picked. It is uploaded before what takes it, so it is in place when an agent reads
/// the task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Attachment {
    pub id: AttachmentId,
    /// None until a task or a comment of it takes it.
    pub task: Option<TaskId>,
    /// The comment that took it; none for the task's own.
    #[serde(default)]
    pub comment: Option<CommentId>,
    /// The file's name as its sender gave it, for showing.
    #[serde(default)]
    pub name: Option<String>,
    /// An image's type, as its bytes say (`Attachment::image`). For any other file the type
    /// its sender gave, which is only shown.
    pub mime: String,
    /// In bytes.
    pub size: i64,
    /// An image's size in pixels. None for any other file, and for an image stored before
    /// the sizes were kept, which was within the limits then in force.
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    pub created_at: Millis,
}

/// A project agents work in, by the name tasks and agents carry, with the pages that
/// belong to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Project {
    pub name: String,
    /// URL prefixes, an origin with maybe a path, of its pages; the browser extension
    /// files a task from one of them for this project's agents.
    pub urls: Vec<String>,
    pub created_at: Millis,
}

/// A browser extension the user paired: the server answers requests from its origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pairing {
    pub id: PairingId,
    /// `chrome-extension://<id>` or `moz-extension://<id>`.
    pub origin: String,
    pub paired_at: Millis,
}

/// One agent session: a Claude Code session or a Codex thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Agent {
    pub id: AgentId,
    pub name: String,
    pub client: Client,
    /// The client's session id; unique per client.
    pub session_key: String,
    pub cwd: Option<String>,
    /// The project the agent works in: the name of its git root's directory.
    pub project: Option<String>,
    /// One line on what the agent works on.
    pub note: Option<String>,
    pub auto_take: AutoTake,
    pub paused: bool,
    pub turn: Turn,
    pub last_seen: Millis,
    pub created_at: Millis,
    /// Set when its session ended; cleared when the session comes back.
    pub ended_at: Option<Millis>,
}

impl Agent {
    /// "Paul (working on shop-web)".
    pub fn label(&self) -> String {
        match &self.note {
            Some(note) => format!("{} ({note})", self.name),
            None => self.name.clone(),
        }
    }
}

/// An agent with what its status line shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AgentView {
    #[serde(flatten)]
    pub agent: Agent,
    /// Tasks waiting in its own queue.
    pub queued: u32,
    /// Its tasks with a question for the user.
    pub questions: u32,
    /// The task it works on.
    pub current: Option<TaskBrief>,
}

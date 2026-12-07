//! Tool parameters. Their doc comments become the schema descriptions the agent reads.

use schemars::JsonSchema;
use serde::Deserialize;
use tasket_types::{TaskId, TaskStatus};

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct NoteParams {
    /// One line on what you work on, such as "checkout form validation".
    pub note: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct NextParams {
    /// The user asked you for a task: take one even though your queue is paused.
    #[serde(default)]
    pub user_asked: bool,
    /// Take this task rather than the next one in your queue, such as when the user
    /// says "do #17".
    #[serde(default)]
    pub task: Option<TaskId>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct TasksParams {
    /// Whose tasks: "mine" (the default, also "me"), "project" for your project's,
    /// "all", or an agent's name.
    #[serde(default)]
    pub whose: Option<String>,
    /// Comma-separated statuses: queued, in_progress, blocked, done, cancelled. The
    /// open ones (queued, in_progress, blocked) when left out.
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct TaskParams {
    /// The task's number, as in #14.
    pub task: TaskId,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct CreateParams {
    /// What to do, in Markdown. The first line is the title unless one is given.
    pub body: String,
    #[serde(default)]
    pub title: Option<String>,
    /// How to tell the task is done.
    #[serde(default)]
    pub done_when: Option<String>,
    /// The agent to do it, by name; "me" for yourself.
    #[serde(default)]
    pub to: Option<String>,
    /// For any agent working in this project, when no agent is named.
    #[serde(default)]
    pub project: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct UpdateParams {
    /// The task's number.
    pub task: TaskId,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    /// An empty string clears it.
    #[serde(default)]
    pub done_when: Option<String>,
    /// queued, done or cancelled. A task goes on hold through `comment` with
    /// question: true, and in progress through `next`.
    #[serde(default)]
    pub status: Option<TaskStatus>,
    /// The agent to do it, by name; an empty string unassigns it.
    #[serde(default)]
    pub assignee: Option<String>,
    /// Where it goes in the queue: "front", "back", "before:<task>" or "after:<task>".
    #[serde(default)]
    pub position: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct CommentParams {
    /// The task's number.
    pub task: TaskId,
    pub body: String,
    /// A question for the user: the task waits until the user answers, then comes
    /// back to you first. Call `next` right after asking.
    #[serde(default)]
    pub question: bool,
    /// The user answered your question in the conversation: this records the answer
    /// and puts the task back in your queue.
    #[serde(default)]
    pub answer: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct CompleteParams {
    /// The task's number.
    pub task: TaskId,
    /// One line on what you did.
    pub summary: String,
}

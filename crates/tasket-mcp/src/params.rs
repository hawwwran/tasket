//! Tool parameters. Their doc comments become the schema descriptions the agent reads.

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};
use tasket_types::{CommentId, TaskId, TaskStatus};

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
    /// Take this queued task rather than the next one in your queue: your choice among
    /// the tasks queued for you, such as one that does not collide with a task you hold,
    /// or the one the user names ("do #17"), which may also be in your project's pool.
    /// A paused queue gives it only when the user asked for it.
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
    /// A question for the user that belongs to no task, with the question as the body.
    /// The answer reaches you as news; you neither take nor complete it.
    #[serde(default)]
    pub question: bool,
    /// The URL of the page a question is about, where the user then finds it.
    #[serde(default)]
    pub page: Option<String>,
    /// The element on that page: a CSS selector, or a source location such as
    /// "src/orders/SaveButton.tsx:12".
    #[serde(default)]
    pub element: Option<String>,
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
    /// May be left out when files are attached.
    #[serde(default)]
    pub body: String,
    /// Files to show the user with the comment, such as a screenshot or a log: absolute
    /// paths. An image is a PNG, JPEG or WebP of at most 2000 px on a side and 3 MiB; any
    /// other file has at most 10 MiB. Hidden files are not attached, nor files in hidden
    /// folders outside your working directory.
    #[serde(default)]
    pub attachments: Vec<String>,
    /// A question for the user: the task waits until the user answers, then comes
    /// back to you first. Call `next` right after asking.
    #[serde(default)]
    pub question: bool,
    /// The user answered your question in the conversation: this records the answer
    /// and puts the task back in your queue.
    #[serde(default)]
    pub answer: bool,
    /// The comment of this task you answer, as in "c31".
    #[serde(default, deserialize_with = "comment_id")]
    #[schemars(with = "Option<String>")]
    pub reply_to: Option<CommentId>,
    /// The URL of the page a question is about, when not the page the task was filed
    /// from.
    #[serde(default)]
    pub page: Option<String>,
    /// The element a question is about, when not the one the task was filed on: a CSS
    /// selector, or a source location such as "src/orders/SaveButton.tsx:12".
    #[serde(default)]
    pub element: Option<String>,
}

/// "c31", "31" or 31.
fn comment_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<CommentId>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Given {
        Number(CommentId),
        Text(String),
    }
    match Option::<Given>::deserialize(deserializer)? {
        None => Ok(None),
        Some(Given::Number(id)) => Ok(Some(id)),
        Some(Given::Text(text)) => parse_comment_id(&text)
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom(format!("{text:?} is no comment id; c31 is"))),
    }
}

/// A comment's id as it is shown, `c31`, or bare.
pub fn parse_comment_id(text: &str) -> Option<CommentId> {
    let text = text.trim();
    text.strip_prefix(['c', 'C']).unwrap_or(text).parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_is_named_as_it_is_shown() {
        let params = |reply_to: &str| {
            let json = format!(r#"{{"task": 14, "body": "ok", "reply_to": {reply_to}}}"#);
            serde_json::from_str::<CommentParams>(&json).map(|params| params.reply_to)
        };
        assert_eq!(params(r#""c31""#).unwrap(), Some(31));
        assert_eq!(params(r#""31""#).unwrap(), Some(31));
        assert_eq!(params("31").unwrap(), Some(31));
        assert_eq!(params("null").unwrap(), None);
        assert!(params(r#""the last one""#).is_err());
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct CompleteParams {
    /// The task's number.
    pub task: TaskId,
    /// One line on what you did.
    pub summary: String,
    /// Files that show the result, such as a screenshot: absolute paths, as for `comment`.
    #[serde(default)]
    pub attachments: Vec<String>,
}

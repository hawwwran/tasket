//! Desktop notifications (plan section 10): an agent's question and a task an agent
//! finished, so the user sees them with the app's window closed. The routes that take
//! those requests send them, as only the request says whether an agent or the user acted.

use std::sync::atomic::{AtomicBool, Ordering};

use notify_rust::Notification;
use tasket_types::{CommentKind, Task, TaskDetail};

use crate::AppState;

/// Characters of an agent's words a notification shows.
const BODY_CHARS: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Note {
    summary: String,
    /// Plain text; `show` escapes it, as notification servers read markup there.
    body: String,
}

/// The question just asked on the task: the last comment of its discussion.
pub(crate) fn question(state: &AppState, detail: &TaskDetail) {
    if let Some(note) = question_note(detail) {
        send(state, note);
    }
}

/// The question of its own an agent has just asked.
pub(crate) fn asked(state: &AppState, question: &Task) {
    send(
        state,
        Note {
            summary: format!("{} asks", question.created_by.name()),
            body: clip(&question.body),
        },
    );
}

/// The task an agent has just completed.
pub(crate) fn finished(state: &AppState, task: &Task) {
    send(state, finished_note(task));
}

fn question_note(detail: &TaskDetail) -> Option<Note> {
    let asked = detail
        .comments
        .last()
        .filter(|comment| comment.kind == CommentKind::Question)?;
    Some(Note {
        summary: format!(
            "{} asks about #{}: {}",
            asked.author.name(),
            detail.task.id,
            detail.task.title
        ),
        body: clip(&asked.body),
    })
}

fn finished_note(task: &Task) -> Note {
    Note {
        summary: format!(
            "{} finished #{}: {}",
            task.assignee_name.as_deref().unwrap_or("An agent"),
            task.id,
            task.title
        ),
        body: clip(task.result.as_deref().unwrap_or_default()),
    }
}

fn send(state: &AppState, note: Note) {
    if !state.notifications {
        return;
    }
    // Once: a server with no desktop session would say it at every note.
    static WARNED: AtomicBool = AtomicBool::new(false);
    tokio::spawn(async move {
        if let Err(err) = show(note).await
            && !WARNED.swap(true, Ordering::Relaxed)
        {
            tracing::warn!("desktop notifications are off: {err}");
        }
    });
}

fn clip(text: &str) -> String {
    let text = text.trim();
    match text.char_indices().nth(BODY_CHARS) {
        Some((at, _)) => format!("{}...", &text[..at]),
        None => text.to_owned(),
    }
}

/// The body as plain text in the markup notification servers may read.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

async fn show(note: Note) -> Result<(), notify_rust::error::Error> {
    let mut notification = Notification::new();
    notification
        .appname("Tasket")
        .summary(&note.summary)
        .body(&escaped(&note.body))
        .icon(tasket_types::APP_ID);
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        notification.hint(notify_rust::Hint::DesktopEntry(tasket_types::APP_ID.into()));
        notification.show_async().await.map(drop)
    }
    // Written for Phase 6, which tests macOS and Windows.
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        tokio::task::spawn_blocking(move || notification.show().map(drop))
            .await
            .unwrap_or_else(|err| {
                tracing::warn!("the notification thread failed: {err}");
                Ok(())
            })
    }
}

#[cfg(test)]
mod tests {
    use tasket_types::{Author, Comment, Source, TaskStatus};

    use super::*;

    fn task(status: TaskStatus, result: Option<&str>) -> Task {
        Task {
            points: Vec::new(),
            id: 14,
            title: "Remove the ... in the button".into(),
            body: String::new(),
            done_when: None,
            status,
            assignee: Some(3),
            assignee_name: Some("Paul".into()),
            project: None,
            position: 1.0,
            created_by: Author::User,
            source: Source::Browser,
            context: None,
            result: result.map(Into::into),
            created_at: 1,
            claimed_at: Some(2),
            finished_at: None,
            updated_at: 5,
            kind: tasket_types::TaskKind::Task,
            anchor: None,
            new_comments: 0,
        }
    }

    fn comment(author: Author, body: &str, kind: CommentKind) -> Comment {
        Comment {
            points: Vec::new(),
            id: 1,
            task: 14,
            author,
            body: body.into(),
            kind,
            created_at: 4,
            reply_to: None,
            anchor: None,
            done: false,
            attachments: Vec::new(),
        }
    }

    #[test]
    fn a_finished_task_names_the_agent_and_its_summary() {
        assert_eq!(
            finished_note(&task(TaskStatus::Done, Some("Removed the dots"))),
            Note {
                summary: "Paul finished #14: Remove the ... in the button".into(),
                body: "Removed the dots".into(),
            }
        );
    }

    #[test]
    fn a_question_names_the_asker_and_task() {
        let paul = Author::Agent {
            id: Some(3),
            name: "Paul".into(),
        };
        let mut detail = TaskDetail {
            task: task(TaskStatus::Blocked, None),
            comments: vec![comment(paul, " Which button?\n", CommentKind::Question)],
            attachments: Vec::new(),
            files: Vec::new(),
        };
        let note = question_note(&detail).unwrap();
        assert_eq!(
            note.summary,
            "Paul asks about #14: Remove the ... in the button"
        );
        assert_eq!(note.body, "Which button?");
        detail
            .comments
            .push(comment(Author::User, "The Save one", CommentKind::Answer));
        assert_eq!(question_note(&detail), None);
    }

    #[test]
    fn an_agents_words_stay_text() {
        assert_eq!(
            escaped("<a href=\"x\">click</a> & go"),
            "&lt;a href=\"x\"&gt;click&lt;/a&gt; &amp; go"
        );
        assert_eq!(clip(&"x".repeat(400)).chars().count(), 303);
    }
}

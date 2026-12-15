//! The user's commands: queue, read and steer tasks and agents from a terminal.

use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use clap::Args;
use tasket_client::Client;
use tasket_types::{
    AgentPatch, AgentQuery, AgentView, AppCapture, Attachment, AttachmentId, AutoTake, CommentKind,
    InboxQuery, MAX_FILE, MAX_TASK_ATTACHMENTS, MORE_SHOWN, Millis, NewComment, NewTask, PairingId,
    ProjectQuery, Source, Task, TaskId, TaskKind, TaskQuery, TaskStatus, Turn, UNKNOWN_TYPE,
    points,
};

use crate::output::{self, say};
use crate::project::project_of;

#[derive(Args)]
pub(crate) struct Add {
    text: Vec<String>,
    /// The agent to do it, by name.
    #[arg(long)]
    to: Option<String>,
    /// For any agent working in this project; `.` is the current directory's.
    #[arg(long)]
    project: Option<String>,
    /// The title; the first line of the text when left out.
    #[arg(long)]
    title: Option<String>,
    /// How the agent can tell the task is done.
    #[arg(long)]
    done_when: Option<String>,
    /// Attach a file, such as a screenshot or a log. Give it once per file. An agent is
    /// shown a PNG, JPEG or WebP image of up to 2000 px a side and 3 MiB; any other file
    /// it opens itself.
    #[arg(long, value_name = "FILE")]
    attach: Vec<PathBuf>,
}

#[derive(Args)]
pub(crate) struct Ls {
    /// Also done and cancelled tasks.
    #[arg(long, conflicts_with = "status")]
    all: bool,
    /// Only these statuses, comma-separated: queued, in_progress, blocked, done, cancelled.
    #[arg(long)]
    status: Option<String>,
    /// Only the tasks of this agent.
    #[arg(long)]
    to: Option<String>,
    /// Only this project's tasks; `.` is the current directory's.
    #[arg(long)]
    project: Option<String>,
}

pub(crate) async fn add(client: &Client, add: Add) -> anyhow::Result<()> {
    let body = if add.text.is_empty() {
        let mut stdin = std::io::stdin();
        if stdin.is_terminal() {
            bail!("give the task as text, or pipe it in");
        }
        let mut body = String::new();
        stdin
            .read_to_string(&mut body)
            .context("reading the task")?;
        body
    } else {
        add.text.join(" ")
    };
    let attachments = attach(client, &add.attach).await?;
    let task = client
        .create_task(&NewTask {
            points: Vec::new(),
            title: add.title,
            body,
            done_when: add.done_when,
            assignee: add.to,
            project: add.project.map(resolve_project).transpose()?,
            source: Source::Cli,
            context: None,
            attachments,
            by: None,
            question: false,
            page: None,
            element: None,
        })
        .await?;
    let whose = match (&task.assignee_name, &task.project) {
        (Some(agent), _) => format!("for {agent}"),
        (None, Some(project)) => format!("for {project}"),
        (None, None) => "unassigned".into(),
    };
    say!("#{} queued {whose}: {}", task.id, task.title);
    Ok(())
}

/// Uploads the files of `--attach` for a task or a comment to take.
async fn attach(client: &Client, paths: &[PathBuf]) -> anyhow::Result<Vec<AttachmentId>> {
    // Sizes first, so nothing is uploaded when one of them cannot go, and a mistaken video
    // is not loaded whole.
    let mut total = 0;
    for path in paths {
        let size = std::fs::metadata(path)
            .with_context(|| format!("reading {}", path.display()))?
            .len();
        if size > MAX_FILE as u64 {
            bail!(
                "{} is over the {} MiB an attachment may have",
                path.display(),
                MAX_FILE >> 20
            );
        }
        total += size;
    }
    if total > MAX_TASK_ATTACHMENTS as u64 {
        bail!(
            "a task's attachments take at most {} MiB together",
            MAX_TASK_ATTACHMENTS >> 20
        );
    }
    let mut attachments = Vec::new();
    for path in paths {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let name = path.file_name().map(|name| name.to_string_lossy());
        let attachment = client
            .upload_attachment(name.as_deref(), bytes)
            .await
            .with_context(|| format!("attaching {}", path.display()))?;
        attachments.push(attachment.id);
    }
    Ok(attachments)
}

/// "  17  shot.png, image/png, 120 KiB, /home/me/.local/share/tasket/attachments/14/17-shot.png".
fn attachment_line(attachment: &Attachment, files: &Path) -> String {
    // The type of a file whose sender named none says nothing.
    let kind = match attachment.mime.as_str() {
        UNKNOWN_TYPE => String::new(),
        mime => format!(" {mime},"),
    };
    // A page or an agent may have named it: no escape sequence reaches the terminal.
    format!(
        "  {}  {},{kind} {} KiB, {}",
        attachment.id,
        attachment.label().replace(char::is_control, " "),
        (attachment.size + 1023) / 1024,
        attachment.path_in(files).display()
    )
}

pub(crate) async fn ls(client: &Client, ls: Ls) -> anyhow::Result<()> {
    let assignee = match &ls.to {
        Some(name) => Some(client.agent_by_name(name).await?.agent.id),
        None => None,
    };
    let query = TaskQuery {
        status: ls.status,
        assignee,
        project: ls.project.map(resolve_project).transpose()?,
        page: None,
        open: !ls.all,
        latest: None,
    };
    let tasks = client.tasks(&query).await?;
    if tasks.is_empty() {
        say!("No tasks.");
        return Ok(());
    }
    let rows: Vec<[String; 4]> = tasks
        .iter()
        .map(|task| {
            [
                format!("#{}", task.id),
                status_label(task).to_owned(),
                owner(task),
                task.title.clone(),
            ]
        })
        .collect();
    print_table(&rows);
    Ok(())
}

/// `files` is the folder the attachments' files are in.
pub(crate) async fn show(client: &Client, id: TaskId, files: &Path) -> anyhow::Result<()> {
    let detail = client.task(id).await?;
    let task = &detail.task;
    say!("#{} {}", task.id, task.title);
    say!(
        "{} · {} · from {} via {}, {}",
        status_label(task),
        owner(task),
        task.created_by.name(),
        task.source,
        ago(task.created_at)
    );
    say!("\n{}", points::with_points(&task.body, &task.points));
    if let Some(done_when) = &task.done_when {
        say!("\nDone when: {done_when}");
    }
    if let Some(capture) = task.context.as_ref().and_then(tasket_types::Context::page) {
        // The page wrote these: no escape sequences or line breaks reach the terminal.
        say!(
            "\nPage: {}",
            capture.page.url.replace(char::is_control, " ")
        );
        if let Some(element) = &capture.element {
            say!(
                "Element: {}",
                element.selector.replace(char::is_control, " ")
            );
        }
        for picked in capture.more.iter().take(MORE_SHOWN) {
            say!(
                "Also: {}",
                picked.element.selector.replace(char::is_control, " ")
            );
        }
        if let Some(region) = capture.region {
            say!(
                "Region: {:.0}x{:.0} at {:.0},{:.0}",
                region.width,
                region.height,
                region.x,
                region.y
            );
        }
    }
    if let Some(capture) = task.context.as_ref().and_then(tasket_types::Context::app) {
        say!("");
        for line in picked_in_app(capture) {
            say!("{line}");
        }
    }
    // A summary filed as a comment stands in the discussion below.
    let filed = detail.comments.iter().any(|comment| comment.done);
    if let Some(result) = task.result.as_ref().filter(|_| !filed) {
        let label = if task.reopened() {
            "Earlier result"
        } else {
            "Result"
        };
        say!("\n{label}: {result}");
    }
    if !detail.attachments.is_empty() || !detail.files.is_empty() {
        say!("\nAttached:");
        for attachment in detail.attachments.iter().chain(&detail.files) {
            say!("{}", attachment_line(attachment, files));
        }
    }
    for comment in &detail.comments {
        let kind = match comment.kind {
            CommentKind::Note if comment.done => " completed it",
            CommentKind::Note => "",
            CommentKind::Question => " asks",
            CommentKind::Answer => " answers",
        };
        let to = comment
            .reply_to
            .map(|reply_to| format!(" to c{reply_to}"))
            .unwrap_or_default();
        say!(
            "\nc{} {}{kind}{to}, {}:",
            comment.id,
            comment.author.name(),
            ago(comment.created_at)
        );
        // A comment may be its attachments alone.
        if !comment.body.trim().is_empty() {
            let said = points::with_points(&comment.body, &comment.points);
            say!("{}", indent(&said));
        }
        for attachment in &comment.attachments {
            say!("{}", attachment_line(attachment, files));
        }
    }
    Ok(())
}

pub(crate) async fn comment(
    client: &Client,
    id: TaskId,
    reply_to: Option<&str>,
    text: &str,
    attach_paths: &[PathBuf],
) -> anyhow::Result<()> {
    let reply_to = reply_to
        .map(|given| {
            tasket_mcp::parse_comment_id(given)
                .with_context(|| format!("{given:?} is no comment id; c31 is"))
        })
        .transpose()?;
    let attachments = attach(client, attach_paths).await?;
    let detail = client
        .comment(
            id,
            &NewComment {
                picks_on: None,
                picks: Vec::new(),
                points: Vec::new(),
                body: text.to_owned(),
                by: None,
                question: false,
                answer: false,
                reply_to,
                page: None,
                element: None,
                attachments,
            },
        )
        .await?;
    let task = &detail.task;
    let answered = detail
        .comments
        .last()
        .is_some_and(|comment| comment.kind == CommentKind::Answer);
    if answered && task.kind == TaskKind::Question {
        let who = task.assignee_name.as_deref().unwrap_or("its agent");
        say!("Answered: {who} gets the answer to #{}.", task.id);
    } else if answered {
        let whose = task.assignee_name.as_deref().unwrap_or("the pool");
        say!("Answered: #{} is first in {whose}'s queue again.", task.id);
    } else if task.status == TaskStatus::Queued && task.reopened() {
        let whose = task.assignee_name.as_deref().unwrap_or("the pool");
        say!("Reopened: #{} is first in {whose}'s queue.", task.id);
    } else {
        say!("Comment added to #{}.", task.id);
    }
    Ok(())
}

/// `tasket rm`: deletes a task for good, once the user has said they mean it.
pub(crate) async fn rm(client: &Client, id: TaskId, yes: bool) -> anyhow::Result<()> {
    let task = client.task(id).await?.task;
    let mut question = format!(
        "Delete #{} {} for good, with its comments and files?",
        task.id, task.title
    );
    if task.status == TaskStatus::InProgress
        && let Some(agent) = &task.assignee_name
    {
        question = format!("{agent} is working on it. {question}");
    }
    if !output::agreed(&question, yes)? {
        say!("Nothing deleted.");
        return Ok(());
    }
    client.delete_task(id).await?;
    say!("Deleted #{} {}", task.id, task.title);
    Ok(())
}

/// `tasket questions`: what waits for the user's answer, the newest first.
pub(crate) async fn questions(client: &Client) -> anyhow::Result<()> {
    let inbox = client.inbox(&InboxQuery::default()).await?;
    if inbox.questions.is_empty() {
        say!("No questions.");
        return Ok(());
    }
    for question in &inbox.questions {
        let task = &question.task;
        let who = task.assignee_name.as_deref().unwrap_or("An agent");
        let on = match task.kind {
            TaskKind::Question => String::new(),
            TaskKind::Task => format!(" on {}", task.title),
        };
        say!(
            "#{} {who} asks{on}, {}:\n{}",
            task.id,
            ago(question.asked_at),
            indent(&points::with_points(&question.text, &question.points))
        );
    }
    say!("\nAnswer with: tasket comment <number> <text>");
    Ok(())
}

pub(crate) async fn agents(client: &Client, all: bool) -> anyhow::Result<()> {
    let agents = client.agents(&AgentQuery { ended: all }).await?;
    if agents.is_empty() {
        say!("No agents.");
        return Ok(());
    }
    let rows: Vec<[String; 4]> = agents.iter().map(agent_row).collect();
    print_table(&rows);
    Ok(())
}

pub(crate) async fn projects(client: &Client) -> anyhow::Result<()> {
    let projects = client.projects(&ProjectQuery::default()).await?;
    if projects.is_empty() {
        say!("No projects.");
    }
    let width = projects
        .iter()
        .map(|project| project.name.chars().count())
        .max();
    for project in &projects {
        let urls = match project.urls.as_slice() {
            [] => "no pages".to_owned(),
            urls => urls.join(", "),
        };
        say!(
            "{:width$}  {urls}",
            project.name,
            width = width.unwrap_or(0)
        );
    }
    Ok(())
}

pub(crate) async fn set_paused(client: &Client, name: &str, paused: bool) -> anyhow::Result<()> {
    let agent = client.agent_by_name(name).await?;
    let patch = AgentPatch {
        paused: Some(paused),
        ..AgentPatch::default()
    };
    let agent = client.update_agent(agent.agent.id, &patch).await?.agent;
    if paused {
        say!(
            "{} is paused: it finishes the tasks it holds and takes nothing new.",
            agent.name
        );
    } else {
        say!("{} takes tasks again.", agent.name);
    }
    Ok(())
}

pub(crate) async fn auto(client: &Client, name: &str, scope: AutoTake) -> anyhow::Result<()> {
    let agent = client.agent_by_name(name).await?;
    let patch = AgentPatch {
        auto_take: Some(scope),
        ..AgentPatch::default()
    };
    let agent = client.update_agent(agent.agent.id, &patch).await?.agent;
    let what = match scope {
        AutoTake::Named => "only tasks queued for it",
        AutoTake::NamedAndProject => "tasks queued for it, then its project's unassigned ones",
    };
    say!("{} takes {what}.", agent.name);
    Ok(())
}

/// `.` stands for the current directory's project.
fn resolve_project(project: String) -> anyhow::Result<String> {
    if project != "." {
        return Ok(project);
    }
    let cwd = std::env::current_dir().context("reading the current directory")?;
    project_of(&cwd).context("the current directory has no name to use as a project")
}

fn status_label(task: &Task) -> &'static str {
    match task.status {
        TaskStatus::Queued if task.reopened() => "reopened",
        TaskStatus::Queued => "queued",
        TaskStatus::InProgress => "in progress",
        TaskStatus::Blocked => "question",
        TaskStatus::Done => "done",
        TaskStatus::Cancelled => "cancelled",
    }
}

fn owner(task: &Task) -> String {
    match (&task.assignee_name, &task.project) {
        (Some(agent), _) => agent.clone(),
        (None, Some(project)) => format!("({project})"),
        (None, None) => "-".into(),
    }
}

fn agent_row(view: &AgentView) -> [String; 4] {
    let agent = &view.agent;
    let state = if agent.ended_at.is_some() {
        "ended"
    } else {
        match agent.turn {
            Turn::Busy => "busy",
            Turn::Idle => "idle",
            Turn::Waiting => "waiting for you",
        }
    };
    let mut queue = Vec::new();
    if let Some(current) = &view.current {
        queue.push(format!("on #{}", current.id));
    }
    if view.queued > 0 {
        queue.push(format!("{} queued", view.queued));
    }
    if view.questions > 0 {
        queue.push(format!("{} asking", view.questions));
    }
    if agent.paused {
        queue.push("paused".into());
    }
    [
        agent.name.clone(),
        state.to_owned(),
        queue.join(", "),
        agent.note.clone().unwrap_or_default(),
    ]
}

/// Left-aligned columns; the last one runs free.
fn print_table<const N: usize>(rows: &[[String; N]]) {
    let mut widths = [0; N];
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    for row in rows {
        let mut line = String::new();
        for (column, (cell, width)) in row.iter().zip(widths).enumerate() {
            if column + 1 == N {
                line.push_str(cell);
            } else {
                line.push_str(&format!("{cell:<width$}  "));
            }
        }
        say!("{}", line.trim_end());
    }
}

fn indent(text: &str) -> String {
    text.trim_end()
        .lines()
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Args)]
pub(crate) struct Pair {
    /// List the paired extensions instead.
    #[arg(long, conflicts_with = "remove")]
    list: bool,
    /// Unpair the extension with this id, as `--list` shows it.
    #[arg(long, value_name = "ID")]
    remove: Option<PairingId>,
}

pub(crate) async fn pair(client: &Client, pair: Pair) -> anyhow::Result<()> {
    if let Some(id) = pair.remove {
        let gone = client.unpair(id).await?;
        say!("Unpaired {}.", gone.origin);
    } else if pair.list {
        let pairings = client.pairings().await?;
        if pairings.is_empty() {
            say!("No paired extensions.");
        }
        for paired in pairings {
            say!(
                "{}  {}  paired {}",
                paired.id,
                paired.origin,
                ago(paired.paired_at)
            );
        }
    } else {
        let code = client.pair_code().await?;
        say!(
            "In the Tasket extension's options, enter port {} and code {}.",
            code.port,
            code.code
        );
        say!(
            "The code works once, within {} minutes.",
            code.expires_in.div_ceil(60)
        );
    }
    Ok(())
}

fn ago(at: Millis) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64);
    let minutes = (now - at).max(0) / 60_000;
    match minutes {
        0 => "just now".into(),
        1..=59 => format!("{minutes} min ago"),
        60..=2879 => format!("{} h ago", minutes / 60),
        _ => format!("{} days ago", minutes / 1440),
    }
}

/// The widget picked in an app that a task was filed from. The app wrote these: no
/// escape sequences or line breaks reach the terminal.
fn picked_in_app(capture: &AppCapture) -> Vec<String> {
    let clean = |text: &str| text.replace(char::is_control, " ");
    let mut lines = vec![
        format!(
            "App: {} ({})",
            clean(&capture.app.name),
            clean(&capture.app.toolkit)
        ),
        format!("Widget: {}", clean(&capture.widget.to_string())),
    ];
    if let Some(words) = &capture.widget.text {
        lines.push(format!("Reads: {}", clean(words)));
    }
    if !capture.path.is_empty() {
        let around: Vec<String> = capture
            .path
            .iter()
            .rev()
            .map(|step| clean(&step.to_string()))
            .collect();
        lines.push(format!("Inside: {}", around.join(" < ")));
    }
    if let Some((first, users)) = capture.source.split_first() {
        let mut source = format!("Source: {}", clean(&first.to_string()));
        for user in users {
            source.push_str(&format!(", called from {}", clean(&user.to_string())));
        }
        lines.push(source);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pick_in_an_app_shows_its_widget_and_what_is_around_it() {
        let mut capture: AppCapture =
            serde_json::from_str(include_str!("../../tasket-probe/src/capture-sample.json"))
                .unwrap();
        capture.widget.text = Some("New\x1b[31m task".into());
        assert_eq!(
            picked_in_app(&capture),
            [
                "App: tasket-app (iced 0.14)",
                "Widget: container \"new-task\"",
                "Reads: New [31m task",
                "Inside: container \"header\" < container",
                "Source: crates/tasket-app/src/queue.rs:512:9, called from \
                 crates/tasket-app/src/view.rs:88:13",
            ]
        );
    }
}

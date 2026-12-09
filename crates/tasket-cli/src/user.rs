//! The user's commands: queue, read and steer tasks and agents from a terminal.

use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use clap::Args;
use tasket_client::Client;
use tasket_types::{
    AgentPatch, AgentQuery, AgentView, AutoTake, CommentKind, InboxQuery, MAX_ATTACHMENT,
    MAX_TASK_IMAGE_BYTES, MAX_TASK_IMAGES, MORE_SHOWN, Millis, NewComment, NewTask, PairingId,
    ProjectQuery, Source, Task, TaskId, TaskKind, TaskQuery, TaskStatus, Turn,
};

use crate::output::say;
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
    /// Attach an image (PNG, JPEG or WebP), such as a screenshot. Give it once per image.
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
    if add.attach.len() > MAX_TASK_IMAGES {
        bail!("a task takes at most {MAX_TASK_IMAGES} images");
    }
    let mut attachments = Vec::new();
    let mut total = 0;
    for path in &add.attach {
        let size = std::fs::metadata(path)
            .with_context(|| format!("reading {}", path.display()))?
            .len();
        // Checked before reading, so a mistaken video is not loaded whole.
        if size > MAX_ATTACHMENT as u64 {
            bail!(
                "{} is over the {} MiB an attachment may have",
                path.display(),
                MAX_ATTACHMENT >> 20
            );
        }
        total += size;
        if total > MAX_TASK_IMAGE_BYTES as u64 {
            bail!(
                "a task's images take at most {} MiB together",
                MAX_TASK_IMAGE_BYTES >> 20
            );
        }
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let attachment = client
            .upload_attachment(bytes)
            .await
            .with_context(|| format!("attaching {}", path.display()))?;
        attachments.push(attachment.id);
    }
    let task = client
        .create_task(&NewTask {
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

pub(crate) async fn show(client: &Client, id: TaskId) -> anyhow::Result<()> {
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
    say!("\n{}", task.body.trim_end());
    if let Some(done_when) = &task.done_when {
        say!("\nDone when: {done_when}");
    }
    if let Some(capture) = &task.context {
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
    if let Some(result) = &task.result {
        let label = if task.reopened() {
            "Earlier result"
        } else {
            "Result"
        };
        say!("\n{label}: {result}");
    }
    if !detail.attachments.is_empty() {
        say!("\nImages:");
        for image in &detail.attachments {
            say!(
                "  {}  {}, {} KiB",
                image.id,
                image.mime,
                (image.size + 1023) / 1024
            );
        }
    }
    for comment in &detail.comments {
        let kind = match comment.kind {
            CommentKind::Note => "",
            CommentKind::Question => " asks",
            CommentKind::Answer => " answers",
        };
        let to = comment
            .reply_to
            .map(|reply_to| format!(" to c{reply_to}"))
            .unwrap_or_default();
        say!(
            "\nc{} {}{kind}{to}, {}:\n{}",
            comment.id,
            comment.author.name(),
            ago(comment.created_at),
            indent(&comment.body)
        );
    }
    Ok(())
}

pub(crate) async fn comment(
    client: &Client,
    id: TaskId,
    reply_to: Option<&str>,
    text: &str,
) -> anyhow::Result<()> {
    let reply_to = reply_to
        .map(|given| {
            tasket_mcp::parse_comment_id(given)
                .with_context(|| format!("{given:?} is no comment id; c31 is"))
        })
        .transpose()?;
    let detail = client
        .comment(
            id,
            &NewComment {
                body: text.to_owned(),
                by: None,
                question: false,
                answer: false,
                reply_to,
                page: None,
                element: None,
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
            indent(&question.text)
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

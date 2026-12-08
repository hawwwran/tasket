//! The task view (plan section 10, Task): the user's comment as markdown, the captured
//! context with the screenshot, the discussion and a reply box, and who the task is for.

use iced::widget::{
    Column, button, column, container, image, markdown, pick_list, row, rule, scrollable, space,
    text, text_editor,
};
use iced::{Alignment, Element, Length, Task as Command, Theme};
use tasket_types::paths::DataDir;
use tasket_types::{
    AttachmentId, Author, COMPONENTS_SHOWN, Change, CommentKind, MORE_SHOWN, NewComment,
    TaskDetail, TaskId, TaskPatch, TaskStatus,
};

use crate::app::{Action, Message as AppMessage, Shortcut};
use crate::link;
use crate::model::Model;
use crate::target::{self, Target};
use crate::ui::{PADDING, SPACING, ago, heading, muted, status_text};

const REPLY: &str = "reply";

pub(crate) struct State {
    id: TaskId,
    detail: Option<TaskDetail>,
    body: markdown::Content,
    images: Vec<(AttachmentId, Option<image::Handle>)>,
    reply: text_editor::Content,
    error: Option<String>,
    /// Changes to this task that came in before its detail: the detail may have been
    /// read before them.
    early: Vec<Change>,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    /// Each answer names its task: the user may have opened another by the time it
    /// comes in.
    Detail(TaskId, Result<Box<TaskDetail>, String>),
    Image(TaskId, AttachmentId, Result<Vec<u8>, String>),
    Edit(text_editor::Action),
    Send,
    Status(TaskStatus),
    Assign(Target),
    Link(markdown::Uri),
}

impl State {
    /// Opens task `id`, with the reply the user left unsent on it before.
    pub(crate) fn open(
        data: &DataDir,
        id: TaskId,
        draft: Option<String>,
    ) -> (Self, Command<AppMessage>) {
        let state = Self {
            id,
            detail: None,
            body: markdown::Content::new(),
            images: Vec::new(),
            reply: draft.map_or_else(text_editor::Content::new, |draft| {
                text_editor::Content::with_text(&draft)
            }),
            error: None,
            early: Vec::new(),
        };
        (state, load(data, id))
    }

    pub(crate) fn update(&mut self, message: Message, data: &DataDir) -> Command<AppMessage> {
        if let Message::Detail(task, _) | Message::Image(task, ..) = &message
            && *task != self.id
        {
            return Command::none();
        }
        match message {
            Message::Detail(_, Ok(detail)) => {
                self.body = markdown::Content::parse(&detail.task.body);
                self.images = detail
                    .attachments
                    .iter()
                    .map(|attachment| (attachment.id, None))
                    .collect();
                let fetches: Vec<_> = detail
                    .attachments
                    .iter()
                    .map(|attachment| {
                        let (data, task, id) = (data.clone(), self.id, attachment.id);
                        Command::perform(
                            async move {
                                let client = link::connect(&data).await?;
                                client.attachment_file(id).await.map_err(link::text)
                            },
                            move |bytes| AppMessage::Task(Message::Image(task, id, bytes)),
                        )
                    })
                    .collect();
                self.detail = Some(*detail);
                for change in std::mem::take(&mut self.early) {
                    self.on_change(&change);
                }
                return Command::batch(fetches);
            }
            Message::Detail(_, Err(err)) => self.error = Some(err),
            Message::Image(_, id, Ok(bytes)) => {
                if let Some(slot) = self.images.iter_mut().find(|(image, _)| *image == id) {
                    slot.1 = Some(image::Handle::from_bytes(bytes));
                }
            }
            Message::Image(_, _, Err(err)) => self.error = Some(format!("A screenshot: {err}")),
            Message::Edit(action) => self.reply.perform(action),
            Message::Send => {
                let body = self.reply.text().trim().to_owned();
                if body.is_empty() {
                    return Command::none();
                }
                self.reply = text_editor::Content::new();
                // On a task with a question, the server takes the user's comment as the answer.
                return act(Action::Comment(
                    self.id,
                    NewComment {
                        body,
                        by: None,
                        question: false,
                        answer: false,
                    },
                ));
            }
            Message::Status(status) => {
                return act(Action::Patch(
                    self.id,
                    TaskPatch {
                        status: Some(status),
                        ..TaskPatch::default()
                    },
                ));
            }
            Message::Assign(target) => return act(Action::Patch(self.id, target.patch())),
            Message::Link(uri) => open_link(&uri),
        }
        Command::none()
    }

    pub(crate) fn key(&mut self, key: Shortcut, model: &Model) -> Command<AppMessage> {
        match key {
            Shortcut::Comment => iced::widget::operation::focus(REPLY),
            Shortcut::Pause => {
                let agent = model
                    .task(self.id)
                    .and_then(|task| task.assignee)
                    .and_then(|agent| model.agent(agent));
                match agent {
                    Some(agent) => act(Action::PatchAgent(
                        agent.id,
                        tasket_types::AgentPatch {
                            paused: Some(!agent.paused),
                            ..Default::default()
                        },
                    )),
                    None => Command::none(),
                }
            }
            _ => Command::none(),
        }
    }

    pub(crate) fn id(&self) -> TaskId {
        self.id
    }

    /// What the user typed for a comment that failed, back in the box unless they have
    /// started another.
    pub(crate) fn give_back(&mut self, reply: String) {
        if self.reply.text().trim().is_empty() {
            self.reply = text_editor::Content::with_text(&reply);
        }
    }

    /// The reply typed and not sent, to keep while the task is closed.
    pub(crate) fn into_draft(self) -> Option<(TaskId, String)> {
        let draft = self.reply.text();
        (!draft.trim().is_empty()).then_some((self.id, draft))
    }

    /// Keeps the open task and its discussion current.
    pub(crate) fn on_change(&mut self, change: &Change) {
        let Some(detail) = &mut self.detail else {
            let ours = match change {
                Change::Task { task } => task.id == self.id,
                Change::Comment { comment } => comment.task == self.id,
                _ => false,
            };
            if ours {
                self.early.push(change.clone());
            }
            return;
        };
        match change {
            // Older than the detail when it was held while the detail loaded.
            Change::Task { task }
                if task.id == self.id && task.updated_at >= detail.task.updated_at =>
            {
                if task.body != detail.task.body {
                    self.body = markdown::Content::parse(&task.body);
                }
                detail.task = (**task).clone();
            }
            Change::Comment { comment }
                if comment.task == self.id
                    && !detail.comments.iter().any(|known| known.id == comment.id) =>
            {
                detail.comments.push(comment.clone());
            }
            _ => {}
        }
    }

    pub(crate) fn view<'a>(&'a self, model: &'a Model, theme: &Theme) -> Element<'a, AppMessage> {
        let back = button(text("← Back").size(13))
            .style(button::text)
            .on_press(AppMessage::Back);
        let Some(detail) = &self.detail else {
            let note = match &self.error {
                Some(err) => text(format!("Task #{}: {err}", self.id)).style(text::danger),
                None => muted("Loading..."),
            };
            return column![back, note].spacing(SPACING).padding(PADDING).into();
        };
        // The live copy is newer than the detail when an event came in between.
        let task = model.task(self.id).unwrap_or(&detail.task);

        let header = row![
            back,
            heading(format!("#{} {}", task.id, task.title)).width(Length::Fill),
            status_text(task.status),
        ]
        .spacing(SPACING)
        .align_y(Alignment::Center);

        let choices = target::choices(model);
        let current = match (&task.assignee_name, &task.project) {
            (Some(name), _) => choices
                .iter()
                .find(|choice| matches!(choice, Target::Agent { name: n, .. } if n == name))
                .cloned(),
            (None, Some(project)) => Some(Target::Pool(project.clone())),
            (None, None) => Some(Target::Backlog),
        };
        let mut controls = row![
            muted("For"),
            pick_list(choices, current, |target| {
                AppMessage::Task(Message::Assign(target))
            })
            // Shown when the agent is not among the choices: its session ended.
            .placeholder(
                task.assignee_name
                    .as_deref()
                    .map_or_else(String::new, |name| format!("{name}, session ended"))
            )
            .text_size(13),
            space::horizontal(),
        ]
        .spacing(SPACING)
        .align_y(Alignment::Center);
        if task.status.is_open() {
            controls = controls
                .push(status_button("Mark done", TaskStatus::Done))
                .push(status_button("Cancel task", TaskStatus::Cancelled));
        } else {
            controls = controls.push(status_button("Reopen", TaskStatus::Queued));
        }

        let mut page = Column::new().spacing(SPACING * 1.5).push(
            markdown::view(self.body.items(), theme)
                .map(|uri| AppMessage::Task(Message::Link(uri))),
        );
        if let Some(done_when) = &task.done_when {
            page = page.push(row![muted("Done when"), text(done_when).size(14)].spacing(SPACING));
        }
        if let Some(captured) = captured(detail) {
            page = page.push(captured);
        }
        if !self.images.is_empty() {
            let mut shots = Column::new().spacing(SPACING);
            for (_, handle) in &self.images {
                shots = shots.push(match handle {
                    Some(handle) => Element::from(image(handle.clone()).width(Length::Shrink)),
                    None => muted("Loading the screenshot...").into(),
                });
            }
            page = page.push(shots);
        }
        if let Some(result) = &task.result {
            page = page.push(column![heading("Result"), text(result).size(14)].spacing(4));
        }
        page = page.push(rule::horizontal(1)).push(discussion(detail));

        let reply_label = if task.status == TaskStatus::Blocked {
            "Answer"
        } else {
            "Comment"
        };
        let reply = column![
            text_editor(&self.reply)
                .id(REPLY)
                .placeholder(if task.status == TaskStatus::Blocked {
                    "Your answer to the question"
                } else {
                    "A comment for the agent"
                })
                .on_action(|action| AppMessage::Task(Message::Edit(action)))
                .height(90),
            row![
                space::horizontal(),
                button(text(reply_label).size(14)).on_press(AppMessage::Task(Message::Send)),
            ],
        ]
        .spacing(4);

        let mut layout = column![header, controls].spacing(SPACING);
        if let Some(err) = &self.error {
            layout = layout.push(text(err).size(13).style(text::danger));
        }
        layout
            .push(scrollable(page).height(Length::Fill))
            .push(reply)
            .padding(PADDING)
            .into()
    }
}

fn load(data: &DataDir, id: TaskId) -> Command<AppMessage> {
    let data = data.clone();
    Command::perform(
        async move {
            let client = link::connect(&data).await?;
            client.task(id).await.map(Box::new).map_err(link::text)
        },
        move |detail| AppMessage::Task(Message::Detail(id, detail)),
    )
}

fn act(action: Action) -> Command<AppMessage> {
    Command::done(AppMessage::Act(action))
}

fn status_button(label: &str, status: TaskStatus) -> Element<'_, AppMessage> {
    button(text(label).size(13))
        .style(button::secondary)
        .on_press(AppMessage::Task(Message::Status(status)))
        .into()
}

/// The page and element the browser extension captured, as lines.
fn captured(detail: &TaskDetail) -> Option<Element<'_, AppMessage>> {
    let capture = detail.task.context.as_ref()?;
    let mut lines =
        column![row![muted("Page"), text(&capture.page.url).size(13)].spacing(SPACING)].spacing(2);
    if let Some(element) = &capture.element {
        lines = lines.push(
            row![
                muted("Element"),
                text(&element.selector).size(13).font(iced::Font::MONOSPACE)
            ]
            .spacing(SPACING),
        );
        if let Some(name) = element.name.as_ref().or(element.text.as_ref()) {
            lines = lines.push(row![muted("Reads"), text(name).size(13)].spacing(SPACING));
        }
    }
    for location in &capture.source {
        lines = lines.push(
            row![
                muted("Source"),
                text(location.to_string())
                    .size(13)
                    .font(iced::Font::MONOSPACE)
            ]
            .spacing(SPACING),
        );
    }
    if !capture.components.is_empty() {
        let chain = capture.components.iter().take(COMPONENTS_SHOWN).cloned();
        lines = lines.push(
            row![
                muted("React"),
                text(chain.collect::<Vec<_>>().join(" in ")).size(13)
            ]
            .spacing(SPACING),
        );
    }
    for picked in capture.more.iter().take(MORE_SHOWN) {
        lines = lines.push(
            row![
                muted("Also"),
                text(&picked.element.selector)
                    .size(13)
                    .font(iced::Font::MONOSPACE)
            ]
            .spacing(SPACING),
        );
    }
    if let Some(region) = capture.region {
        let area = format!(
            "{:.0}x{:.0} at {:.0},{:.0}",
            region.width, region.height, region.x, region.y
        );
        lines = lines.push(row![muted("Region"), text(area).size(13)].spacing(SPACING));
    }
    Some(
        container(lines)
            .padding(8)
            .style(container::rounded_box)
            .into(),
    )
}

fn discussion(detail: &TaskDetail) -> Element<'_, AppMessage> {
    if detail.comments.is_empty() {
        return muted("No discussion yet.").into();
    }
    let mut list = Column::new().spacing(SPACING);
    for comment in &detail.comments {
        let who = match &comment.author {
            Author::User => "You".to_owned(),
            Author::Agent { name, .. } => name.clone(),
        };
        let what = match comment.kind {
            CommentKind::Question => "asked",
            CommentKind::Answer => "answered",
            CommentKind::Note => "wrote",
        };
        list = list.push(
            column![
                muted(format!("{who} {what}, {}", ago(comment.created_at))),
                text(&comment.body).size(14),
            ]
            .spacing(2),
        );
    }
    list.into()
}

fn open_link(uri: &markdown::Uri) {
    // Web and mail links only: a task's text may come from an agent, and another scheme
    // reaches whatever handler the desktop has for it.
    let lower = uri.to_ascii_lowercase();
    if !["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
    {
        return;
    }
    // The desktop's handler, through the portal inside a Flatpak.
    #[cfg(target_os = "linux")]
    {
        let opened = std::process::Command::new("xdg-open")
            .arg(uri.as_str())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        // Waited for, so it does not linger as a zombie while the app runs.
        if let Ok(mut child) = opened {
            std::thread::spawn(move || child.wait());
        }
    }
}

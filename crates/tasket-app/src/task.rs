//! The task view (plan section 10, Task): the user's comment as markdown, the captured
//! context with the screenshot, the discussion as a chat and a reply box, and who the task
//! is for. Lanes shows it as a pane beside the list, where the task opens its own chat;
//! Roll call as a page with the chat beside it. Both are made of the same parts.

use std::path::PathBuf;

use iced::keyboard::{Key, key::Named};
use iced::widget::text_editor::Binding;
use iced::widget::{
    Column, Row, button, column, container, image, markdown, pick_list, row, scrollable, space,
    text, text_editor, tooltip,
};
use iced::{Alignment, Element, Length, Padding, Task as Command, border};
use tasket_types::paths::DataDir;
use tasket_types::{
    AppCapture, Attachment, AttachmentId, Author, COMPONENTS_SHOWN, Change, Comment, CommentId,
    CommentKind, Context, ImageType, MORE_SHOWN, NewComment, Pick, Point, Task, TaskDetail, TaskId,
    TaskKind, TaskPatch, TaskStatus, task_folder,
};

use crate::app::{Action, Message as AppMessage, Pasted, Shortcut};
use crate::attach::{self, Slot};
use crate::chat;
use crate::choices;
use crate::desktop;
use crate::link;
use crate::model::Model;
use crate::portal;
use crate::queue;
use crate::target::{self, Brief, Target};
use crate::theme::{self, Layout, MONO, T};
use crate::ui::{self, Icon, SPACING, ago, caption, muted};

const REPLY: &str = "reply";
/// What the task says after the name of an attachment whose file is not on the disk.
const NO_FILE: &str = ": its file is not in Tasket's folder";
/// The width of the names beside what the browser captured or an app picked.
const CAPTURE_LABELS: f32 = 68.0;
/// The widgets around one picked in an app that its task shows, innermost first.
const AROUND_SHOWN: usize = 3;

pub(crate) struct State {
    id: TaskId,
    detail: Option<TaskDetail>,
    body: markdown::Content,
    images: Vec<(AttachmentId, Option<image::Handle>)>,
    reply: text_editor::Content,
    /// The comment the reply answers.
    reply_to: Option<CommentId>,
    /// The user's picks on the points of the question the task waits on.
    form: choices::Form,
    /// The comments that were new when the task opened: marked while it stays open.
    fresh: Vec<CommentId>,
    /// The user opened the task to answer it: the reply box takes the keyboard once the
    /// task is there.
    answering: bool,
    error: Option<String>,
    /// The user asked to delete the task and has yet to say they mean it.
    deleting: bool,
    /// Changes to this task that came in before its detail: the detail may have been
    /// read before them.
    early: Vec<Change>,
}

/// What the user left unsent on a task, kept while the task is closed.
#[derive(Debug, Default)]
pub(crate) struct Draft {
    pub(crate) reply: String,
    form: choices::Form,
}

impl Draft {
    /// What the user typed for the comment that failed while its task was closed,
    /// unless they have typed something there since. Picks that went with it are to be
    /// sent again.
    pub(crate) fn give_back(&mut self, failed: NewComment) {
        if !failed.picks.is_empty() {
            self.form.set_sent(false);
        }
        if self.reply.trim().is_empty() {
            self.reply = failed.body;
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.reply.trim().is_empty() && self.form.is_untouched()
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    /// Each answer names its task: the user may have opened another by the time it
    /// comes in.
    Detail(TaskId, Result<Box<TaskDetail>, String>),
    Image(TaskId, AttachmentId, Result<Vec<u8>, String>),
    Edit(text_editor::Action),
    /// Reply to this comment, or to none after all.
    ReplyTo(Option<CommentId>),
    Form(choices::Message),
    Send,
    Status(TaskStatus),
    Assign(Target),
    Link(markdown::Uri),
    /// Show the task's folder of files in the file manager.
    OpenFolder,
    /// Open an attachment of the task or of a comment in the desktop's app for it.
    OpenFile(AttachmentId),
    /// Copy an attachment's file to where the user says.
    SaveFile(AttachmentId),
    /// Ask whether the task is to be deleted, or take the question back.
    AskDelete(bool),
    /// Delete the task for good: the user said they mean it.
    Delete,
}

#[cfg_attr(feature = "tasket", tasket_probe_macros::locate)]
impl State {
    /// Opens task `id`, with the reply the user left unsent on it before. `answering`
    /// puts the keyboard in the reply box.
    pub(crate) fn open(
        data: &DataDir,
        id: TaskId,
        draft: Option<Draft>,
        answering: bool,
    ) -> (Self, Command<AppMessage>) {
        let draft = draft.unwrap_or_default();
        let state = Self {
            id,
            detail: None,
            body: markdown::Content::new(),
            images: Vec::new(),
            reply: text_editor::Content::with_text(&draft.reply),
            reply_to: None,
            form: draft.form,
            fresh: Vec::new(),
            answering,
            error: None,
            deleting: false,
            early: Vec::new(),
        };
        (state, load(data, id))
    }

    pub(crate) fn update(
        &mut self,
        message: Message,
        data: &DataDir,
        attached: &attach::State,
    ) -> Command<AppMessage> {
        if let Message::Detail(task, _) | Message::Image(task, ..) = &message
            && *task != self.id
        {
            return Command::none();
        }
        match message {
            Message::Detail(_, Ok(detail)) => {
                self.body = markdown::Content::parse(&detail.task.body);
                let said = detail.comments.iter().flat_map(said_pictures);
                let shown: Vec<AttachmentId> = pictures(&detail)
                    .chain(said)
                    .map(|attachment| attachment.id)
                    .collect();
                self.images = shown.iter().map(|id| (*id, None)).collect();
                let mut follow: Vec<_> = shown
                    .into_iter()
                    .map(|id| fetch(data, self.id, id))
                    .collect();
                // The newest of the agents' comments are the ones not seen yet. A summary
                // is none of them: the server does not count it.
                self.fresh = detail
                    .comments
                    .iter()
                    .rev()
                    .filter(|comment| !comment.author.is_user() && !comment.done)
                    .take(detail.task.new_comments as usize)
                    .map(|comment| comment.id)
                    .collect();
                if !self.fresh.is_empty() {
                    follow.push(act(Action::Seen(self.id)));
                }
                self.detail = Some(*detail);
                self.fit_form();
                for change in std::mem::take(&mut self.early) {
                    follow.push(self.on_change(&change, data));
                }
                if std::mem::take(&mut self.answering) {
                    follow.push(iced::widget::operation::focus(REPLY));
                }
                return Command::batch(follow);
            }
            Message::Detail(_, Err(err)) => self.error = Some(err),
            Message::Image(_, id, Ok(bytes)) => {
                if let Some(slot) = self.images.iter_mut().find(|(image, _)| *image == id) {
                    slot.1 = Some(image::Handle::from_bytes(bytes));
                }
            }
            // Not held as a picture any more, it is a line like any file, to open or save.
            Message::Image(_, id, Err(err)) => {
                self.images.retain(|(image, _)| *image != id);
                self.error = Some(format!("A picture: {err}"));
            }
            Message::Edit(action) => self.reply.perform(action),
            Message::ReplyTo(comment) => {
                self.reply_to = comment;
                if comment.is_some() {
                    return iced::widget::operation::focus(REPLY);
                }
            }
            Message::Form(message) => {
                if let Some((_, points)) = self.detail.as_ref().and_then(asked_points) {
                    self.form.update(message, points);
                }
            }
            Message::Send => {
                if let Some(comment) = self.outgoing(attached.has(Slot::Task(self.id))) {
                    return act(Action::Comment(self.id, comment));
                }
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
            Message::AskDelete(asked) => self.deleting = asked,
            // The view stays until the server says the task is gone: a deletion that
            // failed leaves it as it was.
            Message::Delete => {
                self.deleting = false;
                return act(Action::Delete(self.id));
            }
            Message::Link(uri) => open_link(&uri),
            Message::OpenFolder => {
                let files = data.attachments();
                let folder = task_folder(&files, self.id);
                // A file whose move to the task's folder is still to come waits beside
                // it, in `new/`: the folder of them all shows where.
                desktop::show_folder(if folder.is_dir() { &folder } else { &files });
            }
            Message::OpenFile(id) | Message::SaveFile(id) => {
                let Some(file) = self
                    .detail
                    .as_ref()
                    .and_then(|detail| attachment(detail, id))
                else {
                    return Command::none();
                };
                let files = data.attachments();
                let places = [file.path_in(&files), file.waiting_path_in(&files)];
                let missed = |error: &String| error.ends_with(NO_FILE);
                let Some(place) = places.into_iter().find(|place| place.is_file()) else {
                    self.error = Some(format!("{}{NO_FILE}", file.label()));
                    return Command::none();
                };
                let name = file.label();
                // An earlier miss is over; another error stays.
                self.error = self.error.take().filter(|error| !missed(error));
                if matches!(message, Message::SaveFile(_)) {
                    return save(place, name);
                }
                desktop::open_file(&place);
            }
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

    /// Whether the task is read and drawn, with its reply box.
    pub(crate) fn is_loaded(&self) -> bool {
        self.detail.is_some()
    }

    pub(crate) fn id(&self) -> TaskId {
        self.id
    }

    /// Reads the task again, after events of it may have been missed: what it waits on
    /// decides whether the reply box sends.
    pub(crate) fn reload(&self, data: &DataDir) -> Command<AppMessage> {
        load(data, self.id)
    }

    /// The reply box takes the keyboard, now or once the task is there.
    pub(crate) fn answer(&mut self) -> Command<AppMessage> {
        if self.detail.is_some() {
            iced::widget::operation::focus(REPLY)
        } else {
            self.answering = true;
            Command::none()
        }
    }

    /// What the user typed for the comment that failed, back in the box unless they
    /// have started another. Picks that went with it never left the form: they are to be
    /// sent again.
    pub(crate) fn give_back(&mut self, failed: NewComment) {
        if !failed.picks.is_empty() {
            self.form.set_sent(false);
        }
        if self.reply.text().trim().is_empty() {
            self.reply = text_editor::Content::with_text(&failed.body);
            self.reply_to = failed.reply_to;
        }
    }

    /// An answer with picks is on its way. The box sends nothing more until it shows or
    /// fails: a comment that overtook it would be taken for the answer, and the picks
    /// refused.
    fn is_answering(&self) -> bool {
        self.form.is_sent() && self.detail.as_ref().and_then(asked_points).is_some()
    }

    /// The picks the reply box sends with the next answer: none where the task waits on
    /// no points or the user answers in words alone. `Err` is how many points are open
    /// still, which holds the answer back.
    fn picks(&self) -> Result<Vec<Pick>, usize> {
        let asked = self.detail.as_ref().and_then(asked_points).is_some();
        if !asked || self.form.is_untouched() {
            return Ok(Vec::new());
        }
        match self.form.left() {
            0 => Ok(self.form.picks()),
            left => Err(left),
        }
    }

    /// The comment the reply box sends now, when there is one: words, picks, or with
    /// `files` waiting under the box those alone. The words leave the box; the picks
    /// stay in the form to look at until the answer shows.
    fn outgoing(&mut self, files: bool) -> Option<NewComment> {
        if self.is_answering() {
            return None;
        }
        let body = self.reply.text().trim().to_owned();
        let picks = self.picks().ok()?;
        if body.is_empty() && picks.is_empty() && !files {
            return None;
        }
        let mut comment = comment(body, self.reply_to.take());
        if !picks.is_empty() {
            self.form.set_sent(true);
            comment.picks_on = self.form.asked();
            comment.picks = picks;
        }
        self.reply = text_editor::Content::new();
        Some(comment)
    }

    /// The reply typed and the options picked and not sent, to keep while the task is
    /// closed.
    pub(crate) fn into_draft(self) -> Option<(TaskId, Draft)> {
        // Picks on a question answered since are over. Closed before its detail came, the
        // task still has the form it was opened with. Picks that were sent stay too: the
        // answer may yet fail, and then they are to be sent again.
        let over = self
            .detail
            .as_ref()
            .is_some_and(|detail| asked_points(detail).is_none());
        let draft = Draft {
            reply: self.reply.text(),
            form: if over {
                choices::Form::default()
            } else {
                self.form
            },
        };
        (!draft.is_empty()).then_some((self.id, draft))
    }

    /// Makes the form the one for the question the task waits on now.
    fn fit_form(&mut self) {
        if let Some((asked, points)) = self.detail.as_ref().and_then(asked_points) {
            self.form.fit(asked, points);
        }
    }

    /// Keeps the open task and its discussion current. An agent's comment that comes in
    /// is seen at once: the discussion is in view.
    pub(crate) fn on_change(&mut self, change: &Change, data: &DataDir) -> Command<AppMessage> {
        let Some(detail) = &mut self.detail else {
            let ours = match change {
                Change::Task { task } => task.id == self.id,
                Change::Comment { comment } => comment.task == self.id,
                _ => false,
            };
            if ours {
                self.early.push(change.clone());
            }
            return Command::none();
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
                self.fit_form();
            }
            Change::Comment { comment }
                if comment.task == self.id
                    && !detail.comments.iter().any(|known| known.id == comment.id) =>
            {
                detail.comments.push((**comment).clone());
                let mut follow = Vec::new();
                for picture in said_pictures(comment) {
                    self.images.push((picture.id, None));
                    follow.push(fetch(data, self.id, picture.id));
                }
                if !comment.author.is_user() {
                    follow.push(act(Action::Seen(self.id)));
                }
                self.fit_form();
                return Command::batch(follow);
            }
            _ => {}
        }
        Command::none()
    }

    /// Lanes: the task beside its list. In a window too narrow for both it `covers` the
    /// list, and leads back to it.
    pub(crate) fn pane<'a>(
        &'a self,
        t: T,
        model: &'a Model,
        attached: &'a attach::State,
        covers: bool,
    ) -> Element<'a, AppMessage> {
        let close = if covers {
            leave(t, "Back to the list")
        } else {
            button(ui::icon(Icon::Close, 15.0).color(t.muted))
                .padding([0.0, 7.0])
                .style(t.ghost())
                .on_press(AppMessage::Back)
                .into()
        };
        let Some(detail) = &self.detail else {
            return column![row![space::horizontal(), close], self.waiting(t)]
                .spacing(SPACING)
                .padding([16.0, 20.0])
                .into();
        };
        // The live copy is newer than the detail when an event came in between.
        let task = model.task(self.id).unwrap_or(&detail.task);

        let mut top = Column::new().spacing(10);
        if covers {
            top = top.push(close).push(title(t, task));
        } else {
            top = top.push(
                row![title(t, task), close]
                    .spacing(SPACING)
                    .align_y(Alignment::Start),
            );
        }
        // Beside the list the pane is narrow: who the task is for takes what the buttons
        // leave.
        let whose = assignee(t, model, task);
        let mut meta = row![ui::status_chip(t, task)]
            .spacing(SPACING)
            .align_y(Alignment::Center);
        meta = if covers {
            meta.push(whose).push(space::horizontal())
        } else {
            meta.push(whose.width(Length::Fill))
        };
        if has_files(detail) {
            meta = meta.push(folder_button(t));
        }
        for action in status_actions(task) {
            meta = meta.push(small_button(t, action.0, action.1));
        }
        meta = meta.push(delete_button(t));
        top = top.push(meta);
        if self.deleting {
            top = top.push(confirm_delete(t, task));
        }

        // The task opens its chat, as what its filer said first.
        let mut opening = Column::new().spacing(10).push(self.words(t));
        opening = opening.push(self.own_points(t, detail));
        if let Some(done_when) = &task.done_when {
            opening = opening.push(fact(t, "Done when", done_when));
        }
        if let Some(captured) = captured(t, detail) {
            opening = opening.push(
                container(captured)
                    .padding([10.0, 12.0])
                    .width(Length::Fill)
                    .style(move |_| theme::fill(t.soft, t.panel_radius)),
            );
        }
        if let Some(shots) = self.shots(t, detail) {
            opening = opening.push(shots);
        }
        if let Some(files) = chat::attached(t, other_files(detail), ASKS) {
            opening = opening.push(files);
        }
        let filed = match task.kind {
            TaskKind::Task => "Filed",
            TaskKind::Question => "Asked",
        };
        opening = opening.push(muted(t, format!("{filed} {}", ago(task.created_at))));
        let body = self.chat(t, task, detail, Some(opening.into()));

        let mut page = column![container(top).padding(Padding::from([14.0, 20.0]).bottom(12))];
        page = page.push(ui::hrule(t));
        if let Some(err) = &self.error {
            page = page.push(container(ui::alert(t, err.as_str(), t.danger)).padding([6.0, 20.0]));
        }
        // The newest message is in view, as in the side panel.
        let chat = scrollable(container(body).padding([14.0, 20.0])).anchor_bottom();
        page.push(chat.height(Length::Fill))
            .push(
                container(self.reply_box(t, task, attached))
                    .padding(Padding::from([0.0, 20.0]).bottom(16)),
            )
            .into()
    }

    /// Roll call: the task as a page, its discussion a conversation beside it when the
    /// window is `wide` enough.
    pub(crate) fn page<'a>(
        &'a self,
        t: T,
        model: &'a Model,
        attached: &'a attach::State,
        wide: bool,
    ) -> Element<'a, AppMessage> {
        let gutter = ui::gutter(t);
        let back = leave(t, "Back to the roll");
        let Some(detail) = &self.detail else {
            return column![back, self.waiting(t)]
                .spacing(SPACING)
                .padding([0.0, gutter])
                .into();
        };
        let task = model.task(self.id).unwrap_or(&detail.task);

        let owner = task.assignee.and_then(|agent| model.agent(agent));
        let mut about = Row::new().spacing(SPACING).align_y(Alignment::Center);
        if let Some(name) = &task.assignee_name {
            let left = owner.is_none_or(|agent| agent.ended_at.is_some());
            about = about.push(ui::tile(t, task.assignee, name, 26.0, left));
        }
        about = about.push(ui::body(t, standing(task)).color(t.muted));

        let mut story = column![back, title(t, task), about].spacing(6);
        story = story
            .push(space().height(4))
            .push(self.words(t))
            .push(self.own_points(t, detail))
            .push(space().height(4));
        if let Some(done_when) = &task.done_when {
            story = story.push(fact(t, "Done when", done_when));
        }
        if let Some(files) = chat::attached(t, other_files(detail), ASKS) {
            story = story.push(files);
        }
        let shots = self.shots(t, detail);
        let captured = captured(t, detail);
        if shots.is_some() || captured.is_some() {
            let mut figure = Row::new().spacing(14);
            if let Some(shots) = shots {
                figure = figure.push(container(shots).max_width(if captured.is_some() {
                    260.0
                } else {
                    f32::INFINITY
                }));
            }
            if let Some(captured) = captured {
                figure = figure.push(captured);
            }
            story = story.push(
                container(figure)
                    .padding(12)
                    .width(Length::Fill)
                    .style(move |_| theme::fill(t.soft, t.panel_radius)),
            );
        }
        let mut actions = Row::new().spacing(SPACING).align_y(Alignment::Center);
        for (label, message) in status_actions(task) {
            actions = actions.push(small_button(t, label, message));
            if task.status.is_open() && label == "Mark done" {
                actions = actions.push(small_button(
                    t,
                    "Give to someone else",
                    AppMessage::Queue(queue::Message::AssignMenu(task.id)),
                ));
            }
        }
        if has_files(detail) {
            actions = actions.push(folder_button(t));
        }
        actions = actions.push(delete_button(t));
        story = story.push(space().height(2)).push(actions);
        if self.deleting {
            story = story.push(confirm_delete(t, task));
        }
        if let Some(err) = &self.error {
            story = story.push(ui::alert(t, err.as_str(), t.danger));
        }

        let talk =
            column![caption(t, "Conversation"), self.chat(t, task, detail, None)].spacing(SPACING);
        let reply = self.reply_box(t, task, attached);
        if wide {
            row![
                scrollable(story.padding(Padding::ZERO.right(14).bottom(20))).width(Length::Fill),
                column![
                    space().height(30),
                    scrollable(talk.padding(Padding::ZERO.right(14)))
                        .anchor_bottom()
                        .height(Length::Fill),
                    reply
                ]
                .spacing(SPACING)
                .width(440),
            ]
            .spacing(22)
            .padding(Padding::from([0.0, gutter]).bottom(20))
            .into()
        } else {
            column![
                scrollable(
                    column![story, talk]
                        .spacing(24)
                        .padding(Padding::ZERO.right(14).bottom(12))
                )
                .height(Length::Fill),
                reply,
            ]
            .spacing(SPACING)
            .padding(Padding::from([0.0, gutter]).bottom(20))
            .into()
        }
    }

    fn waiting<'a>(&'a self, t: T) -> Element<'a, AppMessage> {
        match &self.error {
            Some(err) => ui::alert(t, format!("Task #{}: {err}", self.id), t.danger).into(),
            None => muted(t, "Loading...").into(),
        }
    }

    /// The user's words.
    fn words<'a>(&'a self, t: T) -> Element<'a, AppMessage> {
        let style = markdown::Style {
            font: theme::REGULAR,
            inline_code_highlight: markdown::Highlight {
                background: t.soft.into(),
                border: border::rounded(4),
            },
            inline_code_color: t.ink,
            inline_code_font: MONO,
            code_block_font: MONO,
            link_color: t.accent_ink,
            ..markdown::Style::from_palette(t.theme().palette())
        };
        markdown::view(
            self.body.items(),
            markdown::Settings::with_text_size(t.size.lead, style),
        )
        .map(|uri| AppMessage::Task(Message::Link(uri)))
    }

    /// The task's own pictures. The comments' stand in the chat.
    fn shots<'a>(&'a self, t: T, detail: &TaskDetail) -> Option<Element<'a, AppMessage>> {
        let mut own = pictures(detail).peekable();
        own.peek()?;
        let mut shots = Column::new().spacing(SPACING);
        let mut unread = Vec::new();
        for picture in own {
            match self.images.iter().find(|(id, _)| *id == picture.id) {
                Some((_, handle)) => {
                    let open = open_file(picture.id);
                    shots = shots.push(chat::picture(t, handle.as_ref(), open));
                }
                // Its bytes did not come.
                None => unread.push(picture),
            }
        }
        Some(shots.push(chat::attached(t, unread, ASKS)).into())
    }

    fn chat<'a>(
        &'a self,
        t: T,
        task: &'a Task,
        detail: &'a TaskDetail,
        opening: Option<Element<'a, AppMessage>>,
    ) -> Element<'a, AppMessage> {
        let (said, fresh) = (&detail.comments, &self.fresh);
        let asked = asked_points(detail);
        // The form shows the open question's points: its comment does not list them too.
        let open = asked.and_then(|(comment, _)| comment);
        let talk = chat::view(t, task, said, fresh, opening, &self.images, open, ASKS);
        match asked {
            Some((_, points)) => {
                let form = self.form.view(t, points, |message| {
                    AppMessage::Task(Message::Form(message))
                });
                column![talk, form].spacing(12).into()
            }
            None => talk,
        }
    }

    /// The points of a question of its own that is answered, to read under its words.
    fn own_points<'a>(&self, t: T, detail: &'a TaskDetail) -> Option<Element<'a, AppMessage>> {
        let points = &detail.task.points;
        (!points.is_empty() && asked_points(detail).is_none()).then(|| choices::listed(t, points))
    }

    fn reply_box<'a>(
        &'a self,
        t: T,
        task: &Task,
        attached: &'a attach::State,
    ) -> Element<'a, AppMessage> {
        let slot = Slot::Task(self.id);
        let asked = task.status == TaskStatus::Blocked;
        let picking = self.detail.as_ref().and_then(asked_points).is_some();
        let left = self.picks().err().unwrap_or(0);
        // The user's comment on a done task gives it back to its agent (plan section 7).
        let reopens = task.status == TaskStatus::Done && task.kind == TaskKind::Task;
        let editor = text_editor(&self.reply)
            .id(REPLY)
            .placeholder(if picking {
                "A comment on the whole, if you have one"
            } else if asked {
                "Your answer to the question"
            } else if reopens {
                "A comment for the agent reopens the task"
            } else {
                "A comment for the agent"
            })
            .on_action(|action| AppMessage::Task(Message::Edit(action)))
            .key_binding(move |press| match press.key.as_ref() {
                Key::Named(Named::Enter) if press.modifiers.command() => {
                    Some(Binding::Custom(AppMessage::Task(Message::Send)))
                }
                // Files and a picture go under the box; words come back to be pasted.
                _ if pastes(&press) => {
                    Some(Binding::Custom(AppMessage::Paste(slot, Pasted::Editor)))
                }
                _ => Binding::from_key_press(press),
            })
            .size(t.size.lead)
            .padding(0)
            .min_height(44)
            .max_height(200)
            .style(t.bare_editor());
        let send = button(ui::small_label(t, if asked { "Answer" } else { "Comment" }))
            .padding(ui::button_padding(t, true))
            .style(t.primary())
            .on_press_maybe(
                (left == 0 && !self.is_answering()).then_some(AppMessage::Task(Message::Send)),
            );
        let hint = muted(
            t,
            match left {
                0 if self.is_answering() => "Sending your answer".to_owned(),
                0 if picking && self.form.is_untouched() => {
                    "Pick in each point, or answer in words".to_owned()
                }
                0 => "Ctrl+Enter sends".to_owned(),
                1 => "1 point left".to_owned(),
                left => format!("{left} points left"),
            },
        );
        let (edge, width, corners) = match t.layout {
            Layout::Lanes => (t.line, 1.0, border::radius(t.panel_radius)),
            // Squared where the user's own bubble would point.
            Layout::RollCall => (t.ink, 1.5, border::radius(14).bottom_right(4)),
        };
        let mut parts = Column::new().spacing(6);
        if let Some(reply_to) = self.reply_to {
            parts = parts.push(
                row![
                    muted(t, format!("Replying to c{reply_to}")),
                    button(ui::icon(Icon::Close, t.size.small).color(t.muted))
                        .padding([0.0, 4.0])
                        .style(t.ghost())
                        .on_press(AppMessage::Task(Message::ReplyTo(None))),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            );
        }
        container(
            parts.push(editor).push(attached.line(t, slot)).push(
                row![attached.clip(t, slot), hint, space::horizontal(), send]
                    .spacing(4)
                    .align_y(Alignment::Center),
            ),
        )
        .padding(Padding::from([10.0, 10.0]).left(12))
        .style(move |_| {
            let edge = attached.edge(t, slot, edge);
            theme::outline(attached.ground(t, slot), edge, width, corners)
        })
        .into()
    }
}

/// The task's own pictures: its images, and among its files the ones too large for an
/// agent to be shown inline, which are pictures to the user all the same.
fn pictures(detail: &TaskDetail) -> impl Iterator<Item = &Attachment> {
    let large = detail.files.iter().filter(|file| drawn(file));
    detail.attachments.iter().chain(large)
}

fn other_files(detail: &TaskDetail) -> impl Iterator<Item = &Attachment> {
    detail.files.iter().filter(|file| !drawn(file))
}

/// A file the app draws as a picture: of no more pixels than it should decode
/// (`Attachment::picture`), and a PNG or a JPEG, the codecs the workspace builds the
/// `image` crate with. Any other stays a line among the files.
fn drawn(file: &Attachment) -> bool {
    file.picture() && matches!(file.image(), Some(ImageType::Png | ImageType::Jpeg))
}

/// The points of the question the task waits on, with the comment that asks them: none
/// for a question of its own.
fn asked_points(detail: &TaskDetail) -> Option<(Option<CommentId>, &[Point])> {
    let task = &detail.task;
    if task.status != TaskStatus::Blocked {
        return None;
    }
    let (asked, points) = match task.kind {
        TaskKind::Question => (None, task.points.as_slice()),
        TaskKind::Task => {
            let mut said = detail.comments.iter().rev();
            let question = said.find(|comment| comment.kind == CommentKind::Question)?;
            (Some(question.id), question.points.as_slice())
        }
    };
    (!points.is_empty()).then_some((asked, points))
}

fn comment(body: String, reply_to: Option<CommentId>) -> NewComment {
    // On a task with a question, the server takes the user's comment as the answer.
    NewComment {
        picks: Vec::new(),
        picks_on: None,
        points: Vec::new(),
        body,
        by: None,
        question: false,
        answer: false,
        reply_to,
        page: None,
        element: None,
        attachments: Vec::new(),
    }
}

/// Ctrl+V in the focused editor, as Iced itself reads the key.
fn pastes(press: &text_editor::KeyPress) -> bool {
    matches!(press.status, text_editor::Status::Focused { .. })
        && press.key.to_latin(press.physical_key) == Some('v')
        && press.modifiers.command()
        && !press.modifiers.alt()
}

/// The clipboard's words for the reply editor, after a paste that brought nothing else.
pub(crate) fn pasted(words: String) -> Message {
    Message::Edit(text_editor::Action::Edit(text_editor::Edit::Paste(
        words.into(),
    )))
}

/// The user's answer to the question a task waits on, given where the question shows.
pub(crate) fn answer(task: TaskId, body: String) -> Action {
    Action::Comment(task, comment(body, None))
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

fn leave<'a>(t: T, label: &'a str) -> Element<'a, AppMessage> {
    button(
        row![
            ui::icon(Icon::Back, t.size.body).color(t.muted),
            ui::body(t, label).color(t.muted)
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding(0)
    .style(t.ghost())
    .on_press(AppMessage::Back)
    .into()
}

fn title<'a>(t: T, task: &'a Task) -> Element<'a, AppMessage> {
    row![
        text(format!("#{}", task.id))
            .size(t.size.title)
            .font(match t.layout {
                Layout::Lanes => theme::REGULAR,
                Layout::RollCall => t.display,
            })
            .color(t.muted),
        text(task.title.as_str())
            .size(t.size.title)
            .font(t.display)
            .color(t.ink)
            .width(Length::Fill),
    ]
    .spacing(t.size.title / 3.0)
    .into()
}

/// "Paul's, waiting for your answer. Filed 20 min ago from Cart."
fn standing(task: &Task) -> String {
    let whose = match (&task.assignee_name, &task.project) {
        (Some(name), _) => format!("{name}'s"),
        (None, Some(project)) => format!("For anyone on {project}"),
        (None, None) => "Nobody's yet".to_owned(),
    };
    let state = match task.status {
        TaskStatus::Blocked => "waiting for your answer",
        TaskStatus::InProgress => "in progress",
        TaskStatus::Queued if task.reopened() => "reopened by your comment",
        TaskStatus::Queued => "queued",
        TaskStatus::Done => "done",
        TaskStatus::Cancelled => "cancelled",
    };
    let mut filed = format!("Filed {}", ago(task.created_at));
    if let Author::Agent { name, .. } = &task.created_by {
        filed.push_str(&format!(" by {name}"));
    }
    match task.context.as_ref() {
        Some(Context::Page(capture)) => {
            if let Some(page) = &capture.page.title {
                filed.push_str(&format!(" from {page}"));
            }
        }
        Some(Context::App(capture)) => filed.push_str(&format!(" in {}", capture.app.name)),
        None => {}
    }
    format!("{whose}, {state}. {filed}.")
}

/// What the user can make of the task: close it, or open it again.
fn status_actions(task: &Task) -> Vec<(&'static str, AppMessage)> {
    let status = |status| AppMessage::Task(Message::Status(status));
    match (task.status.is_open(), task.kind) {
        (true, TaskKind::Task) => vec![
            ("Mark done", status(TaskStatus::Done)),
            ("Cancel task", status(TaskStatus::Cancelled)),
        ],
        // Left unanswered: its agent is not told.
        (true, TaskKind::Question) => vec![("Dismiss", status(TaskStatus::Cancelled))],
        (false, TaskKind::Task) => vec![("Reopen", status(TaskStatus::Queued))],
        // Answered or dismissed, a question is over: its agent asks again.
        (false, TaskKind::Question) => Vec::new(),
    }
}

fn small_button<'a>(t: T, label: &'a str, message: AppMessage) -> Element<'a, AppMessage> {
    button(ui::small_label(t, label))
        .padding(ui::button_padding(t, true))
        .style(t.quiet())
        .on_press(message)
        .into()
}

/// Who the task is for, to change it.
fn assignee<'a>(
    t: T,
    model: &Model,
    task: &Task,
) -> pick_list::PickList<'a, Brief, Vec<Brief>, Brief, AppMessage> {
    let mut choices: Vec<Brief> = target::choices(model).into_iter().map(Brief).collect();
    // A question of its own stays with who asked it.
    if task.kind == TaskKind::Question {
        choices.retain(|choice| {
            matches!(&choice.0, Target::Agent { name, .. } if Some(name) == task.assignee_name.as_ref())
        });
    }
    let current = match (&task.assignee_name, &task.project) {
        (Some(name), _) => choices
            .iter()
            .find(|choice| matches!(&choice.0, Target::Agent { name: n, .. } if n == name))
            .cloned(),
        (None, Some(project)) => Some(Brief(Target::Pool(project.clone()))),
        (None, None) => Some(Brief(Target::Backlog)),
    };
    pick_list(choices, current, |target| {
        AppMessage::Task(Message::Assign(target.0))
    })
    // Shown when the agent is not among the choices: its session ended.
    .placeholder(
        task.assignee_name
            .as_deref()
            .map_or_else(String::new, |name| format!("{name}, session ended")),
    )
    .text_size(t.size.small)
    .padding([4.0, 10.0])
    .style(t.select())
    .menu_style(t.menu())
    .handle(ui::handle(t))
}

fn fact<'a>(t: T, name: &'a str, said: &'a str) -> Element<'a, AppMessage> {
    column![caption(t, name), text(said).size(t.size.lead).color(t.ink)]
        .spacing(2)
        .into()
}

/// The page and element the browser extension captured, or the widget picked in an app,
/// a name and a value per line.
fn captured<'a>(t: T, detail: &'a TaskDetail) -> Option<Column<'a, AppMessage>> {
    let line = |name: &'a str, value: String, mono: bool| {
        let value = text(value).size(t.size.body).color(t.ink);
        row![
            muted(t, name).width(CAPTURE_LABELS),
            if mono {
                value.font(MONO).size(t.size.small)
            } else {
                value
            },
        ]
        .align_y(Alignment::Center)
    };
    let capture = match detail.task.context.as_ref()? {
        Context::Page(capture) => capture,
        Context::App(capture) => return Some(app_lines(capture, line)),
    };
    let mut lines = column![line("Page", capture.page.url.clone(), false)].spacing(3);
    if let Some(element) = &capture.element {
        lines = lines.push(line("Element", element.selector.clone(), true));
        if let Some(name) = element.name.as_ref().or(element.text.as_ref()) {
            lines = lines.push(line("Reads", name.clone(), false));
        }
    }
    for location in &capture.source {
        lines = lines.push(line("Source", location.to_string(), true));
    }
    if !capture.components.is_empty() {
        let chain = capture.components.iter().take(COMPONENTS_SHOWN).cloned();
        lines = lines.push(line("React", chain.collect::<Vec<_>>().join(" in "), false));
    }
    for picked in capture.more.iter().take(MORE_SHOWN) {
        lines = lines.push(line("Also", picked.element.selector.clone(), true));
    }
    if let Some(region) = capture.region {
        let area = format!(
            "{:.0}x{:.0} at {:.0},{:.0}",
            region.width, region.height, region.x, region.y
        );
        lines = lines.push(line("Region", area, false));
    }
    Some(lines)
}

fn app_lines<'a>(
    capture: &AppCapture,
    line: impl Fn(&'a str, String, bool) -> iced::widget::Row<'a, AppMessage>,
) -> Column<'a, AppMessage> {
    let mut app = format!("{}, {}", capture.app.name, capture.app.toolkit);
    if let Some(title) = &capture.app.title {
        app.push_str(&format!(": {title}"));
    }
    let widget = &capture.widget;
    let mut lines = column![
        line("App", app, false),
        line("Widget", widget.to_string(), true)
    ]
    .spacing(3);
    if let Some(words) = widget
        .text
        .clone()
        .or_else(|| (!widget.texts.is_empty()).then(|| widget.texts.join(", ")))
    {
        lines = lines.push(line("Reads", words, false));
    }
    if !widget.ids.is_empty() {
        lines = lines.push(line("Holds", widget.ids.join(", "), true));
    }
    for location in &capture.source {
        lines = lines.push(line("Source", location.to_string(), true));
    }
    let around: Vec<String> = capture
        .path
        .iter()
        .rev()
        .take(AROUND_SHOWN)
        .map(|step| match &step.gist {
            Some(gist) => format!("{step} ({gist})"),
            None => step.to_string(),
        })
        .collect();
    if !around.is_empty() {
        lines = lines.push(line("In", around.join(" in "), false));
    }
    let size = format!(
        "{:.0}x{:.0} at {:.0},{:.0} in a {:.0}x{:.0} window",
        widget.bounds.width,
        widget.bounds.height,
        widget.bounds.x,
        widget.bounds.y,
        capture.window.width,
        capture.window.height
    );
    lines.push(line("Place", size, false))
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
    desktop::open_link(uri.as_str());
}

fn open_file(id: AttachmentId) -> AppMessage {
    AppMessage::Task(Message::OpenFile(id))
}

const ASKS: chat::Asks = chat::Asks {
    reply: |comment| AppMessage::Task(Message::ReplyTo(Some(comment))),
    open: open_file,
    save: |id| AppMessage::Task(Message::SaveFile(id)),
};

/// A comment's attachments that the chat draws as pictures.
fn said_pictures(comment: &Comment) -> impl Iterator<Item = &Attachment> {
    comment.attachments.iter().filter(|file| drawn(file))
}

/// Reads a picture's bytes from the server, for the view to draw.
fn fetch(data: &DataDir, task: TaskId, id: AttachmentId) -> Command<AppMessage> {
    let data = data.clone();
    Command::perform(
        async move {
            let client = link::connect(&data).await?;
            client.attachment_file(id).await.map_err(link::text)
        },
        move |bytes| AppMessage::Task(Message::Image(task, id, bytes)),
    )
}

/// Asks the user where to, and copies the attachment's file there. The dialog does not
/// hold the app, so what went wrong is said by the app, whatever is open by then.
fn save(from: PathBuf, name: String) -> Command<AppMessage> {
    Command::perform(
        async move {
            let Some(to) = portal::save_file("Save the attachment", &name).await? else {
                return Ok(());
            };
            let copied = tokio::task::spawn_blocking(move || std::fs::copy(from, to)).await;
            match copied {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(err)) => Err(format!("Saving {name}: {err}")),
                Err(err) => Err(format!("Saving {name}: {err}")),
            }
        },
        AppMessage::Saved,
    )
}

/// The task's own attachment or a comment's.
fn attachment(detail: &TaskDetail, id: AttachmentId) -> Option<&Attachment> {
    let commented = detail.comments.iter().flat_map(|said| &said.attachments);
    let mut all = detail
        .attachments
        .iter()
        .chain(&detail.files)
        .chain(commented);
    all.find(|attachment| attachment.id == id)
}

/// Whether the task has a folder of files: its own attachments or a comment's.
fn has_files(detail: &TaskDetail) -> bool {
    let commented = detail
        .comments
        .iter()
        .any(|said| !said.attachments.is_empty());
    !detail.attachments.is_empty() || !detail.files.is_empty() || commented
}

/// Opens the task's folder of files in the file manager.
fn folder_button<'a>(t: T) -> Element<'a, AppMessage> {
    icon_button(t, Icon::Folder, "Open data folder", Message::OpenFolder)
}

/// Asks whether the task is to be deleted.
fn delete_button<'a>(t: T) -> Element<'a, AppMessage> {
    icon_button(t, Icon::Bin, "Delete task", Message::AskDelete(true))
}

/// An action shown as its icon, named when the pointer rests on it.
fn icon_button<'a>(t: T, icon: Icon, name: &'a str, message: Message) -> Element<'a, AppMessage> {
    let action = button(ui::icon(icon, 20.0).color(t.muted))
        .padding([1.0, 6.0])
        .style(t.ghost())
        .on_press(AppMessage::Task(message));
    tooltip(
        action,
        container(ui::small_label(t, name)).padding([3.0, 7.0]),
        // Not below: there the name would cover the question Delete asks.
        tooltip::Position::Top,
    )
    .style(move |_| theme::outline(t.soft, t.line, 1.0, t.panel_radius))
    .into()
}

/// Whether the user means to delete the task: nothing brings it back.
fn confirm_delete<'a>(t: T, task: &Task) -> Element<'a, AppMessage> {
    let mut asks = String::from("Delete this task for good, with its comments and files?");
    if task.status == TaskStatus::InProgress
        && let Some(agent) = &task.assignee_name
    {
        asks = format!("{agent} is working on this task. {asks}");
    }
    let delete = button(ui::small_label(t, "Delete"))
        .padding(ui::button_padding(t, true))
        .style(t.dangerous())
        .on_press(AppMessage::Task(Message::Delete));
    let keep = small_button(t, "Keep", AppMessage::Task(Message::AskDelete(false)));
    container(
        row![ui::body(t, asks).width(Length::Fill), delete, keep]
            .spacing(SPACING)
            .align_y(Alignment::Center),
    )
    .padding([8.0, 12.0])
    .width(Length::Fill)
    .style(move |_| theme::fill(t.soft, t.panel_radius))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_tests::detail_with_points;

    fn opened(draft: Option<Draft>) -> State {
        let data = DataDir::at("/nonexistent/tasket");
        let (mut state, _) = State::open(&data, 14, draft, false);
        let detail = Message::Detail(14, Ok(Box::new(detail_with_points())));
        let _ = state.update(detail, &data, &attach::State::default());
        state
    }

    fn pick(state: &mut State, message: choices::Message) {
        let data = DataDir::at("/nonexistent/tasket");
        let _ = state.update(Message::Form(message), &data, &attach::State::default());
    }

    #[test]
    fn the_reply_box_sends_the_picks_once_no_point_is_open() {
        let mut state = opened(None);
        // In words alone, the form is left out of it.
        state.reply = text_editor::Content::with_text("Let us talk first.");
        let words = state.outgoing(false).unwrap();
        assert_eq!(words.body, "Let us talk first.");
        assert!(words.picks.is_empty());

        pick(&mut state, choices::Message::Pick(0, 1));
        assert_eq!(state.picks(), Err(2));
        state.reply = text_editor::Content::with_text("Only on the cart page.");
        assert!(state.outgoing(false).is_none());
        assert_eq!(state.reply.text().trim(), "Only on the cart page.");

        pick(&mut state, choices::Message::Recommended);
        pick(&mut state, choices::Message::Note(2, "Neither.".into()));
        let answer = state.outgoing(false).unwrap();
        assert_eq!(answer.body, "Only on the cart page.");
        let picked: Vec<_> = answer
            .picks
            .iter()
            .map(|pick| (pick.point, pick.options.as_slice(), pick.note.as_str()))
            .collect();
        assert_eq!(
            picked,
            [
                (0, &[0][..], ""),
                (1, &[0, 1][..], ""),
                (2, &[][..], "Neither.")
            ]
        );
        assert_eq!(answer.picks_on, Some(1));
        // On its way, the picks are not changed and the box sends nothing that could
        // overtake them.
        pick(&mut state, choices::Message::Pick(0, 1));
        state.reply = text_editor::Content::with_text("And the footer?");
        assert!(state.outgoing(false).is_none());
        // Another comment's failure does not send them again.
        state.give_back(comment(String::new(), None));
        assert!(state.outgoing(false).is_none());
        // The task closed with the answer under way: its failure finds the picks there.
        let (_, mut draft) = state.into_draft().unwrap();
        draft.give_back(answer.clone());
        let mut state = opened(Some(draft));
        let again = state.outgoing(false).unwrap();
        assert_eq!(again.body, "And the footer?");
        assert_eq!(again.picks[0].options, [0]);
        // Failed with the task open, they go again as well.
        state.give_back(again);
        assert_eq!(state.outgoing(false).unwrap().picks.len(), 3);
    }

    #[test]
    fn picks_left_unsent_are_kept_for_when_the_task_opens_again() {
        let mut state = opened(None);
        pick(&mut state, choices::Message::Pick(1, 2));
        let (task, draft) = state.into_draft().unwrap();
        assert_eq!(task, 14);
        assert!(draft.reply.is_empty());
        let mut state = opened(Some(draft));
        assert_eq!(state.picks(), Err(2));
        pick(&mut state, choices::Message::Pick(0, 0));
        pick(&mut state, choices::Message::Pick(2, 1));
        assert_eq!(state.picks().unwrap()[1].options, [2]);
        // Closed again before its detail came, the task keeps them all the same.
        let (_, draft) = state.into_draft().unwrap();
        let data = DataDir::at("/nonexistent/tasket");
        let (unloaded, _) = State::open(&data, 14, Some(draft), false);
        let (_, draft) = unloaded.into_draft().unwrap();
        assert_eq!(opened(Some(draft)).picks().unwrap().len(), 3);
    }
}

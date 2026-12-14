//! The app as Iced's Elm-style program: its state, messages, keyboard and window.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use iced::keyboard::{self, Key, key::Named};
use iced::widget::{center, container, opaque, stack};
use iced::{Color, Element, Length, Size, Subscription, Task, Theme, system, window};
use tasket_client::StreamItem;
use tasket_types::paths::DataDir;
use tasket_types::{
    AgentId, AgentPatch, AppId, AppPick, Change, NewComment, NewTask, TaskId, TaskPatch,
};

use crate::attach::{self, Slot, Waiting};
use crate::host::Host;
use crate::link::{self, Signal};
use crate::model::{Lane, Load, Model, Show, Snapshot};
use crate::theme::{self, Appearance, Layout, T};
use crate::{agents, apps, clip, integrations, lanes, prefs, queue, roll, settings, task, update};

pub(crate) struct App {
    data: DataDir,
    window: Option<window::Id>,
    /// Set while the window closes to open again: on Wayland that is the only way to
    /// bring it forward (plan section 10, One instance).
    reopening: bool,
    /// A pick came in: the new task's box takes the keyboard once the window is open
    /// again.
    type_when_open: bool,
    /// Whether the desktop is in its dark mode, which `appearance` may overrule.
    system_dark: bool,
    appearance: Appearance,
    layout: Layout,
    /// The window's size: a task shows beside its list only where both fit.
    size: Size,
    model: Model,
    screen: Screen,
    queue: queue::State,
    agents: agents::State,
    integrations: integrations::State,
    settings: settings::State,
    update: update::State,
    /// The task that is open, over or beside the screen it was opened from.
    task: Option<task::State>,
    /// Replies typed on a task and not sent: kept while the user is elsewhere, and typed
    /// where Roll call shows a question.
    drafts: HashMap<TaskId, task::Draft>,
    /// The files that wait under the boxes.
    attached: attach::State,
    /// The apps with tasket-probe that the user can pick in.
    apps: apps::State,
    connection: Connection,
    /// The last request that failed, until one succeeds.
    problem: Option<String>,
    /// The box that was not sent as its paste was still read, until that read is through.
    unsent: Option<Slot>,
    /// Requests under way. Closing the window ends the app once they are through, so a
    /// task added just before is not lost.
    pending: usize,
    /// The user closed the window while requests or an install were under way.
    closing: bool,
    /// The new build of an update starts once this app ends, so it ends even when another
    /// start asks for its window.
    leaving: bool,
    #[cfg(feature = "tasket")]
    probe: tasket_probe::Probe,
}

enum Connection {
    Connecting,
    Online,
    Lost(String),
}

/// What the window shows under an open task. Lanes has no screen of the agents: they are
/// its rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Queue,
    Agents,
    Integrations,
    Settings,
}

/// How the app stands with the server, for where a layout says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Link {
    Online,
    Connecting,
    Offline,
}

/// What a layout draws from.
#[derive(Clone, Copy)]
pub(crate) struct Frame<'a> {
    pub(crate) t: T,
    /// The window's width.
    pub(crate) width: f32,
    pub(crate) model: &'a Model,
    loaded: bool,
    /// Why no server answers.
    lost: Option<&'a str>,
    pub(crate) link: Link,
    pub(crate) screen: Screen,
    pub(crate) queue: &'a queue::State,
    pub(crate) agents: &'a agents::State,
    pub(crate) integrations: &'a integrations::State,
    pub(crate) settings: &'a settings::State,
    pub(crate) appearance: Appearance,
    pub(crate) task: Option<&'a task::State>,
    pub(crate) drafts: &'a HashMap<TaskId, task::Draft>,
    pub(crate) attached: &'a attach::State,
    pub(crate) apps: &'a apps::State,
    /// The last request that failed.
    pub(crate) problem: Option<&'a str>,
}

impl Frame<'_> {
    /// What to say in place of the queue while it is not there yet.
    pub(crate) fn waiting(&self) -> Option<String> {
        (!self.loaded).then(|| match self.lost {
            Some(err) => format!("Waiting for the Tasket server: {err}"),
            None => "Loading...".to_owned(),
        })
    }
}

/// The box a paste came from, for when the clipboard holds words after all.
#[derive(Debug, Clone)]
pub(crate) enum Pasted {
    /// A box of one line, as it reads with the clipboard's words in.
    Line(String),
    /// The reply editor, which is handed the words.
    Editor,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    WindowOpened,
    WindowClosed,
    Resized(Size),
    /// Redraws the view, so "seen 2 min ago" moves on with the clock.
    Tick,
    Mode(iced::theme::Mode),
    /// The user chose the light or the dark colours, or the desktop's again.
    Appearance(Appearance),
    Layout(Layout),
    Stream(Signal),
    Loaded(Load, Result<Snapshot, String>),
    /// A request went through.
    Done,
    /// A request failed: the error shows at the bottom of the window, and what the user
    /// typed for it goes back where they typed it, with the files it took along.
    Failed(Action, Vec<Waiting>, String),
    Key(Shortcut),
    Show(Screen),
    /// Shows a lane of the queue.
    Lane(Lane),
    Open(TaskId),
    /// Opens a task with the keyboard in its reply box.
    Answer(TaskId),
    /// Closes the open task.
    Back,
    /// A reply typed where Roll call shows the question.
    Reply(TaskId, String),
    SendReply(TaskId),
    Act(Action),
    Queue(queue::Message),
    Task(task::Message),
    Agents(agents::Message),
    Integrations(integrations::Message),
    Settings(settings::Message),
    Update(update::Message),
    Attach(attach::Message),
    /// A file was saved where the user said, or why it was not.
    Saved(Result<(), String>),
    /// Ctrl+V in a box: what the clipboard holds beside words goes under the box.
    Paste(Slot, Pasted),
    /// What the clipboard held, and the box's line as it read when it was asked.
    Pasted(Slot, Pasted, String, Result<clip::Held, String>),
    /// Files are dragged over the window, or no longer, which only X11 tells of.
    Hovered(bool),
    /// A file dropped on the window, which only X11 tells of.
    Dropped(PathBuf),
    /// Ends the app, once Tasket is removed from the computer.
    Quit,
    /// Ends the app once the requests under way are through: the new build of an update
    /// waits for it.
    Leave,
    #[cfg(feature = "tasket")]
    Probe(tasket_probe::Message),
}

/// What the views ask of the server. A new task and a comment take the files that wait
/// under their box with them.
#[derive(Debug, Clone)]
pub(crate) enum Action {
    Create(Box<NewTask>),
    Patch(TaskId, TaskPatch),
    Comment(TaskId, NewComment),
    /// The user has the task's discussion in view.
    Seen(TaskId),
    PatchAgent(AgentId, AgentPatch),
    Forget(AgentId),
    /// For good, with its comments and its files.
    Delete(TaskId),
    /// Asks an app with tasket-probe to let the user pick a widget in it.
    PickIn(AppId),
}

/// The keys of plan section 10, Keyboard first, as they reach the screen in view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shortcut {
    Down,
    Up,
    MoveUp,
    MoveDown,
    Enter,
    New,
    Comment,
    Assign,
    Pause,
    Escape,
    /// Switches to the other layout.
    Layout,
    Screen(Screen),
}

/// Wide enough for Lanes to show a task beside its list.
const WINDOW: Size = Size::new(1240.0, 800.0);
const LOAD_RETRY: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_secs(30);
const CODE_TICK: Duration = Duration::from_secs(1);
/// Said of a box that was not sent as its paste was still read.
const STILL_READ: &str = "The clipboard is still being read: send again in a moment.";

impl App {
    /// `host` checks and installs the integrations, or says why it cannot.
    pub(crate) fn boot(data: DataDir, host: Result<Host, String>) -> (Self, Task<Message>) {
        let (id, opened) = open_window();
        let layout = prefs::layout(&data);
        let mut queue = queue::State::default();
        queue.arrange(layout);
        let mut app = Self {
            window: Some(id),
            reopening: false,
            type_when_open: false,
            system_dark: false,
            appearance: prefs::theme(&data),
            layout,
            size: WINDOW,
            model: Model::default(),
            screen: Screen::Queue,
            queue,
            agents: agents::State::default(),
            integrations: integrations::State::new(host, data.clone()),
            settings: settings::State::default(),
            update: update::State::new(update::Running::current(), data.path().to_owned()),
            data,
            task: None,
            connection: Connection::Connecting,
            drafts: HashMap::new(),
            attached: attach::State::default(),
            apps: apps::State::default(),
            problem: None,
            unsent: None,
            pending: 0,
            closing: false,
            leaving: false,
            #[cfg(feature = "tasket")]
            probe: tasket_probe::Probe::new(),
        };
        let check = app.integrations.check();
        let look = app.update.check();
        (
            app,
            Task::batch([
                opened.map(|_| Message::WindowOpened),
                system::theme().map(Message::Mode),
                check,
                look,
            ]),
        )
    }

    pub(crate) fn title(&self, _window: window::Id) -> String {
        match self.model.questions() {
            0 => "Tasket".into(),
            1 => "Tasket: 1 question".into(),
            many => format!("Tasket: {many} questions"),
        }
    }

    pub(crate) fn theme(&self, _window: window::Id) -> Theme {
        self.tokens().theme()
    }

    fn tokens(&self) -> T {
        self.layout
            .tokens(self.appearance.is_dark(self.system_dark))
    }

    #[cfg(test)]
    pub(crate) fn size(&self) -> Size {
        self.size
    }

    /// The task the keys act on.
    #[cfg(test)]
    pub(crate) fn selected(&self) -> Option<TaskId> {
        self.queue.selected()
    }

    pub(crate) fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            window::close_events().map(|_| Message::WindowClosed),
            window::resize_events().map(|(_, size)| Message::Resized(size)),
            system::theme_changes().map(Message::Mode),
            keyboard::listen().filter_map(shortcut),
            iced::event::listen_with(dragged),
            iced::time::every(TICK).map(|_| Message::Tick),
        ];
        if self.attached.is_hovered() {
            subscriptions.push(iced::event::listen_with(pointed));
        }
        // Once Tasket is removed there is no server to wait for.
        if !self.integrations.is_removed() {
            subscriptions.push(link::events(&self.data).map(Message::Stream));
        }
        if self.update.enabled() {
            subscriptions.push(
                iced::time::every(update::EVERY).map(|_| Message::Update(update::Message::Check)),
            );
        }
        // So that a pairing code is taken down as it expires, or once it is used.
        if self.integrations.code_live() {
            subscriptions.push(iced::time::every(CODE_TICK).map(|_| Message::Tick));
        }
        #[cfg(feature = "tasket")]
        subscriptions.push(self.probe.subscription().map(Message::Probe));
        Subscription::batch(subscriptions)
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<Message> {
        // A window that closes hears no more of the files that were over it.
        if matches!(message, Message::WindowClosed) {
            self.attached.hover_ended();
        }
        let task = self.handle(message);
        // What happens while files are over the window may move where a drop puts them:
        // a task that is deleted, a list that arrives.
        self.attached.retarget(self.landing());
        task
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        if let Some(slot) = self.sent_from(&message)
            && self.attached.is_pasting(slot)
        {
            // Sent now, the box would go without what was pasted, which would then
            // wait under it for whatever it sends next.
            self.unsent = Some(slot);
            return Task::none();
        }
        match message {
            // A tiling desktop may have given it another size than asked for.
            Message::WindowOpened => {
                let size = match self.window {
                    Some(id) => window::size(id).map(Message::Resized),
                    None => Task::none(),
                };
                if !std::mem::take(&mut self.type_when_open) {
                    return size;
                }
                Task::batch([size, iced::widget::operation::focus(queue::QUICK_ADD)])
            }
            Message::Resized(size) => {
                self.size = size;
                Task::none()
            }
            Message::Tick => self.integrations.tick(),
            Message::WindowClosed if self.reopening => {
                self.reopening = false;
                let (id, opened) = open_window();
                self.window = Some(id);
                opened.map(|_| Message::WindowOpened)
            }
            // The user closed it: the app ends, the server goes on.
            Message::WindowClosed => {
                self.window = None;
                if self.is_idle() {
                    return iced::exit();
                }
                self.closing = true;
                Task::none()
            }
            Message::Mode(mode) => {
                self.system_dark = mode == iced::theme::Mode::Dark;
                Task::none()
            }
            Message::Appearance(appearance) => {
                if appearance != self.appearance {
                    self.appearance = appearance;
                    prefs::keep_theme(&self.data, appearance);
                }
                Task::none()
            }
            Message::Key(Shortcut::Layout) => self.arrange(self.layout.other()),
            Message::Layout(layout) => self.arrange(layout),
            Message::Stream(signal) => self.stream(signal),
            Message::Loaded(load, Ok(snapshot)) => {
                if self.model.is_current(load) {
                    self.problem = None;
                }
                self.model.finish_load(load, snapshot);
                self.drop_deleted();
                Task::none()
            }
            Message::Loaded(load, Err(err)) if self.model.is_current(load) => {
                self.problem = Some(format!("Loading the queue: {err}"));
                let data = self.data.clone();
                let load = self.model.start_load();
                Task::perform(
                    async move {
                        tokio::time::sleep(LOAD_RETRY).await;
                        link::load(data).await
                    },
                    move |snapshot| Message::Loaded(load, snapshot),
                )
            }
            // A later load is under way already.
            Message::Loaded(_, Err(_)) => Task::none(),
            Message::Done => {
                self.problem = None;
                self.finished()
            }
            // Asked twice, the task went with the first: that is no problem to show.
            Message::Failed(Action::Delete(id), ..) if self.model.task(id).is_none() => {
                self.finished()
            }
            Message::Failed(action, files, err) => {
                self.problem = Some(err);
                self.give_back(action, files);
                self.finished()
            }
            Message::Key(Shortcut::Screen(screen)) | Message::Show(screen) => self.show(screen),
            Message::Key(key) => self.key(key),
            Message::Lane(lane) => {
                let shown = self.show(Screen::Queue);
                self.queue.set_lane(lane);
                shown
            }
            Message::Open(id) => self.open(id, false),
            Message::Answer(id) => self.open(id, true),
            Message::Back => {
                self.close_task();
                Task::none()
            }
            Message::Reply(id, reply) => {
                let draft = self.drafts.entry(id).or_default();
                draft.reply = reply;
                // A space typed first is kept: the field shows what the draft holds.
                if draft.reply.is_empty() && draft.is_empty() {
                    self.drafts.remove(&id);
                }
                Task::none()
            }
            Message::SendReply(id) => {
                let reply = self.drafts.remove(&id).unwrap_or_default().reply;
                // An answer may be its files alone.
                if reply.trim().is_empty() && !self.attached.has(Slot::Task(id)) {
                    return Task::none();
                }
                Task::done(Message::Act(task::answer(id, reply.trim().to_owned())))
            }
            Message::Attach(message) => {
                let chosen_for = match &message {
                    attach::Message::Chosen(Slot::Task(id), _) => Some(*id),
                    _ => None,
                };
                let outcome = self.attached.update(message);
                // Deleted while the dialog was open: nothing is left to attach to.
                if let Some(id) = chosen_for.filter(|id| self.model.task(*id).is_none()) {
                    self.attached.take(Slot::Task(id));
                }
                outcome.unwrap_or_else(|refused| {
                    self.problem = Some(refused);
                    Task::none()
                })
            }
            Message::Saved(saved) => {
                if let Err(err) = saved {
                    self.problem = Some(err);
                }
                Task::none()
            }
            Message::Paste(slot, pasted) => {
                let before = self.line(slot);
                // The words go in at once, as they always did; what else the clipboard
                // holds is read beside the thread that draws.
                let worded = match &pasted {
                    Pasted::Line(line) => self.set_line(slot, line.clone()),
                    Pasted::Editor => Task::none(),
                };
                if !self.attached.pastes(slot) {
                    return worded;
                }
                let read = async {
                    let read = tokio::task::spawn_blocking(clip::read).await;
                    read.unwrap_or_else(|err| Err(format!("Reading the clipboard: {err}")))
                };
                let read = Task::perform(read, move |held| {
                    Message::Pasted(slot, pasted.clone(), before.clone(), held)
                });
                Task::batch([worded, read])
            }
            Message::Pasted(slot, pasted, before, held) => {
                let files = matches!(held, Ok(clip::Held::Files(_)));
                let words = self.attached.pasted(slot, held);
                if self.unsent == Some(slot) {
                    self.unsent = None;
                }
                // Deleted while the clipboard was read: nothing is left to attach to.
                if let Slot::Task(id) = slot
                    && self.model.task(id).is_none()
                {
                    self.attached.take(slot);
                    return Task::none();
                }
                let open = self.task.as_ref().map(|task| Slot::Task(task.id()));
                let pasted = match pasted {
                    // A file manager puts the paths of copied files there as words too:
                    // they come out again, unless the line was typed in since.
                    Pasted::Line(line) if files && self.line(slot) == line => {
                        self.set_line(slot, before)
                    }
                    Pasted::Line(_) => Task::none(),
                    // The editor waits for the read, as it has no way to take words back.
                    // Another task opened since has another editor.
                    Pasted::Editor if words == Ok(true) && open == Some(slot) => {
                        iced::clipboard::read()
                            .and_then(|words| Task::done(Message::Task(task::pasted(words))))
                    }
                    Pasted::Editor => Task::none(),
                };
                if let Err(refused) = words {
                    self.problem = Some(refused);
                }
                pasted
            }
            Message::Hovered(true) => {
                self.attached.hover(self.landing());
                Task::none()
            }
            Message::Hovered(false) => {
                self.attached.hover_ended();
                Task::none()
            }
            Message::Dropped(file) => {
                self.attached.hover_ended();
                let Some(slot) = self.landing() else {
                    let nowhere = "No box on this screen takes a dropped file";
                    let instead = "drop it on an open task, or where a new task is added";
                    self.problem = Some(format!("{nowhere}: {instead}."));
                    return Task::none();
                };
                if let Err(refused) = self.attached.dropped(slot, file) {
                    self.problem = Some(refused);
                }
                Task::none()
            }
            Message::Act(action) => {
                self.pending += 1;
                // What waits under a box goes with what the box sends.
                let files = match &action {
                    Action::Create(_) => self.attached.take(Slot::New),
                    Action::Comment(id, _) => self.attached.take(Slot::Task(*id)),
                    _ => Vec::new(),
                };
                let data = self.data.clone();
                let sent = (action.clone(), files.clone());
                Task::perform(run(data, action, files), move |outcome| match outcome {
                    Ok(()) => Message::Done,
                    Err(err) => Message::Failed(sent.0, sent.1, err),
                })
            }
            Message::Queue(message) => {
                // Open and Closed are lists of the queue: they show in place of whatever
                // is in view.
                let shown = if matches!(message, queue::Message::Show(_)) {
                    self.show(Screen::Queue)
                } else {
                    Task::none()
                };
                Task::batch([shown, self.queue.update(message, &self.model)])
            }
            Message::Agents(message) => self.agents.update(message, &self.model),
            Message::Integrations(message) => {
                let task = self.integrations.update(message);
                if self.closing && self.is_idle() {
                    return iced::exit();
                }
                task
            }
            Message::Settings(message) => {
                let task = self.settings.update(message, &self.data);
                if self.closing && self.is_idle() {
                    return iced::exit();
                }
                task
            }
            Message::Task(message) => match &mut self.task {
                Some(task) => task.update(message, &self.data, &self.attached),
                None => Task::none(),
            },
            Message::Update(message) => {
                let task = self.update.update(message);
                if self.closing && self.is_idle() {
                    return iced::exit();
                }
                task
            }
            Message::Quit => iced::exit(),
            // Without a window, so that nothing new starts while the requests under way
            // finish and the new app waits.
            Message::Leave => {
                self.leaving = true;
                // A forward that came just before would open the window again.
                self.reopening = false;
                match self.window {
                    _ if self.is_idle() => iced::exit(),
                    Some(id) => window::close(id),
                    None => {
                        self.closing = true;
                        Task::none()
                    }
                }
            }
            #[cfg(feature = "tasket")]
            Message::Probe(message) => self.probe.update(message).map(Message::Probe),
        }
    }

    fn finished(&mut self) -> Task<Message> {
        self.pending = self.pending.saturating_sub(1);
        if self.closing && self.is_idle() {
            return iced::exit();
        }
        Task::none()
    }

    fn is_idle(&self) -> bool {
        self.pending == 0
            && !self.integrations.is_applying()
            && !self.update.is_busy()
            && !self.settings.is_saving()
    }

    /// What the user typed for a request that failed, back in its field unless they
    /// have typed something new there since.
    fn give_back(&mut self, action: Action, files: Vec<Waiting>) {
        match action {
            Action::Create(task) => {
                let task = *task;
                self.queue.give_back(task.body, task.context);
                self.attached.give_back(Slot::New, files);
            }
            // Deleted meanwhile: nothing is left to say it on.
            Action::Comment(id, _) if self.model.task(id).is_none() => {}
            Action::Comment(id, comment) => {
                self.attached.give_back(Slot::Task(id), files);
                match &mut self.task {
                    Some(task) if task.id() == id => task.give_back(comment),
                    _ => {
                        let draft = self.drafts.entry(id).or_default();
                        draft.give_back(comment);
                        if draft.is_empty() {
                            self.drafts.remove(&id);
                        }
                    }
                }
            }
            Action::PatchAgent(
                id,
                AgentPatch {
                    name: Some(name), ..
                },
            ) => self.agents.give_back(id, name),
            Action::Patch(..)
            | Action::Seen(_)
            | Action::PatchAgent(..)
            | Action::Forget(_)
            | Action::Delete(_)
            | Action::PickIn(_) => {}
        }
    }

    /// A load takes the place of the events the app missed, a task's deletion among them:
    /// what the app holds of a task the model lacks goes too.
    fn drop_deleted(&mut self) {
        if !self.model.is_loaded() || self.model.is_loading() {
            return;
        }
        let held = self.task.iter().map(task::State::id);
        let gone: Vec<TaskId> = held
            .chain(self.drafts.keys().copied())
            .chain(self.queue.selected())
            .filter(|id| self.model.task(*id).is_none())
            .collect();
        for id in gone {
            self.deleted(id);
        }
    }

    /// The task is gone: so is its view, and what the user had typed for it.
    fn deleted(&mut self, id: TaskId) {
        if self.task.as_ref().is_some_and(|task| task.id() == id) {
            self.task = None;
        }
        self.drafts.remove(&id);
        self.attached.take(Slot::Task(id));
        self.queue.deleted(id);
    }

    /// Leaves the open task, keeping a reply typed there for when it opens again: Esc
    /// in the reply box both leaves the box and goes back.
    fn close_task(&mut self) {
        if let Some((id, draft)) = self.task.take().and_then(task::State::into_draft) {
            self.drafts.insert(id, draft);
        }
    }

    fn show(&mut self, screen: Screen) -> Task<Message> {
        // Lanes lists the agents in its rail.
        let screen = match (screen, self.layout) {
            // Already there: the task beside the list stays open.
            (Screen::Agents, Layout::Lanes) if self.screen == Screen::Queue => {
                return Task::none();
            }
            (Screen::Agents, Layout::Lanes) => Screen::Queue,
            _ => screen,
        };
        // Coming to the integrations checks again: the user may have changed something in
        // a terminal meanwhile.
        let check = match screen {
            _ if self.screen == screen => Task::none(),
            Screen::Integrations => self.integrations.check(),
            // The server's settings may have changed since the page was last in view.
            Screen::Settings => self.settings.read(&self.data),
            Screen::Queue | Screen::Agents => Task::none(),
        };
        self.close_task();
        self.screen = screen;
        check
    }

    /// Switches the layout and remembers it. What is open stays open.
    fn arrange(&mut self, layout: Layout) -> Task<Message> {
        if layout == self.layout {
            return Task::none();
        }
        self.layout = layout;
        self.queue.arrange(layout);
        if layout == Layout::Lanes && self.screen == Screen::Agents {
            self.screen = Screen::Queue;
        }
        prefs::keep_layout(&self.data, layout);
        Task::none()
    }

    fn open(&mut self, id: TaskId, answering: bool) -> Task<Message> {
        self.queue.select(id);
        if let Some(task) = &mut self.task
            && task.id() == id
        {
            return if answering {
                task.answer()
            } else {
                Task::none()
            };
        }
        self.close_task();
        let draft = self.drafts.remove(&id);
        let (state, load) = task::State::open(&self.data, id, draft, answering);
        self.task = Some(state);
        load
    }

    /// Whether the open task shows beside its list, which then keeps the keys that move
    /// in it.
    fn task_is_beside(&self) -> bool {
        self.layout == Layout::Lanes
            && self.screen == Screen::Queue
            && self.size.width >= lanes::BESIDE
    }

    fn key(&mut self, key: Shortcut) -> Task<Message> {
        if self.queue.is_assigning() {
            return self.queue.key(key, &self.model);
        }
        let beside = self.task_is_beside();
        match (&mut self.task, self.screen) {
            (_, Screen::Integrations | Screen::Settings) => Task::none(),
            (Some(_), _) if key == Shortcut::Escape => {
                if beside {
                    let _ = self.queue.key(key, &self.model);
                }
                Task::done(Message::Back)
            }
            (Some(task), _) if !beside || key == Shortcut::Comment => task.key(key, &self.model),
            (Some(task), _) => {
                let open = task.id();
                let moved = self.queue.key(key, &self.model);
                // The pane follows the selection.
                match self.queue.selected() {
                    Some(selected) if selected != open => {
                        Task::batch([moved, Task::done(Message::Open(selected))])
                    }
                    _ => moved,
                }
            }
            (None, Screen::Queue) => self.queue.key(key, &self.model),
            (None, Screen::Agents) => self.agents.key(key, &self.model),
        }
    }

    fn stream(&mut self, signal: Signal) -> Task<Message> {
        match signal {
            Signal::Item(StreamItem::Ready(_)) => {
                self.connection = Connection::Online;
                if self.model.is_loaded() || self.model.is_loading() {
                    // Resumed: the stream replayed what was missed.
                    return Task::none();
                }
                self.load()
            }
            Signal::Item(StreamItem::Reload(_)) => {
                self.connection = Connection::Online;
                let task = self.task.as_ref().map(|task| task.reload(&self.data));
                Task::batch([self.load()].into_iter().chain(task))
            }
            Signal::Item(StreamItem::Change(event)) => {
                let seen = match &mut self.task {
                    Some(task) => task.on_change(&event.change, &self.data),
                    None => Task::none(),
                };
                match &event.change {
                    Change::AgentForgotten { agent } => {
                        self.agents.forgotten(*agent);
                        self.queue.forgotten(*agent);
                    }
                    Change::TaskDeleted { task } => self.deleted(*task),
                    _ => {}
                }
                self.model.apply(event.change);
                seen
            }
            Signal::Item(StreamItem::Focus) => self.forward(),
            Signal::Item(StreamItem::Apps(apps)) => {
                self.apps.set(apps);
                Task::none()
            }
            Signal::Item(StreamItem::Picked(pick)) => self.picked(*pick),
            Signal::Lost(err) => {
                self.connection = Connection::Lost(err);
                self.apps.clear();
                Task::none()
            }
        }
    }

    /// Brings the window forward, for another start of the app or for a pick.
    fn forward(&mut self) -> Task<Message> {
        // A start that gave up waiting for this one: it ends all the same.
        if self.leaving {
            return Task::none();
        }
        match self.window {
            Some(id) => {
                self.reopening = true;
                window::close(id)
            }
            // Closed while a request finished, and asked for again: it stays.
            None => {
                self.closing = false;
                let (id, opened) = open_window();
                self.window = Some(id);
                opened.map(|_| Message::WindowOpened)
            }
        }
    }

    /// The user picked a widget in an app: the box of a new task shows it with its
    /// screenshot, in a window brought forward for the user to say what to change.
    fn picked(&mut self, pick: AppPick) -> Task<Message> {
        if self.leaving {
            return Task::none();
        }
        self.queue.pick(pick.capture);
        self.attached.uploaded(Slot::New, &pick.attachments);
        self.close_task();
        let shown = self.show(Screen::Queue);
        // Roll call's list of closed tasks has no box for a new one.
        let open = self
            .queue
            .update(queue::Message::Show(Show::Open), &self.model);
        self.type_when_open = true;
        Task::batch([shown, open, self.forward()])
    }

    fn load(&mut self) -> Task<Message> {
        let load = self.model.start_load();
        Task::perform(link::load(self.data.clone()), move |snapshot| {
            Message::Loaded(load, snapshot)
        })
    }

    /// The box a message sends, if it sends one.
    fn sent_from(&self, message: &Message) -> Option<Slot> {
        match message {
            Message::Queue(queue::Message::Add) => Some(Slot::New),
            Message::SendReply(id) => Some(Slot::Task(*id)),
            Message::Task(task::Message::Send) => {
                self.task.as_ref().map(|task| Slot::Task(task.id()))
            }
            _ => None,
        }
    }

    fn set_line(&mut self, slot: Slot, line: String) -> Task<Message> {
        match slot {
            Slot::New => self.handle(Message::Queue(queue::Message::Draft(line))),
            Slot::Task(id) => self.handle(Message::Reply(id, line)),
        }
    }

    /// What a box of one line reads now: the new task's, or Roll call's answer to a task.
    fn line(&self, slot: Slot) -> String {
        match slot {
            Slot::New => self.queue.draft().to_owned(),
            Slot::Task(id) => self
                .drafts
                .get(&id)
                .map_or_else(String::new, |draft| draft.reply.clone()),
        }
    }

    /// The box a dropped file goes under: the open task's reply box, else the box of a
    /// new task where the screen shows one. Roll call's Done has none, and neither has a
    /// list or a task that is not there yet.
    fn landing(&self) -> Option<Slot> {
        match &self.task {
            Some(task) => task.is_loaded().then(|| Slot::Task(task.id())),
            None => {
                let listed = self.layout == Layout::Lanes || self.queue.filter().show == Show::Open;
                let shown = self.screen == Screen::Queue && self.model.is_loaded();
                (shown && listed).then_some(Slot::New)
            }
        }
    }

    pub(crate) fn view(&self, _window: window::Id) -> Element<'_, Message> {
        let content = self.window_view();
        #[cfg(feature = "tasket")]
        let content = self.probe.wrap(content, Message::Probe);
        content
    }

    fn window_view(&self) -> Element<'_, Message> {
        let t = self.tokens();
        if let Some(removed) = self.integrations.removed_view(t) {
            return paper(t, removed).into();
        }
        let frame = Frame {
            t,
            width: self.size.width,
            model: &self.model,
            loaded: self.model.is_loaded(),
            lost: match &self.connection {
                Connection::Lost(err) => Some(err.as_str()),
                Connection::Connecting | Connection::Online => None,
            },
            link: match &self.connection {
                Connection::Online => Link::Online,
                Connection::Connecting => Link::Connecting,
                Connection::Lost(_) => Link::Offline,
            },
            screen: self.screen,
            queue: &self.queue,
            agents: &self.agents,
            integrations: &self.integrations,
            settings: &self.settings,
            appearance: self.appearance,
            task: self.task.as_ref(),
            drafts: &self.drafts,
            attached: &self.attached,
            apps: &self.apps,
            problem: self.unsent.map(|_| STILL_READ).or(self.problem.as_deref()),
        };
        let mut notices = Vec::new();
        notices.extend(self.update.banner(t, self.is_idle()));
        if self.screen != Screen::Integrations {
            notices.extend(self.integrations.banner(t));
        }
        let page = paper(
            t,
            match self.layout {
                Layout::Lanes => lanes::view(frame, notices),
                Layout::RollCall => roll::view(frame, notices),
            },
        );
        // The toast lets the pointer through to the page under it.
        let mut layers = stack![page];
        if let Some(toast) = self.integrations.toast(t) {
            layers = layers.push(
                container(toast)
                    .padding(24)
                    .center_x(Length::Fill)
                    .align_bottom(Length::Fill),
            );
        }
        if let Some(menu) = self.queue.assign_menu(t, &self.model) {
            layers = layers.push(opaque(center(menu).style(move |_| container::Style {
                background: Some(Color { a: 0.55, ..t.paper }.into()),
                ..container::Style::default()
            })));
        }
        if let Some(note) = self.attached.drop_note(t) {
            // In the middle, clear of the boxes it points to at the window's top and bottom.
            layers = layers.push(center(note));
        }
        layers.into()
    }
}

/// The window's ground, under everything.
fn paper<'a>(t: T, page: Element<'a, Message>) -> container::Container<'a, Message> {
    container(page)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            text_color: Some(t.ink),
            ..theme::fill(t.paper, 0.0)
        })
}

fn open_window() -> (window::Id, Task<window::Id>) {
    window::open(window::Settings {
        size: WINDOW,
        min_size: Some(Size::new(720.0, 480.0)),
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: tasket_types::APP_ID.to_owned(),
            ..Default::default()
        },
        ..window::Settings::default()
    })
}

fn shortcut(event: keyboard::Event) -> Option<Message> {
    let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
        return None;
    };
    // Ctrl and Super combinations are the desktop's and the text fields'.
    if modifiers.control() || modifiers.logo() {
        return None;
    }
    let alt = modifiers.alt();
    let key = match key.as_ref() {
        Key::Named(Named::ArrowDown) if alt => Shortcut::MoveDown,
        Key::Named(Named::ArrowUp) if alt => Shortcut::MoveUp,
        Key::Named(Named::ArrowDown) => Shortcut::Down,
        Key::Named(Named::ArrowUp) => Shortcut::Up,
        Key::Named(Named::Enter) => Shortcut::Enter,
        Key::Named(Named::Escape) => Shortcut::Escape,
        Key::Character("j") => Shortcut::Down,
        Key::Character("k") => Shortcut::Up,
        Key::Character("n") => Shortcut::New,
        Key::Character("c") => Shortcut::Comment,
        Key::Character("a") => Shortcut::Assign,
        Key::Character("p") => Shortcut::Pause,
        Key::Character("l") => Shortcut::Layout,
        Key::Character("1") => Shortcut::Screen(Screen::Queue),
        Key::Character("2") => Shortcut::Screen(Screen::Agents),
        Key::Character("3") => Shortcut::Screen(Screen::Integrations),
        Key::Character("4") => Shortcut::Screen(Screen::Settings),
        _ => return None,
    };
    Some(Message::Key(key))
}

/// Winit tells of files dragged over the window and dropped on it under X11 only, which
/// is why the app runs there when it can (session module). On Wayland nothing comes, and
/// the box takes files through its paperclip.
fn dragged(event: iced::Event, _: iced::event::Status, _: window::Id) -> Option<Message> {
    match event {
        iced::Event::Window(window::Event::FileHovered(_)) => Some(Message::Hovered(true)),
        iced::Event::Window(window::Event::FilesHoveredLeft) => Some(Message::Hovered(false)),
        iced::Event::Window(window::Event::FileDropped(file)) => Some(Message::Dropped(file)),
        _ => None,
    }
}

/// Listened to while files are over the window. A drag keeps the pointer to itself, so
/// a pointer that moves in the window says the drag is over: winit may tell of files
/// that hover after it told that they left, and of a drop elsewhere it tells nothing.
fn pointed(event: iced::Event, _: iced::event::Status, _: window::Id) -> Option<Message> {
    match event {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { .. }) => Some(Message::Hovered(false)),
        _ => None,
    }
}

/// `files` are uploaded first, for the new task or the comment to take.
async fn run(data: DataDir, action: Action, files: Vec<Waiting>) -> Result<(), String> {
    let client = link::connect(&data).await?;
    match action {
        Action::Create(mut task) => {
            task.attachments = attach::upload(&client, files).await?;
            client.create_task(&task).await.map(drop)
        }
        Action::Patch(id, patch) => client.update_task(id, &patch).await.map(drop),
        Action::Comment(id, mut comment) => {
            comment.attachments = attach::upload(&client, files).await?;
            client.comment(id, &comment).await.map(drop)
        }
        Action::Seen(id) => client.seen(id).await.map(drop),
        Action::PatchAgent(id, patch) => client.update_agent(id, &patch).await.map(drop),
        Action::Forget(id) => client.forget_agent(id).await,
        Action::Delete(id) => client.delete_task(id).await,
        Action::PickIn(id) => client.pick_in_app(id).await.map(drop),
    }
    .map_err(link::text)
}

#[cfg(test)]
mod tests {
    use iced::widget::text_editor::{Action as EditorAction, Edit};

    use super::*;
    use crate::view_tests::{detail, loaded};

    fn open(app: &mut App) {
        let _ = app.update(Message::Open(14));
        let detail = Ok(Box::new(detail()));
        let _ = app.update(Message::Task(task::Message::Detail(14, detail)));
    }

    #[test]
    fn a_box_is_not_sent_while_its_paste_is_read() {
        let mut app = loaded();
        open(&mut app);
        let slot = Slot::Task(14);
        let send = || Message::Task(task::Message::Send);
        // The read itself is a task this test does not run: no clipboard is asked.
        let _ = app.update(Message::Paste(slot, Pasted::Editor));
        assert_eq!(app.update(send()).units(), 0);
        assert_eq!(app.unsent, Some(slot));
        // Another box is sent as ever.
        let _ = app.update(Message::Queue(queue::Message::Draft(
            "Tidy the logs".into(),
        )));
        assert_ne!(app.update(Message::Queue(queue::Message::Add)).units(), 0);

        let picture = clip::Picture {
            name: "pasted.png".into(),
            png: vec![1, 2, 3],
        };
        let held = Ok(clip::Held::Picture(picture));
        let pasted = Message::Pasted(slot, Pasted::Editor, String::new(), held);
        assert_eq!(app.update(pasted).units(), 0);
        assert_eq!(app.unsent, None);
        // The picture alone is a comment.
        assert_eq!(app.update(send()).units(), 1);
    }

    #[test]
    fn words_pasted_into_a_line_go_in_at_once_and_copied_files_paths_come_out() {
        let mut app = loaded();
        let typed = |app: &mut App, line: &str| {
            let _ = app.update(Message::Queue(queue::Message::Draft(line.into())));
        };
        let paste = |app: &mut App, line: &str, held: clip::Held| {
            let before = app.queue.draft().to_owned();
            let pasted = Pasted::Line(line.into());
            let _ = app.update(Message::Paste(Slot::New, pasted.clone()));
            assert_eq!(app.queue.draft(), line);
            let _ = app.update(Message::Pasted(Slot::New, pasted, before, Ok(held)));
        };
        typed(&mut app, "see ");
        paste(&mut app, "see the log", clip::Held::Words);
        assert_eq!(app.queue.draft(), "see the log");
        // Nothing that is a file: the paths went in as words and come out again.
        let files = clip::Held::Files(vec!["/nowhere/build.log".into()]);
        paste(&mut app, "see the log/nowhere/build.log", files);
        assert_eq!(app.queue.draft(), "see the log");
        assert!(app.problem.is_some());
    }

    #[test]
    fn a_box_sends_its_files_and_gets_them_back_when_that_fails() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("build.log");
        std::fs::write(&log, "all green\n").unwrap();
        let mut app = loaded();
        open(&mut app);
        let send = || Message::Task(task::Message::Send);
        // Nothing typed and nothing attached is nothing to send.
        assert_eq!(app.update(send()).units(), 0);
        let _ = app.update(Message::Dropped(log));
        // The file alone is a comment.
        assert_eq!(app.update(send()).units(), 1);
        let comment = task::answer(14, String::new());
        let _ = app.update(Message::Act(comment.clone()));
        assert!(!app.attached.has(Slot::Task(14)));
        assert_eq!(app.pending, 1);

        // Sent while the server was away: the file waits under the box again.
        let mut elsewhere = attach::State::default();
        elsewhere
            .add(Slot::New, vec![folder.path().join("build.log")])
            .unwrap();
        let files = elsewhere.take(Slot::New);
        let _ = app.update(Message::Failed(comment, files, "No server".into()));
        assert!(app.attached.has(Slot::Task(14)));
        assert_eq!(app.problem.as_deref(), Some("No server"));
        // A task that is deleted takes its box's files with it.
        app.deleted(14);
        assert!(!app.attached.has(Slot::Task(14)));
    }

    #[test]
    fn a_reply_left_unsent_is_kept_for_when_the_task_opens_again() {
        let mut app = loaded();
        open(&mut app);
        let typed = Edit::Paste(std::sync::Arc::new("The one in the footer".into()));
        let _ = app.update(Message::Task(task::Message::Edit(EditorAction::Edit(
            typed,
        ))));
        // Esc in the reply box leaves the box and, as the box lets the key through, the
        // task too.
        let _ = app.update(Message::Back);
        open(&mut app);
        assert!(app.drafts.is_empty());
        let (task, draft) = app.task.take().and_then(task::State::into_draft).unwrap();
        assert_eq!((task, draft.reply.as_str()), (14, "The one in the footer"));
    }
}

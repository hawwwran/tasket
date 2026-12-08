//! The app as Iced's Elm-style program: its state, messages, keyboard and window.

use std::collections::HashMap;
use std::time::Duration;

use iced::keyboard::{self, Key, key::Named};
use iced::widget::{button, column, container, row, rule, space, text};
use iced::{Element, Length, Subscription, Task, Theme, system, theme, window};
use tasket_client::StreamItem;
use tasket_types::paths::DataDir;
use tasket_types::{AgentId, AgentPatch, Change, NewComment, NewTask, TaskId, TaskPatch};

use crate::host::Host;
use crate::link::{self, Signal};
use crate::model::{Load, Model, Snapshot};
use crate::ui::{PADDING, SPACING, muted};
use crate::{agents, integrations, queue, task, update};

pub(crate) struct App {
    data: DataDir,
    window: Option<window::Id>,
    /// Set while the window closes to open again: on Wayland that is the only way to
    /// bring it forward (plan section 10, One instance).
    reopening: bool,
    mode: theme::Mode,
    model: Model,
    screen: Screen,
    /// The list the task view goes back to.
    list: Screen,
    queue: queue::State,
    agents: agents::State,
    integrations: integrations::State,
    update: update::State,
    task: Option<task::State>,
    /// Replies typed on a task and not sent, kept while the user is elsewhere.
    drafts: HashMap<TaskId, String>,
    connection: Connection,
    /// The last request that failed, until one succeeds.
    problem: Option<String>,
    /// Requests under way. Closing the window ends the app once they are through, so a
    /// task added just before is not lost.
    pending: usize,
    /// The user closed the window while requests or an install were under way.
    closing: bool,
    /// The new build of an update starts once this app ends, so it ends even when another
    /// start asks for its window.
    leaving: bool,
}

enum Connection {
    Connecting,
    Online,
    Lost(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Queue,
    Agents,
    Integrations,
    Task,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    WindowOpened,
    WindowClosed,
    /// Redraws the view, so "seen 2 min ago" moves on with the clock.
    Tick,
    Mode(theme::Mode),
    Stream(Signal),
    Loaded(Load, Result<Snapshot, String>),
    /// A request went through.
    Done,
    /// A request failed: the error shows at the bottom of the window, and what the user
    /// typed for it goes back where they typed it.
    Failed(Action, String),
    Key(Shortcut),
    Show(Screen),
    Open(TaskId),
    Back,
    Act(Action),
    Queue(queue::Message),
    Task(task::Message),
    Agents(agents::Message),
    Integrations(integrations::Message),
    Update(update::Message),
    /// Ends the app, once Tasket is removed from the computer.
    Quit,
    /// Ends the app once the requests under way are through: the new build of an update
    /// waits for it.
    Leave,
}

/// What the views ask of the server.
#[derive(Debug, Clone)]
pub(crate) enum Action {
    Create(Box<NewTask>),
    Patch(TaskId, TaskPatch),
    Comment(TaskId, NewComment),
    PatchAgent(AgentId, AgentPatch),
    Forget(AgentId),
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
    Screen(Screen),
}

const LOAD_RETRY: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_secs(30);
const CODE_TICK: Duration = Duration::from_secs(1);

impl App {
    /// `host` checks and installs the integrations, or says why it cannot.
    pub(crate) fn boot(data: DataDir, host: Result<Host, String>) -> (Self, Task<Message>) {
        let (id, opened) = open_window();
        let mut app = Self {
            window: Some(id),
            reopening: false,
            mode: theme::Mode::None,
            model: Model::default(),
            screen: Screen::Queue,
            list: Screen::Queue,
            queue: queue::State::default(),
            agents: agents::State::default(),
            integrations: integrations::State::new(host, data.clone()),
            update: update::State::new(update::Running::current(), data.path().to_owned()),
            data,
            task: None,
            connection: Connection::Connecting,
            drafts: HashMap::new(),
            problem: None,
            pending: 0,
            closing: false,
            leaving: false,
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
        self.current_theme()
    }

    fn current_theme(&self) -> Theme {
        match self.mode {
            theme::Mode::Dark => Theme::Dark,
            theme::Mode::Light | theme::Mode::None => Theme::Light,
        }
    }

    pub(crate) fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            window::close_events().map(|_| Message::WindowClosed),
            system::theme_changes().map(Message::Mode),
            keyboard::listen().filter_map(shortcut),
            iced::time::every(TICK).map(|_| Message::Tick),
        ];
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
        Subscription::batch(subscriptions)
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::WindowOpened => Task::none(),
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
                self.mode = mode;
                Task::none()
            }
            Message::Stream(signal) => self.stream(signal),
            Message::Loaded(load, Ok(snapshot)) => {
                if self.model.is_current(load) {
                    self.problem = None;
                }
                self.model.finish_load(load, snapshot);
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
            Message::Failed(action, err) => {
                self.problem = Some(err);
                self.give_back(action);
                self.finished()
            }
            Message::Key(Shortcut::Screen(screen)) | Message::Show(screen) => self.show(screen),
            Message::Key(key) => match self.screen {
                Screen::Queue => self.queue.key(key, &self.model),
                Screen::Agents => self.agents.key(key, &self.model),
                Screen::Integrations => Task::none(),
                Screen::Task if key == Shortcut::Escape => Task::done(Message::Back),
                Screen::Task => self
                    .task
                    .as_mut()
                    .map_or_else(Task::none, |task| task.key(key, &self.model)),
            },
            Message::Open(id) => {
                self.close_task();
                let draft = self.drafts.remove(&id);
                let (state, load) = task::State::open(&self.data, id, draft);
                self.task = Some(state);
                self.screen = Screen::Task;
                load
            }
            Message::Back => {
                self.close_task();
                self.screen = self.list;
                Task::none()
            }
            Message::Act(action) => {
                self.pending += 1;
                let data = self.data.clone();
                let sent = action.clone();
                Task::perform(run(data, action), move |outcome| match outcome {
                    Ok(()) => Message::Done,
                    Err(err) => Message::Failed(sent, err),
                })
            }
            Message::Queue(message) => self.queue.update(message, &self.model),
            Message::Agents(message) => self.agents.update(message, &self.model),
            Message::Integrations(message) => {
                let task = self.integrations.update(message);
                if self.closing && self.is_idle() {
                    return iced::exit();
                }
                task
            }
            Message::Task(message) => match &mut self.task {
                Some(task) => task.update(message, &self.data),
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
        self.pending == 0 && !self.integrations.is_applying() && !self.update.is_busy()
    }

    /// What the user typed for a request that failed, back in its field unless they
    /// have typed something new there since.
    fn give_back(&mut self, action: Action) {
        match action {
            Action::Create(task) => self.queue.give_back(task.body),
            Action::Comment(id, comment) => match &mut self.task {
                Some(task) if task.id() == id => task.give_back(comment.body),
                _ => {
                    self.drafts.entry(id).or_insert(comment.body);
                }
            },
            Action::PatchAgent(
                id,
                AgentPatch {
                    name: Some(name), ..
                },
            ) => self.agents.give_back(id, name),
            Action::Patch(..) | Action::PatchAgent(..) | Action::Forget(_) => {}
        }
    }

    /// Leaves the open task, keeping a reply typed there for when it opens again: Esc
    /// in the reply box both leaves the box and goes back.
    fn close_task(&mut self) {
        if let Some((id, draft)) = self.task.take().and_then(task::State::into_draft) {
            self.drafts.insert(id, draft);
        }
    }

    fn show(&mut self, screen: Screen) -> Task<Message> {
        // Coming to the integrations checks again: the user may have changed something in
        // a terminal meanwhile.
        let check = if screen == Screen::Integrations && self.screen != screen {
            self.integrations.check()
        } else {
            Task::none()
        };
        if screen != Screen::Task {
            self.list = screen;
            self.close_task();
        }
        self.screen = screen;
        check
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
                self.load()
            }
            Signal::Item(StreamItem::Change(event)) => {
                if let Some(task) = &mut self.task {
                    task.on_change(&event.change);
                }
                if let Change::AgentForgotten { agent } = &event.change {
                    self.agents.forgotten(*agent);
                    self.queue.forgotten(*agent);
                }
                self.model.apply(event.change);
                Task::none()
            }
            // A start that gave up waiting for this one: it ends all the same.
            Signal::Item(StreamItem::Focus) if self.leaving => Task::none(),
            Signal::Item(StreamItem::Focus) => match self.window {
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
            },
            Signal::Lost(err) => {
                self.connection = Connection::Lost(err);
                Task::none()
            }
        }
    }

    fn load(&mut self) -> Task<Message> {
        let load = self.model.start_load();
        Task::perform(link::load(self.data.clone()), move |snapshot| {
            Message::Loaded(load, snapshot)
        })
    }

    pub(crate) fn view(&self, _window: window::Id) -> Element<'_, Message> {
        if let Some(removed) = self.integrations.removed_view() {
            return removed;
        }
        // The integrations need no server.
        let content: Element<'_, Message> = if self.screen == Screen::Integrations {
            self.integrations.view()
        } else if !self.model.is_loaded() {
            container(muted(match &self.connection {
                Connection::Lost(err) => format!("Waiting for the Tasket server: {err}"),
                Connection::Connecting | Connection::Online => "Loading...".into(),
            }))
            .padding(PADDING)
            .into()
        } else {
            match (self.screen, &self.task) {
                (Screen::Task, Some(task)) => task.view(&self.model, &self.current_theme()),
                (Screen::Agents, _) => self.agents.view(&self.model),
                _ => self.queue.view(&self.model),
            }
        };
        let mut page = column![self.top_bar(), rule::horizontal(1)];
        if let Some(banner) = self.update.banner(self.is_idle()) {
            page = page.push(banner).push(rule::horizontal(1));
        }
        if let Some(banner) = self.integrations.banner()
            && self.screen != Screen::Integrations
        {
            page = page.push(banner).push(rule::horizontal(1));
        }
        page = page.push(content);
        if let Some(problem) = &self.problem {
            page = page.push(rule::horizontal(1)).push(
                container(text(problem).size(13).style(text::danger)).padding([4.0, PADDING]),
            );
        }
        page.height(Length::Fill).into()
    }

    fn top_bar(&self) -> Element<'_, Message> {
        let tab = |label: &'static str, screen: Screen| {
            let active = self.list == screen;
            button(text(label).size(14))
                .style(if active {
                    button::primary
                } else {
                    button::text
                })
                .on_press(Message::Show(screen))
        };
        let state = match &self.connection {
            Connection::Online => muted(""),
            Connection::Connecting => muted("connecting"),
            Connection::Lost(_) => text("server offline").size(13).style(text::danger),
        };
        row![
            tab("Queue", Screen::Queue),
            tab("Agents", Screen::Agents),
            tab("Integrations", Screen::Integrations),
            space::horizontal(),
            state,
        ]
        .spacing(SPACING)
        .padding([6.0, PADDING])
        .align_y(iced::Alignment::Center)
        .into()
    }
}

fn open_window() -> (window::Id, Task<window::Id>) {
    window::open(window::Settings {
        size: iced::Size::new(960.0, 720.0),
        min_size: Some(iced::Size::new(560.0, 400.0)),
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
        Key::Character("1") => Shortcut::Screen(Screen::Queue),
        Key::Character("2") => Shortcut::Screen(Screen::Agents),
        Key::Character("3") => Shortcut::Screen(Screen::Integrations),
        _ => return None,
    };
    Some(Message::Key(key))
}

async fn run(data: DataDir, action: Action) -> Result<(), String> {
    let client = link::connect(&data).await?;
    match action {
        Action::Create(task) => client.create_task(&task).await.map(drop),
        Action::Patch(id, patch) => client.update_task(id, &patch).await.map(drop),
        Action::Comment(id, comment) => client.comment(id, &comment).await.map(drop),
        Action::PatchAgent(id, patch) => client.update_agent(id, &patch).await.map(drop),
        Action::Forget(id) => client.forget_agent(id).await,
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
        let reply = app.task.take().and_then(task::State::into_draft);
        assert_eq!(reply, Some((14, "The one in the footer".to_owned())));
    }
}

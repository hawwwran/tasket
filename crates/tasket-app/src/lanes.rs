//! Lanes, the app's main layout (documents/design, direction 1). The agents are the
//! navigation: a rail lists who needs the user and who does what, the queue of the lane
//! picked is beside it, and a task opens beside its list, so nothing takes the list's
//! place unless the window is too narrow for both.

use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, Row, button, column, container, pick_list, row, scrollable, space, text, text_input,
};
use iced::{Alignment, Element, Length, Padding};
use tasket_types::{Agent, Task, TaskId, TaskStatus, Turn};

use crate::agents;
use crate::app::{Frame, Link, Message, Pasted, Screen};
use crate::attach::Slot;
use crate::integrations::Standing;
use crate::model::{Flag, Group, Lane, Model, Owner, Show};
use crate::queue::{self, QUICK_ADD};
use crate::target::{self, Target};
use crate::theme::{self, BOLD, Layout, MEDIUM, T};
use crate::ui::{self, Chip, Icon, Lamp, SPACING, ago, muted};

const RAIL: f32 = 236.0;
const RAIL_PAD: f32 = 10.0;
/// The rail's scrollbar, centred in the padding on its right.
const RAIL_BAR: f32 = 6.0;
/// The list's width from which a new task's text, who it is for and the button share a
/// line.
const ADD_IN_A_LINE: f32 = 600.0;
/// The room between two tasks in a list.
const CARD_GAP: f32 = 6.0;
/// The window's width from which a task shows beside its list.
pub(crate) const BESIDE: f32 = 1080.0;

#[cfg_attr(feature = "tasket", tasket_probe_macros::locate)]
pub(crate) fn view<'a>(
    frame: Frame<'a>,
    notices: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let t = frame.t;
    let mut main = Column::new();
    for notice in notices {
        main = main.push(notice);
    }
    let content: Element<'a, Message> = if frame.screen == Screen::Integrations {
        column![
            container(ui::heading(t, "Integrations"))
                .padding(Padding::from([14.0, ui::gutter(t)]).bottom(8)),
            frame.integrations.view(t)
        ]
        .into()
    } else if frame.screen == Screen::Settings {
        column![
            container(ui::heading(t, "Settings"))
                .padding(Padding::from([14.0, ui::gutter(t)]).bottom(8)),
            frame.settings.view(t, frame.appearance, frame.model)
        ]
        .into()
    } else if let Some(waiting) = frame.waiting() {
        container(ui::body(t, waiting).color(t.muted))
            .padding([16.0, ui::gutter(t)])
            .height(Length::Fill)
            .into()
    } else {
        match frame.task {
            Some(task) if frame.width >= BESIDE => {
                let pane = ((frame.width - RAIL) * 0.46).clamp(440.0, 640.0);
                row![
                    container(list(frame, frame.width - RAIL - pane)).width(Length::Fill),
                    ui::vrule(t),
                    container(task.pane(t, frame.model, frame.attached, false)).width(pane),
                ]
                .into()
            }
            Some(task) => task.pane(t, frame.model, frame.attached, true),
            None => list(frame, frame.width - RAIL),
        }
    };
    main = main.push(container(content).height(Length::Fill));
    if let Some(problem) = frame.problem {
        main = main
            .push(ui::hrule(t))
            .push(container(ui::alert(t, problem, t.danger)).padding([6.0, ui::gutter(t)]));
    }
    row![rail(frame), ui::vrule(t), main.width(Length::Fill)].into()
}

#[cfg_attr(feature = "tasket", tasket_probe_macros::locate)]
fn rail<'a>(frame: Frame<'a>) -> Element<'a, Message> {
    let t = frame.t;
    let model = frame.model;
    let current = &frame.queue.filter().lane;
    let on = |lane: &Lane| frame.screen == Screen::Queue && current == lane;

    let brand = row![ui::logo(t), text("Tasket").size(15).font(BOLD).color(t.ink)]
        .spacing(9)
        .align_y(Alignment::Center);
    let asked = model.questions();
    let top = column![
        container(brand).padding(Padding::from([2.0, 8.0]).bottom(12)),
        entry(
            t,
            "Needs you",
            count(t, asked, asked > 0),
            on(&Lane::NeedsYou),
            Lane::NeedsYou
        ),
        entry(
            t,
            "All tasks",
            count(t, model.open_in(&Lane::All), false),
            on(&Lane::All),
            Lane::All
        ),
    ]
    .spacing(2);

    let mut lanes = Column::new().spacing(2);
    lanes = lanes.push(section(t, "Agents"));
    let live = model.live_agents();
    if live.is_empty() {
        lanes = lanes.push(
            container(muted(
                t,
                "None is running. A Claude Code session registers as it starts.",
            ))
            .padding([4.0, 8.0]),
        );
    }
    for agent in live {
        lanes = lanes.push(agent_entry(t, model, agent, on(&Lane::Agent(agent.id))));
    }
    // Sessions that ended stay in view while a task of theirs waits to be handed on, or
    // while the user is in their lane; the rest wait behind the toggle.
    let (stranded, gone): (Vec<&Agent>, Vec<&Agent>) = model
        .ended_agents()
        .into_iter()
        .partition(|agent| model.open_in(&Lane::Agent(agent.id)) > 0 || on(&Lane::Agent(agent.id)));
    for agent in stranded {
        lanes = lanes.push(agent_entry(t, model, agent, on(&Lane::Agent(agent.id))));
    }
    if !gone.is_empty() {
        let shown = frame.agents.shows_ended();
        lanes = lanes.push(
            button(muted(t, agents::ended_toggle(shown, gone.len())))
                .padding([5.0, 8.0])
                .style(t.ghost())
                .on_press(Message::Agents(agents::Message::ToggleEnded)),
        );
        if shown {
            for agent in gone {
                lanes = lanes.push(agent_entry(t, model, agent, false));
            }
        }
    }
    lanes = lanes.push(section(t, "Unassigned"));
    let mut pools = model.pools();
    if let Lane::Pool(project) = current {
        pools.insert(project);
    }
    for project in pools {
        let lane = Lane::Pool(project.to_owned());
        lanes = lanes.push(entry(
            t,
            format!("{project} pool"),
            count(t, model.open_in(&lane), false),
            on(&lane),
            lane,
        ));
    }
    lanes = lanes.push(entry(
        t,
        "Backlog",
        count(t, model.open_in(&Lane::Backlog), false),
        on(&Lane::Backlog),
        Lane::Backlog,
    ));

    let standing = match frame.integrations.standing() {
        Standing::SetUp => muted(t, "All set up"),
        Standing::Checking => muted(t, "Checking"),
        Standing::Wanted => muted(t, "Needs setup").color(t.ask).font(MEDIUM),
        Standing::Unknown => muted(t, "Check failed").color(t.danger).font(MEDIUM),
    };
    let integrations = button(
        row![ui::body(t, "Integrations"), space::horizontal(), standing].align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([7.0, 8.0])
    .style(t.nav(frame.screen == Screen::Integrations))
    .on_press(Message::Show(Screen::Integrations));
    let settings = button(ui::body(t, "Settings"))
        .width(Length::Fill)
        .padding([7.0, 8.0])
        .style(t.nav(frame.screen == Screen::Settings))
        .on_press(Message::Show(Screen::Settings));
    let mut foot = column![column![integrations, settings].spacing(2)].spacing(8);
    foot = foot.push(
        row![layout_switch(t), space::horizontal()]
            .push(match frame.link {
                Link::Online => muted(t, ""),
                Link::Connecting => muted(t, "connecting"),
                Link::Offline => muted(t, "server offline").color(t.danger),
            })
            .align_y(Alignment::Center)
            .padding([0.0, 6.0]),
    );

    // The scrollbar floats over the scrolled side of the rail's padding, so it never covers
    // an agent's state or a lane's count.
    let lanes = scrollable(lanes.padding(Padding::ZERO.right(RAIL_PAD)))
        .direction(Direction::Vertical(
            Scrollbar::new()
                .width(RAIL_BAR)
                .scroller_width(RAIL_BAR)
                .margin((RAIL_PAD - RAIL_BAR) / 2.0),
        ))
        .height(Length::Fill);
    let padded = |part| container(part).padding(Padding::ZERO.right(RAIL_PAD));
    container(column![padded(top), lanes, padded(foot)].spacing(2))
        .width(RAIL)
        .height(Length::Fill)
        .padding(Padding::from([14.0, RAIL_PAD]).right(0))
        .style(move |_| theme::fill(t.soft, 0.0))
        .into()
}

/// The switch between the two layouts, where each keeps it in view.
pub(crate) fn layout_switch<'a>(t: T) -> Element<'a, Message> {
    ui::segmented(
        t,
        [Layout::Lanes, Layout::RollCall]
            .map(|layout| (layout.name(), t.layout == layout, Message::Layout(layout))),
    )
}

fn section<'a>(t: T, name: &'a str) -> Element<'a, Message> {
    container(text(name).size(t.size.small).font(MEDIUM).color(t.muted))
        .padding(Padding::from([4.0, 8.0]).top(14))
        .into()
}

fn count<'a>(t: T, count: usize, asks: bool) -> Element<'a, Message> {
    if asks {
        container(
            text(count.to_string())
                .size(t.size.small)
                .font(BOLD)
                .color(t.ask),
        )
        .padding([0.0, 7.0])
        .style(move |_| theme::fill(t.ask_tint, 9.0))
        .into()
    } else {
        ui::body(t, count.to_string()).color(t.muted).into()
    }
}

fn entry<'a>(
    t: T,
    name: impl text::IntoFragment<'a>,
    count: Element<'a, Message>,
    on: bool,
    lane: Lane,
) -> Element<'a, Message> {
    let name = ui::body(t, name);
    button(
        row![
            ui::one_line(if on { name.font(MEDIUM) } else { name }),
            count
        ]
        .spacing(SPACING)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([7.0, 8.0])
    .style(t.nav(on))
    .on_press(Message::Lane(lane))
    .into()
}

/// An agent in a word, and what it has in hand.
struct RailEntry {
    lamp: Lamp,
    state: &'static str,
    now: String,
    asks: bool,
}

fn standing(model: &Model, agent: &Agent) -> RailEntry {
    let open = model.open_in(&Lane::Agent(agent.id));
    if agent.ended_at.is_some() {
        return RailEntry {
            lamp: Lamp::Ended,
            state: "ended",
            now: match open {
                0 => format!("seen {}", ago(agent.last_seen)),
                1 => "1 task to reassign".to_owned(),
                many => format!("{many} tasks to reassign"),
            },
            asks: false,
        };
    }
    if let Some(task) = model.asked_by(agent.id) {
        return RailEntry {
            lamp: Lamp::Asks,
            state: "asks you",
            now: format!("#{} {}", task.id, task.title),
            asks: true,
        };
    }
    let now = match (model.current_task(agent.id), model.queued_for(agent.id)) {
        (Some(task), _) => format!("#{} {}", task.id, task.title),
        (None, 0) => "Nothing queued".to_owned(),
        (None, queued) => format!("{queued} queued"),
    };
    let (lamp, state) = match (agent.paused, agent.turn) {
        (true, _) => (Lamp::Paused, "paused"),
        (false, Turn::Busy) => (Lamp::Busy, "busy"),
        (false, Turn::Idle) => (Lamp::Idle, "idle"),
        (false, Turn::Waiting) => (Lamp::Idle, "waiting"),
    };
    RailEntry {
        lamp,
        state,
        now,
        asks: false,
    }
}

#[cfg_attr(feature = "tasket", tasket_probe_macros::locate)]
fn agent_entry<'a>(t: T, model: &Model, agent: &'a Agent, on: bool) -> Element<'a, Message> {
    let standing = standing(model, agent);
    let voice = if standing.asks { t.ask } else { t.muted };
    button(
        row![
            ui::lamp(t, standing.lamp),
            column![
                row![
                    ui::one_line(ui::body(t, agent.name.as_str()).font(BOLD)),
                    muted(t, standing.state).color(voice),
                ]
                .spacing(SPACING)
                .align_y(Alignment::Center),
                ui::one_line(muted(t, standing.now).color(voice)),
            ]
            .spacing(1),
        ]
        .spacing(7),
    )
    .width(Length::Fill)
    .padding([7.0, 8.0])
    .style(t.nav(on))
    .on_press(Message::Lane(Lane::Agent(agent.id)))
    .into()
}

/// The lane's queue, `width` wide: a line to add a task, the lane's name, its tasks.
#[cfg_attr(feature = "tasket", tasket_probe_macros::locate)]
fn list<'a>(frame: Frame<'a>, width: f32) -> Element<'a, Message> {
    let t = frame.t;
    let model = frame.model;
    let filter = frame.queue.filter();
    let gutter = ui::gutter(t);
    let agent = match &filter.lane {
        Lane::Agent(id) => model.agent(*id),
        _ => None,
    };

    let lane_target = frame.queue.lane_target(model);
    let placeholder = match (&filter.lane, &lane_target) {
        (Lane::Agent(_), Some(_)) => {
            format!("New task for {}", agent.map_or("it", |agent| &agent.name))
        }
        (Lane::Pool(project), _) => format!("New task for any agent on {project}"),
        (Lane::Backlog, _) => "New task for the backlog".to_owned(),
        _ => "New task: what should change?".to_owned(),
    };
    let draft = ui::here(
        text_input(&placeholder, frame.queue.draft())
            .id(QUICK_ADD)
            .on_input(|draft| Message::Queue(queue::Message::Draft(draft)))
            .on_paste(|line| Message::Paste(Slot::New, Pasted::Line(line)))
            .on_submit(Message::Queue(queue::Message::Add))
            .size(t.size.body)
            .padding([8.0, 11.0])
            .style(move |theme, status| {
                let mut field = t.field()(theme, status);
                field.border.color = frame.attached.edge(t, Slot::New, field.border.color);
                field.background = frame.attached.ground(t, Slot::New).into();
                field
            }),
    );
    let whom = lane_target.is_none().then(|| {
        pick_list(
            target::choices(model)
                .into_iter()
                .map(For)
                .collect::<Vec<_>>(),
            Some(For(frame.queue.target(model))),
            |whom| Message::Queue(queue::Message::Target(whom.0)),
        )
        .text_size(t.size.body)
        .padding([8.0, 11.0])
        .style(t.select())
        .menu_style(t.menu())
        .handle(ui::handle(t))
    });
    let queue_it = button(ui::label(t, "Add task"))
        .padding(ui::button_padding(t, false))
        .style(t.primary())
        .on_press(Message::Queue(queue::Message::Add));
    // Pick element, while an app with tasket-probe waits, beside the paperclip.
    let clip = row![]
        .push(frame.apps.control(t))
        .push(frame.attached.clip(t, Slot::New))
        .spacing(2)
        .align_y(Alignment::Center);
    let add: Element<'a, Message> = match whom {
        // Beside an open task the three do not fit in a line: the task's text keeps a
        // line of its own.
        Some(whom) if width < ADD_IN_A_LINE => column![
            draft,
            row![whom.width(Length::Fill), clip, queue_it]
                .spacing(SPACING)
                .align_y(Alignment::Center)
        ]
        .spacing(SPACING)
        .into(),
        Some(whom) => row![draft, whom, clip, queue_it]
            .spacing(SPACING)
            .align_y(Alignment::Center)
            .into(),
        None => row![draft, clip, queue_it]
            .spacing(SPACING)
            .align_y(Alignment::Center)
            .into(),
    };
    // A column with or without files: the box keeps the keyboard when the first is pasted.
    let files = frame.queue.beside(t, frame.attached);
    let add = column![add].push(files.map(|files| container(files).padding(Padding::ZERO.top(6))));

    let (name, about): (String, Option<String>) = match &filter.lane {
        Lane::All => ("All tasks".into(), None),
        Lane::NeedsYou => ("Needs you".into(), None),
        Lane::Agent(_) => match agent {
            Some(agent) => {
                let facts = agents::facts(agent);
                (
                    agent.name.clone(),
                    Some(match &agent.note {
                        Some(note) => format!("{note}. {facts}"),
                        None => facts,
                    }),
                )
            }
            None => ("A forgotten agent".into(), None),
        },
        Lane::Pool(project) => (
            format!("{project} pool"),
            Some(format!("For any agent on {project}")),
        ),
        Lane::Backlog => ("Backlog".into(), Some("Nobody's yet".into())),
    };
    let mut head = row![ui::heading(t, name)]
        .spacing(10)
        .align_y(Alignment::Center);
    if let Some(agent) = agent {
        let standing = standing(model, agent);
        head = head.push(ui::chip(
            t,
            standing.state,
            match standing.lamp {
                Lamp::Asks => Chip::Ask,
                Lamp::Busy => Chip::Work,
                Lamp::Idle | Lamp::Paused | Lamp::Ended => Chip::Plain,
            },
        ));
    }
    // Nothing closed waits for the user, so Needs you has no closed side to switch to.
    if filter.lane != Lane::NeedsYou {
        let show = |show| Message::Queue(queue::Message::Show(show));
        head = head.push(space::horizontal()).push(ui::segmented(
            t,
            [
                ("Open", filter.show == Show::Open, show(Show::Open)),
                ("Closed", filter.show == Show::Closed, show(Show::Closed)),
            ],
        ));
    }

    let groups = model.queue(filter);
    let one_owner = !matches!(filter.lane, Lane::All);
    let mut tasks = Column::new();
    if let Some(about) = about {
        tasks = tasks.push(container(muted(t, about)).padding(Padding::from([0.0, 8.0]).bottom(6)));
    }
    if groups.is_empty() {
        tasks = tasks.push(
            container(ui::body(t, nothing(filter.show, &filter.lane)).color(t.muted))
                .padding([8.0, 8.0]),
        );
    }
    for group in &groups {
        if !one_owner || group.owner == Owner::Closed {
            tasks = tasks.push(group_name(t, model, &group.owner));
        }
        for (at, &id) in group.tasks.iter().enumerate() {
            if let Some(task) = model.task(id) {
                let row = task_row(frame, group, at, task, one_owner);
                tasks = tasks.push(if at > 0 {
                    container(row).padding(Padding::ZERO.top(CARD_GAP)).into()
                } else {
                    row
                });
            }
        }
    }
    if let Some(agent) = agent {
        let offer = if agent.ended_at.is_some() {
            format!(
                "{}'s session ended. Hand its tasks to someone else, then forget it.",
                agent.name
            )
        } else {
            format!(
                "Pause {}, rename it or change what it takes by itself.",
                agent.name
            )
        };
        tasks = tasks.push(
            column![muted(t, offer), frame.agents.controls(t, agent)]
                .spacing(SPACING)
                .padding(Padding::from([0.0, 8.0]).top(22)),
        );
    }

    column![
        container(add).padding(Padding::from([14.0, gutter]).bottom(12)),
        ui::hrule(t),
        container(head).padding(Padding::from([12.0, gutter]).bottom(6)),
        scrollable(tasks.padding(Padding::from([0.0, gutter - 8.0]).bottom(16)))
            .height(Length::Fill),
    ]
    .into()
}

/// Who a new task is for, as the line it is typed in says it.
#[derive(Debug, Clone, PartialEq)]
struct For(Target);

impl std::fmt::Display for For {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Target::Agent { name, .. } => write!(f, "For {name}"),
            Target::Pool(project) => write!(f, "For anyone on {project}"),
            Target::Backlog => f.write_str("For the backlog"),
        }
    }
}

fn nothing(show: Show, lane: &Lane) -> &'static str {
    match (show, lane) {
        (Show::Closed, _) => "No closed tasks.",
        (Show::Open, Lane::NeedsYou) => "Nothing waits for your answer.",
        (Show::Open, Lane::All) => {
            "Nothing queued. Add a task above, or file one from the browser."
        }
        (Show::Open, _) => "Nothing queued here.",
    }
}

fn group_name<'a>(t: T, model: &'a Model, owner: &Owner) -> Element<'a, Message> {
    let (name, about): (String, Option<String>) = match owner {
        Owner::Questions => ("Needs you".into(), None),
        Owner::Agent(id) => match model.agent(*id) {
            Some(agent) => (
                agent.name.clone(),
                Some(if agent.ended_at.is_some() {
                    "session ended".to_owned()
                } else {
                    match (&agent.note, agent.paused) {
                        (Some(note), true) => format!("{note}, paused"),
                        (Some(note), false) => note.clone(),
                        (None, true) => "paused".to_owned(),
                        (None, false) => agent.turn.to_string(),
                    }
                }),
            ),
            None => ("A forgotten agent".into(), None),
        },
        Owner::Pool(project) => (
            format!("{project} pool"),
            Some(format!("for any agent on {project}")),
        ),
        Owner::Backlog => ("Backlog".into(), Some("nobody yet".into())),
        Owner::Closed => ("Closed, newest first".into(), None),
    };
    let mut line = row![ui::body(t, name).font(BOLD)]
        .spacing(SPACING)
        .align_y(Alignment::End);
    if let Some(about) = about {
        line = line.push(muted(t, about));
    }
    container(line)
        .padding(Padding::from([4.0, 8.0]).top(14))
        .into()
}

fn task_row<'a>(
    frame: Frame<'a>,
    group: &Group,
    at: usize,
    task: &'a Task,
    one_owner: bool,
) -> Element<'a, Message> {
    let t = frame.t;
    let model = frame.model;
    let id = task.id;
    let selected = frame.queue.selected() == Some(id) || open(frame) == Some(id);
    let asks = group.owner == Owner::Questions;
    let mut line = Row::new().spacing(10).align_y(Alignment::Center);
    line = line.push(ui::body(t, format!("#{id}")).color(t.muted).width(36));
    match model.question(task).filter(|_| asks) {
        Some(question) => {
            // The title and the question share what the row has: a long title takes it
            // from the question, never from the button.
            let mut words = Row::new().spacing(10);
            if !question.own {
                words = words.push(ui::body(t, task.title.as_str()).wrapping(Wrapping::None));
            }
            let asked = format!("{} asks: {}", question.who, one_line(question.text));
            words = words.push(
                ui::body(t, asked)
                    .color(if question.own { t.ink } else { t.muted })
                    .wrapping(Wrapping::None),
            );
            line = line
                .push(container(words).width(Length::Fill).clip(true))
                .push(muted(t, ago(question.at)).wrapping(Wrapping::None));
        }
        None => {
            line = line.push(ui::one_line(ui::body(t, task.title.as_str())));
            line = line.push(ui::unseen(t, task));
        }
    }
    if asks {
        line = line.push(
            button(ui::small_label(t, "Answer"))
                .padding(ui::button_padding(t, true))
                .style(t.quiet())
                .on_press(Message::Answer(id)),
        );
    } else {
        if group.owner == Owner::Closed {
            if let Some(name) = &task.assignee_name {
                line = line.push(muted(t, name.as_str()));
            }
            if let Some(at) = task.finished_at {
                line = line.push(muted(t, ago(at)));
            }
        }
        match model.flag(task) {
            Some(Flag::AgentEnded) => line = line.push(ui::chip(t, "reassign", Chip::Flag)),
            Some(Flag::AgentIdle) => line = line.push(ui::chip(t, "agent idle", Chip::Flag)),
            None => {}
        }
        // Where the list is one owner's the arrows are on every task that can move; among
        // all lanes only on the one the keys act on, to keep the list quiet.
        if task.status == TaskStatus::Queued && (one_owner || selected) {
            let up = queue::step(model, group, at, true);
            let down = queue::step(model, group, at, false);
            line = line
                .push(arrow(
                    t,
                    Icon::Up,
                    up.map(|place| queue::Message::Move(id, place)),
                ))
                .push(arrow(
                    t,
                    Icon::Down,
                    down.map(|place| queue::Message::Move(id, place)),
                ));
        }
        line = line.push(ui::status_chip(t, task));
    }
    // Inside its outline the text keeps clear of the edge; the outline itself starts a
    // little left of the group names.
    ui::here(
        button(line)
            .width(Length::Fill)
            .padding([9.0, 12.0])
            .style(t.task_row(selected, asks))
            .on_press(Message::Open(id)),
    )
}

/// A question may run over lines; a row has one.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn open(frame: Frame<'_>) -> Option<TaskId> {
    frame.task.map(crate::task::State::id)
}

fn arrow<'a>(t: T, icon: Icon, press: Option<queue::Message>) -> Element<'a, Message> {
    button(ui::icon(icon, t.size.body))
        .padding([0.0, 6.0])
        .style(t.ghost())
        .on_press_maybe(press.map(Message::Queue))
        .into()
}

//! Roll call, the app's other layout (documents/design, direction 3). The agents have
//! names, so the queue reads as a roll of them: a sentence on what each one does, its
//! question a speech bubble answered where it stands, in a colour that is the agent's
//! own. A task opens as a page.

use iced::widget::text::Span;
use iced::widget::{
    Column, Row, button, column, container, pick_list, rich_text, row, scrollable, space, span,
    text, text_input,
};
use iced::{Alignment, Element, Length, Padding, border};
use tasket_types::{Agent, Task, TaskId, TaskKind, TaskStatus, Turn};

use crate::app::{Frame, Link, Message, Pasted, Screen};
use crate::attach::Slot;
use crate::integrations::Standing;
use crate::lanes::layout_switch;
use crate::model::{Filter, Flag, Owner, Show};
use crate::queue::{self, QUICK_ADD};
use crate::target::{self, Target};
use crate::theme::{self, BOLD, MEDIUM, T};
use crate::ui::{self, Icon, SPACING, ago, muted};

/// The window's width from which the roll has what was done beside it, and a task its
/// conversation.
const WIDE: f32 = 1000.0;
const ASIDE: f32 = 300.0;
/// How long a finished task stays beside the roll, and how many do.
const DONE_FOR: tasket_types::Millis = 24 * 60 * 60 * 1000;
const DONE_SHOWN: usize = 6;

pub(crate) fn view<'a>(
    frame: Frame<'a>,
    notices: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let t = frame.t;
    let wide = frame.width >= WIDE;
    let mut page = column![top_bar(frame)];
    let noticed = !notices.is_empty();
    for notice in notices {
        page = page.push(notice);
    }
    if noticed {
        page = page.push(space().height(14));
    }
    let content: Element<'a, Message> = if frame.screen == Screen::Integrations {
        frame.integrations.view(t)
    } else if frame.screen == Screen::Settings {
        frame.settings.view(t, frame.appearance, frame.model)
    } else if let Some(waiting) = frame.waiting() {
        container(ui::body(t, waiting).color(t.muted))
            .padding([8.0, ui::gutter(t)])
            .into()
    } else if let Some(task) = frame.task {
        task.page(t, frame.model, frame.attached, wide)
    } else if frame.screen == Screen::Agents {
        frame.agents.view(t, frame.model)
    } else if frame.queue.filter().show == Show::Closed {
        done(frame)
    } else {
        roll(frame, wide)
    };
    page = page.push(container(content).height(Length::Fill));
    if let Some(problem) = frame.problem {
        page = page
            .push(ui::hrule(t))
            .push(container(ui::alert(t, problem, t.danger)).padding([6.0, ui::gutter(t)]));
    }
    page.into()
}

fn top_bar<'a>(frame: Frame<'a>) -> Element<'a, Message> {
    let t = frame.t;
    let show = frame.queue.filter().show;
    let queue = |wanted| frame.screen == Screen::Queue && show == wanted;
    let open = |show| Message::Queue(queue::Message::Show(show));
    let mut bar = row![
        ui::logo(t),
        text("Tasket").size(18).font(t.display).color(t.ink),
        space::horizontal(),
        tab(t, "Roll", queue(Show::Open), open(Show::Open)),
        tab(t, "Done", queue(Show::Closed), open(Show::Closed)),
        tab(
            t,
            "Agents",
            frame.screen == Screen::Agents,
            Message::Show(Screen::Agents)
        ),
        tab(
            t,
            "Setup",
            frame.screen == Screen::Integrations,
            Message::Show(Screen::Integrations)
        ),
        tab(
            t,
            "Settings",
            frame.screen == Screen::Settings,
            Message::Show(Screen::Settings)
        ),
        space().width(8),
        layout_switch(t),
    ]
    .spacing(14)
    .align_y(Alignment::Center);
    match frame.link {
        Link::Online => {}
        Link::Connecting => bar = bar.push(muted(t, "connecting")),
        Link::Offline => bar = bar.push(muted(t, "server offline").color(t.danger)),
    }
    container(bar)
        .padding([0.0, ui::gutter(t)])
        .center_y(56)
        .into()
}

/// A view's name in the bar: the one in view is in ink, over a line.
fn tab<'a>(t: T, name: &'a str, on: bool, message: Message) -> Element<'a, Message> {
    let label = text(name).size(t.size.body);
    let line = container(space().height(2))
        .width(Length::Fill)
        .style(move |_| theme::fill(if on { t.ink } else { iced::Color::TRANSPARENT }, 0.0));
    button(
        column![
            if on {
                label.font(BOLD).color(t.ink)
            } else {
                label.color(t.muted)
            },
            line
        ]
        .spacing(3)
        .width(Length::Shrink),
    )
    .padding([4.0, 2.0])
    .style(|_, _| button::Style::default())
    .on_press(message)
    .into()
}

#[cfg_attr(feature = "tasket", tasket_probe_macros::locate)]
fn roll<'a>(frame: Frame<'a>, wide: bool) -> Element<'a, Message> {
    let t = frame.t;
    let model = frame.model;
    let gutter = ui::gutter(t);
    // Every lane at once, a question with its agent: the order the keys move in.
    let groups = model.queue(&Filter {
        questions_first: false,
        ..Filter::default()
    });
    let tasks_of = |owner: Owner| -> Vec<&'a Task> {
        groups
            .iter()
            .find(|group| group.owner == owner)
            .map(|group| {
                group
                    .tasks
                    .iter()
                    .filter_map(|id| model.task(*id))
                    .collect()
            })
            .unwrap_or_default()
    };

    let mut people = Column::new();
    let live = model.live_agents();
    if live.is_empty() {
        people = people.push(
            container(
                ui::body(
                    t,
                    "No agent is running. A Claude Code session with Tasket set up joins the \
                     roll as it starts.",
                )
                .color(t.muted),
            )
            .padding([14.0, 0.0]),
        );
    }
    let mut first = true;
    // By name, as the queue's groups are, so that the keys move down the roll.
    let mut stranded: Vec<&Agent> = model
        .ended_agents()
        .into_iter()
        .filter(|agent| model.open_in(&crate::model::Lane::Agent(agent.id)) > 0)
        .collect();
    stranded.sort_by_key(|agent| agent.name.to_lowercase());
    for agent in live.into_iter().chain(stranded) {
        if !std::mem::take(&mut first) {
            people = people.push(ui::hrule(t));
        }
        people = people.push(person(frame, agent, tasks_of(Owner::Agent(agent.id))));
    }

    let mut unowned = Column::new().spacing(2);
    for group in &groups {
        let whose = match &group.owner {
            Owner::Pool(project) => format!("for anyone on {project}"),
            Owner::Backlog => "backlog".to_owned(),
            _ => continue,
        };
        for task in group.tasks.iter().filter_map(|id| model.task(*id)) {
            unowned = unowned.push(
                row![
                    sentence(frame, mention(frame, task, false)).width(Length::Fill),
                    ui::body(
                        t,
                        if task.status == TaskStatus::Blocked {
                            format!("waits for your answer, {whose}")
                        } else {
                            whose.clone()
                        }
                    )
                    .color(t.muted)
                ]
                .spacing(SPACING)
                .padding([4.0, 0.0]),
            );
        }
    }
    let mut left = column![ask_bar(frame), people].spacing(10);
    if groups
        .iter()
        .any(|group| matches!(group.owner, Owner::Pool(_) | Owner::Backlog))
    {
        left = left.push(
            column![ui::heading(t, "Nobody's yet"), unowned]
                .spacing(4)
                .padding(Padding::ZERO.top(12)),
        );
    }
    let left = scrollable(left.padding(Padding::from([4.0, gutter]).bottom(24)))
        .width(Length::Fill)
        .height(Length::Fill);
    if wide {
        row![
            left,
            scrollable(
                container(aside(frame))
                    .width(ASIDE + gutter)
                    .padding(Padding::ZERO.right(gutter).top(8).bottom(24))
            )
        ]
        .into()
    } else {
        left.into()
    }
}

/// "Ask Paul to ...": the line a new task is typed in.
#[cfg_attr(feature = "tasket", tasket_probe_macros::locate)]
fn ask_bar<'a>(frame: Frame<'a>) -> Element<'a, Message> {
    let t = frame.t;
    let choices: Vec<Whom> = target::choices(frame.model).into_iter().map(Whom).collect();
    let bar = container(
        row![
            ui::body(t, "Ask").size(15),
            pick_list(
                choices,
                Some(Whom(frame.queue.target(frame.model))),
                |whom| { Message::Queue(queue::Message::Target(whom.0)) }
            )
            .text_size(t.size.body)
            .font(MEDIUM)
            .padding([4.0, 11.0])
            .style(t.inline_select())
            .menu_style(t.menu())
            .handle(ui::handle(t)),
            ui::body(t, "to").size(15),
            text_input("change something", frame.queue.draft())
                .id(QUICK_ADD)
                .on_input(|draft| Message::Queue(queue::Message::Draft(draft)))
                .on_paste(|line| Message::Paste(Slot::New, Pasted::Line(line)))
                .on_submit(Message::Queue(queue::Message::Add))
                .size(15)
                .padding(0)
                .style(t.bare_field()),
            row![]
                .push(frame.apps.control(t))
                .push(frame.attached.clip(t, Slot::New))
                .spacing(2)
                .align_y(Alignment::Center),
            button(ui::label(t, "Queue it"))
                .padding(ui::button_padding(t, false))
                .style(t.primary())
                .on_press(Message::Queue(queue::Message::Add)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([5.0, 6.0]).left(18))
    .style(move |_| {
        let edge = frame.attached.edge(t, Slot::New, t.ink);
        theme::outline(frame.attached.ground(t, Slot::New), edge, 1.5, 23.0)
    });
    // A column with or without files: the box keeps the keyboard when the first is pasted.
    let files = frame.queue.beside(t, frame.attached);
    let files = files.map(|files| container(files).padding(Padding::from([0.0, 18.0]).top(6)));
    column![bar].push(files).into()
}

/// Who a new task is for, as the ask bar's sentence names them.
#[derive(Debug, Clone, PartialEq)]
struct Whom(Target);

impl std::fmt::Display for Whom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Target::Agent { name, .. } => f.write_str(name),
            Target::Pool(project) => write!(f, "whoever is free on {project}"),
            Target::Backlog => f.write_str("nobody yet"),
        }
    }
}

type Words<'a> = Vec<Span<'a, TaskId>>;

/// A task named in a sentence: its number and title, which open it. The one the keys
/// act on is marked.
fn mention<'a>(frame: Frame<'a>, task: &'a Task, quiet: bool) -> Words<'a> {
    let t = frame.t;
    let selected = frame.queue.selected() == Some(task.id);
    let mark = |span: Span<'a, TaskId>| {
        if selected {
            span.background(t.accent_tint)
        } else {
            span
        }
        .link(task.id)
    };
    let mut words = vec![
        mark(span(format!("#{} ", task.id)).color(t.muted)),
        mark(span(task.title.as_str()).color(if quiet { t.muted } else { t.ink })),
    ];
    if task.new_comments > 0 {
        let news = format!(" ({} new)", task.new_comments);
        words.push(span(news).color(t.accent_ink).font(MEDIUM).link(task.id));
    }
    words
}

/// What ends a sentence that ends with the task's title: nothing where the title brings
/// its own mark.
fn full_stop(task: &Task) -> &'static str {
    if task.title.trim_end().ends_with(['.', '?', '!']) {
        ""
    } else {
        "."
    }
}

fn sentence<'a>(
    frame: Frame<'a>,
    words: Words<'a>,
) -> iced::widget::text::Rich<'a, TaskId, Message> {
    rich_text(words)
        .on_link_click(Message::Open)
        .size(frame.t.size.lead)
        .color(frame.t.ink)
}

fn person<'a>(frame: Frame<'a>, agent: &'a Agent, tasks: Vec<&'a Task>) -> Element<'a, Message> {
    let t = frame.t;
    let model = frame.model;
    let left = agent.ended_at.is_some();
    let (lead, rest) = match tasks.split_first() {
        Some((lead, rest)) => (Some(*lead), rest),
        None => (None, &[][..]),
    };

    let said = |text: &'static str| span(text);
    let mut line: Words<'a> = vec![
        span(agent.name.as_str()).font(t.display).size(18),
        said(" "),
    ];
    let waits = match (agent.paused, agent.turn) {
        (true, _) => "is paused",
        (false, Turn::Busy) => "is busy in its own session",
        (false, Turn::Idle) => "is idle",
        (false, Turn::Waiting) => "waits for you in its session",
    };
    match lead {
        Some(task) if left => {
            line.push(said("has left. "));
            line.extend(mention(frame, task, false));
            line.push(said(" needs someone."));
        }
        Some(task) if task.status == TaskStatus::Blocked => {
            line.push(said("is waiting for your answer on "));
            line.extend(mention(frame, task, false));
            line.push(said(full_stop(task)));
        }
        Some(task) if task.status == TaskStatus::InProgress => {
            line.push(said(if model.flag(task) == Some(Flag::AgentIdle) {
                "has stopped with "
            } else {
                "is working on "
            }));
            line.extend(mention(frame, task, false));
            line.push(said(if model.flag(task) == Some(Flag::AgentIdle) {
                " still open."
            } else {
                full_stop(task)
            }));
        }
        Some(task) => {
            line.push(span(format!("{waits}. Next is ")));
            line.extend(mention(frame, task, false));
            line.push(said(full_stop(task)));
        }
        None if left => line.push(said("has left.")),
        None => line.push(span(format!("{waits}, with nothing queued."))),
    }

    let mut what = Column::new().spacing(7).push(sentence(frame, line));
    if let Some(task) = lead.filter(|task| task.status == TaskStatus::Blocked) {
        what = what.push(asked(frame, agent, task));
    }
    for task in rest {
        let lead_in = match task.status {
            TaskStatus::Blocked => "Also waiting for your answer on ",
            TaskStatus::InProgress => "Working on ",
            _ => "Then ",
        };
        let mut line: Words<'a> = vec![span(lead_in).color(t.muted)];
        line.extend(mention(frame, task, true));
        line.push(span(full_stop(task)).color(t.muted));
        what = what.push(sentence(frame, line).size(t.size.body));
        if task.status == TaskStatus::Blocked {
            what = what.push(asked(frame, agent, task));
        }
    }

    let side: Element<'a, Message> = match lead {
        // A question of its own stays with who asked it.
        Some(task) if left && task.kind == TaskKind::Task => side_button(
            t,
            "Reassign".to_owned(),
            Message::Queue(queue::Message::AssignMenu(task.id)),
        ),
        None if !left && !agent.paused => {
            let whom = target::choices(model)
                .into_iter()
                .find(|choice| matches!(choice, Target::Agent { name, .. } if *name == agent.name));
            match whom {
                Some(whom) => side_button(
                    t,
                    format!("Give {} a task", agent.name),
                    Message::Queue(queue::Message::AddFor(whom)),
                ),
                None => space().into(),
            }
        }
        _ => {
            let about = match (&agent.note, &agent.project, agent.paused) {
                (_, _, true) => "paused".to_owned(),
                (Some(note), _, _) => note.clone(),
                (None, Some(project), _) => project.clone(),
                (None, None, _) => String::new(),
            };
            container(muted(t, about))
                .padding(Padding::ZERO.top(4))
                .into()
        }
    };

    row![
        ui::tile(t, Some(agent.id), &agent.name, 40.0, left),
        what.width(Length::Fill),
        side
    ]
    .spacing(14)
    .padding([15.0, 0.0])
    .into()
}

fn side_button<'a>(t: T, label: String, message: Message) -> Element<'a, Message> {
    button(ui::small_label(t, label))
        .padding(ui::button_padding(t, true))
        .style(t.quiet())
        .on_press(message)
        .into()
}

/// An agent's question in its own colour, and the line it is answered in.
#[cfg_attr(feature = "tasket", tasket_probe_macros::locate)]
fn asked<'a>(frame: Frame<'a>, agent: &'a Agent, task: &'a Task) -> Element<'a, Message> {
    let t = frame.t;
    let hue = t.hue(Some(agent.id));
    let id = task.id;
    let bubble: Element<'a, Message> = match frame.model.question(task) {
        Some(question) => column![
            row![
                text(format!("{} asks", agent.name))
                    .size(t.size.small)
                    .font(BOLD)
                    .color(hue.ink),
                muted(t, ago(question.at)),
            ]
            .spacing(SPACING),
            text(question.text).size(15).color(t.ink),
        ]
        .spacing(1)
        .into(),
        None => muted(t, "Its question is in the task.").into(),
    };
    let bubble = container(bubble)
        .padding([10.0, 14.0])
        .width(Length::Fill)
        .style(move |_| theme::fill(hue.tint, border::radius(14).top_left(4)));
    // Points are picked in the task, where there is room for them.
    let points = frame
        .model
        .question(task)
        .map_or(0, |question| question.points.len());
    if points > 0 {
        let label = match points {
            1 => "Answer 1 point".to_owned(),
            points => format!("Answer {points} points"),
        };
        return column![
            bubble,
            button(ui::small_label(t, label))
                .padding(ui::button_padding(t, true))
                .style(t.primary())
                .on_press(Message::Answer(id)),
        ]
        .spacing(7)
        .max_width(720)
        .into();
    }
    let draft = frame
        .drafts
        .get(&id)
        .map_or("", |draft| draft.reply.as_str());
    column![
        bubble,
        container(
            row![
                text_input("Your answer", draft)
                    .on_input(move |reply| Message::Reply(id, reply))
                    .on_paste(move |line| Message::Paste(Slot::Task(id), Pasted::Line(line)))
                    .on_submit(Message::SendReply(id))
                    .size(15)
                    .padding(0)
                    .style(t.bare_field()),
                frame.attached.clip(t, Slot::Task(id)),
                button(ui::small_label(t, "Answer"))
                    .padding(ui::button_padding(t, true))
                    .style(t.primary())
                    .on_press(Message::SendReply(id)),
            ]
            .spacing(SPACING)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([5.0, 5.0]).left(14))
        .style(move |_| theme::outline(
            t.paper,
            t.ink,
            1.5,
            border::radius(14).bottom_right(4)
        )),
    ]
    .push(frame.attached.line(t, Slot::Task(id)))
    .spacing(7)
    .max_width(720)
    .into()
}

/// Beside the roll: what was finished lately, and whether the setup needs the user.
fn aside<'a>(frame: Frame<'a>) -> Element<'a, Message> {
    let t = frame.t;
    let mut column = column![ui::heading(t, "Done since yesterday")].spacing(8);
    let finished = frame.model.closed_since(ui::now() - DONE_FOR);
    if finished.is_empty() {
        column = column.push(muted(t, "Nothing was finished in the last day."));
    }
    for task in finished.into_iter().take(DONE_SHOWN) {
        column = column.push(finished_line(frame, task));
    }
    column = column.push(space().height(6)).push(ui::hrule(t));
    column = match frame.integrations.standing() {
        Standing::SetUp => column.push(
            rich_text![
                span("Everything is set up.").font(MEDIUM).color(t.ink),
                span(" The server, the agents' clients and the browsers are under Setup.")
                    .color(t.muted),
            ]
            .on_link_click(iced::never)
            .size(t.size.small),
        ),
        Standing::Checking => column.push(muted(t, "Checking the setup...")),
        standing @ (Standing::Wanted | Standing::Unknown) => column
            .push(if standing == Standing::Wanted {
                muted(t, "A part of Tasket is not set up.").color(t.ask)
            } else {
                muted(t, "The setup could not be checked.").color(t.danger)
            })
            .push(side_button(
                t,
                "Open Setup".to_owned(),
                Message::Show(Screen::Integrations),
            )),
    };
    column.into()
}

fn finished_line<'a>(frame: Frame<'a>, task: &'a Task) -> Row<'a, Message> {
    let t = frame.t;
    let (mark, ink) = match task.status {
        TaskStatus::Cancelled => (Icon::Close, t.muted),
        _ => (Icon::Check, t.done),
    };
    let mut by = task.assignee_name.clone().unwrap_or_default();
    if let Some(at) = task.finished_at {
        if !by.is_empty() {
            by.push_str(", ");
        }
        by.push_str(&ago(at));
    }
    row![
        ui::icon(mark, t.size.body).color(ink),
        column![
            sentence(frame, mention(frame, task, false)).size(t.size.body),
            muted(t, by)
        ]
        .spacing(1)
        .width(Length::Fill),
    ]
    .spacing(9)
}

/// Done: the closed tasks, newest first, each with what its agent said of it.
fn done<'a>(frame: Frame<'a>) -> Element<'a, Message> {
    let t = frame.t;
    let model = frame.model;
    let mut list = column![ui::heading(t, "Done and cancelled, newest first")].spacing(12);
    let groups = model.queue(frame.queue.filter());
    if groups.is_empty() {
        list = list.push(ui::body(t, "No closed tasks.").color(t.muted));
    }
    for task in groups
        .iter()
        .flat_map(|group| &group.tasks)
        .filter_map(|id| model.task(*id))
    {
        let mut line = finished_line(frame, task);
        if let Some(result) = &task.result {
            line = line.push(
                container(ui::body(t, result.as_str()).color(t.muted))
                    .width(Length::FillPortion(1)),
            );
        }
        list = list.push(line);
    }
    scrollable(
        container(list.max_width(980))
            .padding(Padding::from([8.0, ui::gutter(t)]).bottom(24))
            .width(Length::Fill),
    )
    .height(Length::Fill)
    .into()
}

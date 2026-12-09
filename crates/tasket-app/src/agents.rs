//! The agents (plan section 10, Agents): what the user can do to one, and Roll call's list
//! of them all. Sessions that ended wait behind a toggle, as every Claude Code session
//! registers (Phase 1 results). Lanes lists the agents in its rail and shows an agent's
//! controls in its lane.

use std::fmt;

use iced::widget::{
    Column, Row, button, column, container, pick_list, row, scrollable, text_input,
};
use iced::{Alignment, Element, Length, Task};
use tasket_types::{Agent, AgentId, AgentPatch, AutoTake};

use crate::app::{Action, Message as AppMessage, Shortcut};
use crate::model::Model;
use crate::theme::{self, T};
use crate::ui::{self, SPACING, ago, muted};

#[derive(Debug, Default)]
pub(crate) struct State {
    selected: Option<AgentId>,
    show_ended: bool,
    renaming: Option<(AgentId, String)>,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Select(AgentId),
    Pause(AgentId, bool),
    Scope(AgentId, Scope),
    Forget(AgentId),
    ToggleEnded,
    Rename(AgentId, String),
    RenameText(String),
    RenameSave,
    RenameCancel,
}

/// The auto-take setting, in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scope(AutoTake);

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            AutoTake::Named => "Takes its own tasks",
            AutoTake::NamedAndProject => "Takes its own and its project's",
        })
    }
}

const SCOPES: [Scope; 2] = [Scope(AutoTake::Named), Scope(AutoTake::NamedAndProject)];

impl State {
    pub(crate) fn update(&mut self, message: Message, _model: &Model) -> Task<AppMessage> {
        let patch = |id, patch| Task::done(AppMessage::Act(Action::PatchAgent(id, patch)));
        match message {
            Message::Select(id) => self.selected = Some(id),
            Message::Pause(id, paused) => {
                return patch(
                    id,
                    AgentPatch {
                        paused: Some(paused),
                        ..AgentPatch::default()
                    },
                );
            }
            Message::Scope(id, Scope(auto_take)) => {
                return patch(
                    id,
                    AgentPatch {
                        auto_take: Some(auto_take),
                        ..AgentPatch::default()
                    },
                );
            }
            Message::Forget(id) => return Task::done(AppMessage::Act(Action::Forget(id))),
            Message::ToggleEnded => self.show_ended = !self.show_ended,
            Message::Rename(id, name) => self.renaming = Some((id, name)),
            Message::RenameText(name) => {
                if let Some((_, draft)) = &mut self.renaming {
                    *draft = name;
                }
            }
            Message::RenameSave => {
                if let Some((id, name)) = self.renaming.take() {
                    let name = name.trim().to_owned();
                    if !name.is_empty() {
                        return patch(
                            id,
                            AgentPatch {
                                name: Some(name),
                                ..AgentPatch::default()
                            },
                        );
                    }
                }
            }
            Message::RenameCancel => self.renaming = None,
        }
        Task::none()
    }

    pub(crate) fn give_back(&mut self, agent: AgentId, name: String) {
        if self.renaming.is_none() {
            self.renaming = Some((agent, name));
        }
    }

    /// An agent the server forgot is no longer selected or being renamed.
    pub(crate) fn forgotten(&mut self, agent: AgentId) {
        if self.selected == Some(agent) {
            self.selected = None;
        }
        if self.renaming.as_ref().is_some_and(|(id, _)| *id == agent) {
            self.renaming = None;
        }
    }

    /// The keys on Roll call's list of agents.
    pub(crate) fn key(&mut self, key: Shortcut, model: &Model) -> Task<AppMessage> {
        let shown: Vec<&Agent> = self.shown(model);
        let at = self
            .selected
            .and_then(|id| shown.iter().position(|agent| agent.id == id));
        match key {
            Shortcut::Down => {
                self.selected = match at {
                    Some(at) => shown.get(at + 1).or(shown.get(at)).map(|a| a.id),
                    None => shown.first().map(|a| a.id),
                };
            }
            Shortcut::Up => {
                self.selected = match at {
                    Some(at) => shown.get(at.saturating_sub(1)).map(|a| a.id),
                    None => shown.last().map(|a| a.id),
                };
            }
            Shortcut::Pause => {
                if let Some(agent) = at.map(|at| shown[at]) {
                    return self.update(Message::Pause(agent.id, !agent.paused), model);
                }
            }
            Shortcut::Enter => {
                let current = at.and_then(|at| model.current_task(shown[at].id));
                if let Some(task) = current {
                    return Task::done(AppMessage::Open(task.id));
                }
            }
            Shortcut::Escape => {
                self.renaming = None;
                self.selected = None;
            }
            _ => {}
        }
        Task::none()
    }

    fn shown<'a>(&self, model: &'a Model) -> Vec<&'a Agent> {
        let mut shown = model.live_agents();
        if self.show_ended {
            shown.extend(model.ended_agents());
        }
        shown
    }

    pub(crate) fn shows_ended(&self) -> bool {
        self.show_ended
    }

    /// The field the agent is renamed in, while it is.
    pub(crate) fn renaming_field<'a>(
        &'a self,
        t: T,
        agent: AgentId,
    ) -> Option<Element<'a, AppMessage>> {
        let (renaming, draft) = self.renaming.as_ref()?;
        (*renaming == agent).then(|| {
            row![
                text_input("Name", draft)
                    .on_input(|name| AppMessage::Agents(Message::RenameText(name)))
                    .on_submit(AppMessage::Agents(Message::RenameSave))
                    .size(t.size.body)
                    .padding([5.0, 9.0])
                    .width(200)
                    .style(t.field()),
                small(t, "Save", true, Message::RenameSave),
                small(t, "Cancel", false, Message::RenameCancel),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        })
    }

    /// What the user can do to an agent: pause it, rename it, say what it takes by itself,
    /// or forget it once its session ended.
    pub(crate) fn controls<'a>(&'a self, t: T, agent: &'a Agent) -> Element<'a, AppMessage> {
        let id = agent.id;
        if let Some(field) = self.renaming_field(t, id) {
            return field;
        }
        let rename = small(t, "Rename", false, Message::Rename(id, agent.name.clone()));
        let mut actions = Row::new().spacing(SPACING).align_y(Alignment::Center);
        if agent.ended_at.is_some() {
            actions = actions
                .push(small(t, "Forget", false, Message::Forget(id)))
                .push(rename);
        } else {
            actions = actions
                .push(small(
                    t,
                    if agent.paused { "Resume" } else { "Pause" },
                    false,
                    Message::Pause(id, !agent.paused),
                ))
                .push(rename)
                .push(
                    pick_list(SCOPES, Some(Scope(agent.auto_take)), move |scope| {
                        AppMessage::Agents(Message::Scope(id, scope))
                    })
                    .text_size(t.size.small)
                    .padding([4.0, 10.0])
                    .style(t.select())
                    .menu_style(t.menu())
                    .handle(ui::handle(t)),
                );
        }
        actions.into()
    }

    /// Roll call's Agents: every agent with its facts and controls.
    pub(crate) fn view<'a>(&'a self, t: T, model: &'a Model) -> Element<'a, AppMessage> {
        let mut list = Column::new().spacing(SPACING);
        let live = model.live_agents();
        if live.is_empty() {
            list = list.push(ui::body(
                t,
                "No agent is running. A Claude Code session with Tasket set up registers as it starts.",
            ).color(t.muted));
        }
        for agent in live {
            list = list.push(self.card(t, model, agent));
        }
        let ended = model.ended_agents();
        if !ended.is_empty() {
            list = list.push(
                button(muted(t, ended_toggle(self.show_ended, ended.len())))
                    .padding([4.0, 6.0])
                    .style(t.ghost())
                    .on_press(AppMessage::Agents(Message::ToggleEnded)),
            );
            if self.show_ended {
                for agent in ended {
                    list = list.push(self.card(t, model, agent));
                }
            }
        }
        scrollable(list.padding([0.0, ui::gutter(t)]))
            .height(Length::Fill)
            .into()
    }

    fn card<'a>(&'a self, t: T, model: &'a Model, agent: &'a Agent) -> Element<'a, AppMessage> {
        let id = agent.id;
        let ended = agent.ended_at.is_some();
        let mut about = column![
            iced::widget::text(agent.name.as_str())
                .size(18)
                .font(t.display)
                .color(t.ink),
            muted(t, facts(agent)),
        ]
        .spacing(2);
        if let Some(note) = &agent.note {
            about = about.push(ui::body(t, note.as_str()));
        }
        let mut work = Row::new().spacing(SPACING).align_y(Alignment::Center);
        if let Some(task) = model.current_task(id) {
            work = work.push(
                button(ui::body(t, format!("Now #{} {}", task.id, task.title)))
                    .style(t.ghost())
                    .padding(0)
                    .on_press(AppMessage::Open(task.id)),
            );
        }
        let queued = model.queued_for(id);
        if queued > 0 {
            work = work.push(muted(t, format!("{queued} queued")));
        }
        about = about.push(work).push(self.controls(t, agent));

        let selected = self.selected == Some(id);
        iced::widget::mouse_area(
            container(row![ui::tile(t, Some(id), &agent.name, 40.0, ended), about].spacing(14))
                .padding(14)
                .width(Length::Fill)
                .style(move |_| {
                    theme::outline(
                        t.paper,
                        if selected { t.ink } else { t.line },
                        if selected { 1.5 } else { 1.0 },
                        t.panel_radius,
                    )
                }),
        )
        .on_press(AppMessage::Agents(Message::Select(id)))
        .into()
    }
}

/// "Claude Code in shop-web, idle, seen 2 min ago".
pub(crate) fn facts(agent: &Agent) -> String {
    let mut facts = match &agent.project {
        Some(project) => format!("{} in {project}", agent.client),
        None => agent.client.to_string(),
    };
    let state = if agent.ended_at.is_some() {
        "session ended".to_owned()
    } else if agent.paused {
        format!("{}, paused", agent.turn)
    } else {
        agent.turn.to_string()
    };
    facts.push_str(&format!(", {state}, seen {}", ago(agent.last_seen)));
    facts
}

pub(crate) fn ended_toggle(shown: bool, count: usize) -> String {
    match (shown, count) {
        (true, _) => "Hide the ended sessions".to_owned(),
        (false, 1) => "Show the ended session".to_owned(),
        (false, count) => format!("Show {count} ended sessions"),
    }
}

fn small<'a>(t: T, label: &'a str, main: bool, message: Message) -> Element<'a, AppMessage> {
    let button = button(ui::small_label(t, label)).padding(ui::button_padding(t, true));
    if main {
        button.style(t.primary())
    } else {
        button.style(t.quiet())
    }
    .on_press(AppMessage::Agents(message))
    .into()
}

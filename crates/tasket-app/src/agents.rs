//! The agents view (plan section 10, Agents): each live agent with its note, project,
//! current task, queue and last-seen time, and what the user can do to it. Sessions that
//! ended wait behind a toggle, as every Claude Code session registers (Phase 1 results).

use std::fmt;

use iced::widget::{
    Column, button, column, container, mouse_area, pick_list, row, scrollable, space, text,
    text_input,
};
use iced::{Alignment, Element, Length, Task};
use tasket_types::{Agent, AgentId, AgentPatch, AutoTake};

use crate::app::{Action, Message as AppMessage, Shortcut};
use crate::model::Model;
use crate::ui::{PADDING, SPACING, ago, heading, muted};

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

    pub(crate) fn view<'a>(&'a self, model: &'a Model) -> Element<'a, AppMessage> {
        let mut list = Column::new().spacing(SPACING);
        let live = model.live_agents();
        if live.is_empty() {
            list = list.push(muted(
                "No agent is running. A Claude Code session with Tasket set up registers as it starts.",
            ));
        }
        for agent in live {
            list = list.push(self.card(model, agent));
        }
        let ended = model.ended_agents();
        if !ended.is_empty() {
            let label = match (self.show_ended, ended.len()) {
                (true, _) => "Hide the ended sessions".to_owned(),
                (false, 1) => "Show the ended session".to_owned(),
                (false, count) => format!("Show {count} ended sessions"),
            };
            list = list.push(
                button(text(label).size(13))
                    .style(button::text)
                    .on_press(AppMessage::Agents(Message::ToggleEnded)),
            );
            if self.show_ended {
                for agent in ended {
                    list = list.push(self.card(model, agent));
                }
            }
        }
        scrollable(list.padding(PADDING))
            .height(Length::Fill)
            .into()
    }

    fn card<'a>(&'a self, model: &'a Model, agent: &'a Agent) -> Element<'a, AppMessage> {
        let id = agent.id;
        let name: Element<'a, AppMessage> = match &self.renaming {
            Some((renaming, draft)) if *renaming == id => row![
                text_input("Name", draft)
                    .on_input(|name| AppMessage::Agents(Message::RenameText(name)))
                    .on_submit(AppMessage::Agents(Message::RenameSave))
                    .width(200),
                button(text("Save").size(13)).on_press(AppMessage::Agents(Message::RenameSave)),
                button(text("Cancel").size(13))
                    .style(button::text)
                    .on_press(AppMessage::Agents(Message::RenameCancel)),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .into(),
            _ => heading(agent.name.clone()).into(),
        };
        let ended = agent.ended_at.is_some();
        let state = if ended {
            "session ended".to_owned()
        } else if agent.paused {
            format!("{}, paused", agent.turn)
        } else {
            agent.turn.to_string()
        };
        let mut facts = vec![agent.client.to_string()];
        if let Some(project) = &agent.project {
            facts.push(project.clone());
        }
        facts.push(state);
        facts.push(format!("seen {}", ago(agent.last_seen)));

        let mut card = column![
            row![name, muted(facts.join(" · "))]
                .spacing(SPACING)
                .align_y(Alignment::Center)
        ]
        .spacing(4);
        if let Some(note) = &agent.note {
            card = card.push(text(note).size(14));
        }
        let queued = model.queued_for(id);
        let mut work = row![].spacing(SPACING).align_y(Alignment::Center);
        if let Some(task) = model.current_task(id) {
            work = work.push(
                button(text(format!("Now: #{} {}", task.id, task.title)).size(13))
                    .style(button::text)
                    .padding(0)
                    .on_press(AppMessage::Open(task.id)),
            );
        }
        if queued > 0 {
            work = work.push(muted(format!("{queued} queued")));
        }
        card = card.push(work);

        let mut actions = row![].spacing(SPACING).align_y(Alignment::Center);
        if ended {
            actions = actions.push(
                button(text("Forget").size(13))
                    .style(button::secondary)
                    .on_press(AppMessage::Agents(Message::Forget(id))),
            );
        } else {
            actions = actions
                .push(
                    button(text(if agent.paused { "Resume" } else { "Pause" }).size(13))
                        .style(button::secondary)
                        .on_press(AppMessage::Agents(Message::Pause(id, !agent.paused))),
                )
                .push(
                    pick_list(SCOPES, Some(Scope(agent.auto_take)), move |scope| {
                        AppMessage::Agents(Message::Scope(id, scope))
                    })
                    .text_size(13),
                );
        }
        actions = actions.push(space::horizontal()).push(
            button(text("Rename").size(13))
                .style(button::text)
                .on_press(AppMessage::Agents(Message::Rename(id, agent.name.clone()))),
        );
        card = card.push(actions);

        let selected = self.selected == Some(id);
        mouse_area(
            container(card)
                .padding(PADDING)
                .width(Length::Fill)
                .style(if selected {
                    container::bordered_box
                } else {
                    container::rounded_box
                }),
        )
        .on_press(AppMessage::Agents(Message::Select(id)))
        .into()
    }
}

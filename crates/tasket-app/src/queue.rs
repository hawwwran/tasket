//! The queue view (plan section 10, Queue): a quick-add line, filters, and the open
//! tasks grouped by who they are for, questions for the user first.

use iced::advanced::widget::operate;
use iced::advanced::widget::operation::focusable;
use iced::widget::{
    Column, button, center, column, container, opaque, pick_list, row, scrollable, space, stack,
    text, text_input,
};
use iced::{Alignment, Element, Length, Task};
use tasket_types::{AgentId, AgentPatch, Place, TaskId, TaskStatus};

use crate::app::{Action, Message as AppMessage, Shortcut};
use crate::model::{Filter, Flag, Group, Model, Owner, Show};
use crate::target::{self, Target};
use crate::ui::{self, PADDING, SPACING, heading, muted, status_text};

const QUICK_ADD: &str = "quick-add";

#[derive(Debug, Default)]
pub(crate) struct State {
    filter: Filter,
    selected: Option<TaskId>,
    draft: String,
    /// The quick-add target; the last one used is offered again.
    target: Option<Target>,
    /// The task whose assign menu is open, and the menu's highlighted entry.
    assigning: Option<(TaskId, usize)>,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Draft(String),
    Target(Target),
    Add,
    Show(Show),
    AgentFilter(AgentChoice),
    ProjectFilter(ProjectChoice),
    Click(TaskId),
    Move(TaskId, Place),
    AssignMenu(TaskId),
    Assign(TaskId, Target),
    CloseMenu,
}

/// An entry of the agent filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentChoice(Option<(AgentId, String)>);

impl std::fmt::Display for AgentChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Some((_, name)) => f.write_str(name),
            None => f.write_str("Every agent"),
        }
    }
}

/// An entry of the project filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectChoice(Option<String>);

impl std::fmt::Display for ProjectChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.as_deref().unwrap_or("Every project"))
    }
}

impl State {
    pub(crate) fn update(&mut self, message: Message, model: &Model) -> Task<AppMessage> {
        match message {
            Message::Draft(draft) => self.draft = draft,
            Message::Target(target) => self.target = Some(target),
            Message::Add => {
                let body = self.draft.trim().to_owned();
                if body.is_empty() {
                    return Task::none();
                }
                let target = self.target(model);
                self.draft.clear();
                // The field lets go of the keyboard, so j and k move in the list again.
                return Task::batch([
                    Task::done(AppMessage::Act(Action::Create(Box::new(
                        target.new_task(body),
                    )))),
                    operate(focusable::unfocus()),
                ]);
            }
            Message::Show(show) => {
                self.filter.show = show;
                self.selected = None;
            }
            // The selection may be filtered out, and keys would act on a hidden task.
            Message::AgentFilter(AgentChoice(agent)) => {
                self.filter.agent = agent.map(|(id, _)| id);
                self.selected = None;
            }
            Message::ProjectFilter(ProjectChoice(project)) => {
                self.filter.project = project;
                self.selected = None;
            }
            // A click selects; a click on the selected task opens it.
            Message::Click(id) if self.selected == Some(id) => {
                return Task::done(AppMessage::Open(id));
            }
            Message::Click(id) => self.selected = Some(id),
            Message::Move(id, place) => {
                return act(Action::Patch(
                    id,
                    tasket_types::TaskPatch {
                        place: Some(place),
                        ..Default::default()
                    },
                ));
            }
            Message::AssignMenu(id) => {
                self.selected = Some(id);
                self.assigning = Some((id, 0));
            }
            Message::Assign(id, target) => {
                self.assigning = None;
                return act(Action::Patch(id, target.patch()));
            }
            Message::CloseMenu => self.assigning = None,
        }
        Task::none()
    }

    /// An agent the server forgot no longer filters the queue.
    pub(crate) fn forgotten(&mut self, agent: AgentId) {
        if self.filter.agent == Some(agent) {
            self.filter.agent = None;
        }
    }

    pub(crate) fn give_back(&mut self, draft: String) {
        if self.draft.is_empty() {
            self.draft = draft;
        }
    }

    pub(crate) fn key(&mut self, key: Shortcut, model: &Model) -> Task<AppMessage> {
        if let Some((task, highlighted)) = self.assigning {
            let choices = target::choices(model);
            return match key {
                Shortcut::Down | Shortcut::Up => {
                    let last = choices.len().saturating_sub(1);
                    let next = if key == Shortcut::Down {
                        (highlighted + 1).min(last)
                    } else {
                        highlighted.saturating_sub(1)
                    };
                    self.assigning = Some((task, next));
                    Task::none()
                }
                Shortcut::Enter => match choices.into_iter().nth(highlighted) {
                    Some(target) => self.update(Message::Assign(task, target), model),
                    None => Task::none(),
                },
                Shortcut::Escape => {
                    self.assigning = None;
                    Task::none()
                }
                _ => Task::none(),
            };
        }
        let groups = model.queue(&self.filter);
        let order: Vec<TaskId> = groups
            .iter()
            .flat_map(|group| group.tasks.clone())
            .collect();
        let at = self
            .selected
            .and_then(|id| order.iter().position(|&task| task == id));
        match key {
            Shortcut::Down => {
                self.selected = match at {
                    Some(at) => order.get(at + 1).or(order.get(at)).copied(),
                    None => order.first().copied(),
                };
            }
            Shortcut::Up => {
                self.selected = match at {
                    Some(at) => order.get(at.saturating_sub(1)).copied(),
                    None => order.last().copied(),
                };
            }
            Shortcut::MoveUp | Shortcut::MoveDown => {
                if let Some(id) = self.selected
                    && let Some(place) = neighbour(model, &groups, id, key)
                {
                    return self.update(Message::Move(id, place), model);
                }
            }
            Shortcut::Enter => {
                if let Some(id) = self.selected {
                    return Task::done(AppMessage::Open(id));
                }
            }
            Shortcut::New => return iced::widget::operation::focus(QUICK_ADD),
            Shortcut::Assign => {
                if let Some(id) = self.selected {
                    self.assigning = Some((id, 0));
                }
            }
            Shortcut::Pause => {
                let agent = self
                    .selected
                    .and_then(|id| model.task(id))
                    .and_then(|task| task.assignee)
                    .and_then(|agent| model.agent(agent));
                if let Some(agent) = agent {
                    return act(Action::PatchAgent(
                        agent.id,
                        AgentPatch {
                            paused: Some(!agent.paused),
                            ..Default::default()
                        },
                    ));
                }
            }
            Shortcut::Escape => self.selected = None,
            Shortcut::Comment | Shortcut::Screen(_) => {}
        }
        Task::none()
    }

    /// The live choice the user picked: the stored one only names it, while the agent's
    /// project and label may have changed since.
    fn target(&self, model: &Model) -> Target {
        target::choices(model)
            .into_iter()
            .find(|choice| Some(choice) == self.target.as_ref())
            .unwrap_or(Target::Backlog)
    }

    pub(crate) fn view<'a>(&'a self, model: &'a Model) -> Element<'a, AppMessage> {
        let choices = target::choices(model);
        let add = row![
            text_input("New task: what should change?", &self.draft)
                .id(QUICK_ADD)
                .on_input(|draft| AppMessage::Queue(Message::Draft(draft)))
                .on_submit(AppMessage::Queue(Message::Add))
                .padding(6),
            pick_list(choices.clone(), Some(self.target(model)), |target| {
                AppMessage::Queue(Message::Target(target))
            })
            .text_size(13),
            button(text("Add").size(14)).on_press(AppMessage::Queue(Message::Add)),
        ]
        .spacing(SPACING)
        .align_y(Alignment::Center);

        let list = self.groups(model);
        let page = column![
            add,
            self.filters(model),
            scrollable(list).height(Length::Fill)
        ]
        .spacing(SPACING)
        .padding(PADDING);

        match self.assigning {
            Some((task, highlighted)) => stack![
                page,
                opaque(
                    center(assign_menu(task, highlighted, choices)).style(|theme| {
                        container::Style {
                            background: Some(
                                iced::Color {
                                    a: 0.5,
                                    ..theme.palette().background
                                }
                                .into(),
                            ),
                            ..container::Style::default()
                        }
                    })
                )
            ]
            .into(),
            None => page.into(),
        }
    }

    fn filters<'a>(&'a self, model: &'a Model) -> Element<'a, AppMessage> {
        let show = |label: &'static str, show: Show| {
            button(text(label).size(13))
                .style(if self.filter.show == show {
                    button::secondary
                } else {
                    button::text
                })
                .on_press(AppMessage::Queue(Message::Show(show)))
        };
        let mut agents = vec![AgentChoice(None)];
        agents.extend(
            model
                .live_agents()
                .into_iter()
                .chain(model.ended_agents())
                .map(|agent| AgentChoice(Some((agent.id, agent.name.clone())))),
        );
        let agent = agents
            .iter()
            .find(|choice| choice.0.as_ref().map(|(id, _)| *id) == self.filter.agent)
            .cloned();
        let mut projects = vec![ProjectChoice(None)];
        projects.extend(model.projects().map(|p| ProjectChoice(Some(p.to_owned()))));
        row![
            show("Open", Show::Open),
            show("Closed", Show::Closed),
            space::horizontal(),
            pick_list(agents, agent, |choice| AppMessage::Queue(
                Message::AgentFilter(choice)
            ))
            .text_size(13),
            pick_list(
                projects,
                Some(ProjectChoice(self.filter.project.clone())),
                |choice| AppMessage::Queue(Message::ProjectFilter(choice))
            )
            .text_size(13),
        ]
        .spacing(SPACING)
        .align_y(Alignment::Center)
        .into()
    }

    fn groups<'a>(&'a self, model: &'a Model) -> Element<'a, AppMessage> {
        let groups = model.queue(&self.filter);
        if groups.is_empty() {
            return muted(match self.filter.show {
                Show::Open => "Nothing queued. Add a task above, or file one from the browser.",
                Show::Closed => "No closed tasks.",
            })
            .into();
        }
        let mut list = Column::new().spacing(SPACING * 2.0);
        for group in &groups {
            let mut tasks = Column::new().spacing(2);
            for (at, &id) in group.tasks.iter().enumerate() {
                if let Some(row) = self.task_row(model, group, at, id) {
                    tasks = tasks.push(row);
                }
            }
            list = list.push(column![owner_heading(model, &group.owner), tasks].spacing(4));
        }
        list.into()
    }

    fn task_row<'a>(
        &'a self,
        model: &'a Model,
        group: &Group,
        at: usize,
        id: TaskId,
    ) -> Option<Element<'a, AppMessage>> {
        let task = model.task(id)?;
        let selected = self.selected == Some(id);
        let mut line = row![
            muted(format!("#{id}")).width(48),
            text(&task.title).size(14).width(Length::Fill),
        ]
        .spacing(SPACING)
        .align_y(Alignment::Center);
        if matches!(group.owner, Owner::Questions | Owner::Closed)
            && let Some(name) = &task.assignee_name
        {
            line = line.push(muted(name.clone()));
        }
        match model.flag(task) {
            Some(Flag::AgentEnded) => {
                line = line.push(
                    text("session ended: reassign")
                        .size(12)
                        .style(text::warning),
                );
            }
            Some(Flag::AgentIdle) => {
                line = line.push(text("agent idle").size(12).style(text::warning));
            }
            None => {}
        }
        line = line.push(status_text(task.status));
        // Questions mixes agents' queues, so a task moves within its own group only, as
        // with Alt+Up and Alt+Down.
        if task.status.is_open() && group.owner != Owner::Questions {
            let up = step(model, group, at, true);
            let down = step(model, group, at, false);
            line = line
                .push(small("↑", up.map(|place| Message::Move(id, place))))
                .push(small("↓", down.map(|place| Message::Move(id, place))))
                .push(small("Assign", Some(Message::AssignMenu(id))));
        }
        Some(
            button(line)
                .width(Length::Fill)
                .padding([4.0, 8.0])
                .style(move |theme, status| {
                    if selected {
                        ui::selected(theme)
                    } else {
                        button::text(theme, status)
                    }
                })
                .on_press(AppMessage::Queue(Message::Click(id)))
                .into(),
        )
    }
}

fn act(action: Action) -> Task<AppMessage> {
    Task::done(AppMessage::Act(action))
}

/// Where a task moves for Alt+Up or Alt+Down: before or after its neighbour in its group.
fn neighbour(model: &Model, groups: &[Group], id: TaskId, key: Shortcut) -> Option<Place> {
    let group = groups.iter().find(|group| group.tasks.contains(&id))?;
    let at = group.tasks.iter().position(|&task| task == id)?;
    step(model, group, at, key == Shortcut::MoveUp)
}

/// Where the task at `at` moves one step up or down in its group. Questions mixes
/// agents' queues, and the task in progress shows first whatever its position, so
/// nothing moves there, past it, or it.
fn step(model: &Model, group: &Group, at: usize, up: bool) -> Option<Place> {
    if matches!(group.owner, Owner::Questions | Owner::Closed) {
        return None;
    }
    let in_progress = |id: TaskId| {
        model
            .task(id)
            .is_some_and(|task| task.status == TaskStatus::InProgress)
    };
    let next = *group
        .tasks
        .get(if up { at.checked_sub(1)? } else { at + 1 })?;
    if in_progress(group.tasks[at]) || in_progress(next) {
        return None;
    }
    Some(if up {
        Place::Before(next)
    } else {
        Place::After(next)
    })
}

fn small(label: &str, on_press: Option<Message>) -> Element<'_, AppMessage> {
    button(text(label).size(12))
        .padding([2.0, 6.0])
        .style(button::text)
        .on_press_maybe(on_press.map(AppMessage::Queue))
        .into()
}

fn owner_heading<'a>(model: &'a Model, owner: &Owner) -> Element<'a, AppMessage> {
    match owner {
        Owner::Questions => heading("Questions for you").into(),
        Owner::Agent(id) => match model.agent(*id) {
            Some(agent) => {
                let mut line = row![heading(agent.name.clone())].spacing(SPACING);
                if let Some(note) = &agent.note {
                    line = line.push(muted(note.clone()));
                }
                let state = if agent.ended_at.is_some() {
                    "session ended".to_owned()
                } else if agent.paused {
                    format!("{}, paused", agent.turn)
                } else {
                    agent.turn.to_string()
                };
                line.push(muted(state)).align_y(Alignment::End).into()
            }
            None => heading("A forgotten agent").into(),
        },
        Owner::Pool(project) => heading(format!("Project pool: {project}")).into(),
        Owner::Backlog => heading("Backlog").into(),
        Owner::Closed => heading("Closed, newest first").into(),
    }
}

fn assign_menu<'a>(
    task: TaskId,
    highlighted: usize,
    choices: Vec<Target>,
) -> Element<'a, AppMessage> {
    let mut list = Column::new().spacing(2);
    for (at, target) in choices.into_iter().enumerate() {
        list = list.push(
            button(text(target.to_string()).size(14))
                .width(Length::Fill)
                .style(if at == highlighted {
                    button::primary
                } else {
                    button::text
                })
                .on_press(AppMessage::Queue(Message::Assign(task, target))),
        );
    }
    container(
        column![
            heading(format!("Assign #{task} to")),
            scrollable(list).height(Length::Shrink),
            row![
                muted("↑↓ and Enter, Esc to close"),
                space::horizontal(),
                button(text("Close").size(13))
                    .style(button::secondary)
                    .on_press(AppMessage::Queue(Message::CloseMenu)),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(SPACING),
    )
    .padding(PADDING)
    .max_width(460)
    .style(container::bordered_box)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_tests::snapshot;

    #[test]
    fn nothing_moves_past_the_task_in_progress() {
        let mut model = Model::default();
        let load = model.start_load();
        model.finish_load(load, snapshot());
        let groups = model.queue(&Filter::default());
        // Paul's: #14 in progress, then #15 queued.
        let paul = groups.iter().find(|group| group.tasks == [14, 15]).unwrap();
        assert_eq!(step(&model, paul, 1, true), None);
        assert_eq!(step(&model, paul, 0, false), None);
        let pool = groups
            .iter()
            .find(|group| matches!(group.owner, Owner::Pool(_)))
            .unwrap();
        assert_eq!(
            step(&model, pool, 0, true),
            None,
            "the first has no task above"
        );
    }
}

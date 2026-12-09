//! The queue (plan section 10, Queue): which tasks are listed, the one the keys act on,
//! the line a new task is typed in, and the menu that hands a task to someone else. The
//! layouts draw it (lanes and roll modules); what it holds and does is the same in both.

use iced::advanced::widget::operate;
use iced::advanced::widget::operation::focusable;
use iced::widget::{Column, button, column, container, row, scrollable, space};
use iced::{Alignment, Element, Length, Task};
use tasket_types::{AgentPatch, Place, TaskId, TaskKind, TaskStatus};

use crate::app::{Action, Message as AppMessage, Shortcut};
use crate::model::{Filter, Group, Lane, Model, Owner, Show};
use crate::target::{self, Target};
use crate::theme::{self, Layout, T};
use crate::ui::{self, SPACING, heading, muted};

/// The id of the field a new task is typed in, in either layout.
pub(crate) const QUICK_ADD: &str = "quick-add";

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
    /// The field is for this target, and takes the keyboard.
    AddFor(Target),
    Add,
    Show(Show),
    Move(TaskId, Place),
    AssignMenu(TaskId),
    Assign(TaskId, Target),
    CloseMenu,
}

impl State {
    pub(crate) fn update(&mut self, message: Message, model: &Model) -> Task<AppMessage> {
        match message {
            Message::Draft(draft) => self.draft = draft,
            Message::Target(target) => self.target = Some(target),
            Message::AddFor(target) => {
                self.target = Some(target);
                return iced::widget::operation::focus(QUICK_ADD);
            }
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
            // The selection may be filtered out, and keys would act on a hidden task.
            Message::Show(show) => {
                self.filter.show = show;
                self.selected = None;
            }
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

    pub(crate) fn filter(&self) -> &Filter {
        &self.filter
    }

    pub(crate) fn selected(&self) -> Option<TaskId> {
        self.selected
    }

    pub(crate) fn draft(&self) -> &str {
        &self.draft
    }

    pub(crate) fn is_assigning(&self) -> bool {
        self.assigning.is_some()
    }

    /// The task the user opened is the one the keys act on.
    pub(crate) fn select(&mut self, task: TaskId) {
        self.selected = Some(task);
    }

    pub(crate) fn set_lane(&mut self, lane: Lane) {
        if self.filter.lane != lane {
            // Nothing closed waits for the user.
            if lane == Lane::NeedsYou {
                self.filter.show = Show::Open;
            }
            self.filter.lane = lane;
            self.selected = None;
        }
    }

    /// Lanes lists every lane's questions first; Roll call shows every lane at once and
    /// keeps a question with its agent.
    pub(crate) fn arrange(&mut self, layout: Layout) {
        self.filter.questions_first = layout == Layout::Lanes;
        if layout == Layout::RollCall {
            self.set_lane(Lane::All);
        }
    }

    /// An agent the server forgot has no lane.
    pub(crate) fn forgotten(&mut self, agent: tasket_types::AgentId) {
        if self.filter.lane == Lane::Agent(agent) {
            self.set_lane(Lane::All);
        }
    }

    pub(crate) fn deleted(&mut self, task: TaskId) {
        if self.selected == Some(task) {
            self.selected = None;
        }
        if self.assigning.is_some_and(|(of, _)| of == task) {
            self.assigning = None;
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
                // A question of its own stays with who asked it.
                if let Some(id) = self.selected
                    && model
                        .task(id)
                        .is_some_and(|task| task.kind == TaskKind::Task)
                {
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
            Shortcut::Comment | Shortcut::Layout | Shortcut::Screen(_) => {}
        }
        Task::none()
    }

    /// Who a new task is for when the lane says it: an agent's lane, a pool, the backlog.
    /// A lane of a session that ended takes no new task.
    pub(crate) fn lane_target(&self, model: &Model) -> Option<Target> {
        match &self.filter.lane {
            Lane::Agent(id) => {
                let agent = model.agent(*id)?;
                target::choices(model).into_iter().find(
                    |choice| matches!(choice, Target::Agent { name, .. } if *name == agent.name),
                )
            }
            Lane::Pool(project) => Some(Target::Pool(project.clone())),
            Lane::Backlog => Some(Target::Backlog),
            Lane::All | Lane::NeedsYou => None,
        }
    }

    /// Who a new task is for: the lane's own target, else the live choice the user
    /// picked. The stored one only names it, while the agent's project and label may
    /// have changed since.
    pub(crate) fn target(&self, model: &Model) -> Target {
        self.lane_target(model)
            .or_else(|| {
                target::choices(model)
                    .into_iter()
                    .find(|choice| Some(choice) == self.target.as_ref())
            })
            .unwrap_or(Target::Backlog)
    }

    /// The menu that hands a task to someone else, when it is open.
    pub(crate) fn assign_menu<'a>(&self, t: T, model: &Model) -> Option<Element<'a, AppMessage>> {
        let (task, highlighted) = self.assigning?;
        let mut list = Column::new().spacing(2);
        for (at, target) in target::choices(model).into_iter().enumerate() {
            list = list.push(
                button(ui::body(t, target.to_string()))
                    .width(Length::Fill)
                    .padding([7.0, 10.0])
                    .style(t.choice(at == highlighted))
                    .on_press(AppMessage::Queue(Message::Assign(task, target))),
            );
        }
        Some(
            container(
                column![
                    heading(t, format!("Give #{task} to")),
                    scrollable(list).height(Length::Shrink),
                    row![
                        muted(t, "Arrow keys and Enter, Esc to close"),
                        space::horizontal(),
                        button(ui::small_label(t, "Close"))
                            .padding(ui::button_padding(t, true))
                            .style(t.quiet())
                            .on_press(AppMessage::Queue(Message::CloseMenu)),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(SPACING * 1.5),
            )
            .padding(18)
            .max_width(460)
            .style(move |_| container::Style {
                shadow: t.shadow(),
                ..theme::outline(t.paper, t.line, 1.0, 12.0)
            })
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
/// agents' queues, and what an agent has in hand shows first whatever its position, so
/// nothing moves there, past it, or it.
pub(crate) fn step(model: &Model, group: &Group, at: usize, up: bool) -> Option<Place> {
    if matches!(group.owner, Owner::Questions | Owner::Closed) {
        return None;
    }
    let in_hand = |id: TaskId| {
        model
            .task(id)
            .is_some_and(|task| task.status != TaskStatus::Queued)
    };
    let next = *group
        .tasks
        .get(if up { at.checked_sub(1)? } else { at + 1 })?;
    if in_hand(group.tasks[at]) || in_hand(next) {
        return None;
    }
    Some(if up {
        Place::Before(next)
    } else {
        Place::After(next)
    })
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

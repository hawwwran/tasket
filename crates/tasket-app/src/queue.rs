//! The queue (plan section 10, Queue): which tasks are listed, the one the keys act on,
//! the line a new task is typed in with what was picked for it in an app, and the menu
//! that hands a task to someone else. The layouts draw it (lanes and roll modules); what it
//! holds and does is the same in both.

use iced::advanced::widget::operate;
use iced::advanced::widget::operation::focusable;
use iced::widget::{Column, button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length, Padding, Task};
use tasket_types::{AgentPatch, AppCapture, Context, NewTask, Place, TaskId, TaskKind, TaskStatus};

use crate::app::{Action, Message as AppMessage, Shortcut};
use crate::attach::{self, Slot};
use crate::model::{Filter, Group, Lane, Model, Owner, Show};
use crate::target::{self, Target};
use crate::theme::{self, Layout, T};
use crate::ui::{self, Icon, SPACING, heading, muted};

/// The id of the field a new task is typed in, in either layout.
pub(crate) const QUICK_ADD: &str = "quick-add";
/// The most of a picked widget's words its chip shows.
const WORDS_SHOWN: usize = 40;

#[derive(Debug, Default)]
pub(crate) struct State {
    filter: Filter,
    selected: Option<TaskId>,
    draft: String,
    /// The quick-add target; the last one used is offered again.
    target: Option<Target>,
    /// The task whose assign menu is open, and the menu's highlighted entry.
    assigning: Option<(TaskId, usize)>,
    /// The widget the user picked in an app, which the new task takes as its context.
    picked: Option<AppCapture>,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Draft(String),
    Target(Target),
    /// The field is for this target, and takes the keyboard.
    AddFor(Target),
    Add,
    /// Takes the widget picked in an app off the new task.
    Unpick,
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
                let Some(task) = self.new_task(model) else {
                    return Task::none();
                };
                // The field lets go of the keyboard, so j and k move in the list again.
                return Task::batch([
                    Task::done(AppMessage::Act(Action::Create(Box::new(task)))),
                    operate(focusable::unfocus()),
                ]);
            }
            Message::Unpick => self.picked = None,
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

    /// The new task, which the box and what was picked for it go to. None while
    /// nothing is typed.
    fn new_task(&mut self, model: &Model) -> Option<NewTask> {
        let body = self.draft.trim().to_owned();
        if body.is_empty() {
            return None;
        }
        let mut task = self.target(model).new_task(body);
        task.context = self
            .picked
            .take()
            .map(|capture| Context::App(Box::new(capture)));
        self.draft.clear();
        Some(task)
    }

    /// What the user typed and picked for a task that was not filed.
    pub(crate) fn give_back(&mut self, draft: String, context: Option<Context>) {
        if self.draft.is_empty() {
            self.draft = draft;
        }
        if self.picked.is_none()
            && let Some(Context::App(capture)) = context
        {
            self.picked = Some(*capture);
        }
    }

    /// The user picked a widget in an app: the next new task is about it.
    pub(crate) fn pick(&mut self, capture: AppCapture) {
        self.picked = Some(capture);
    }

    /// What goes with a new task under its box: the widget picked in an app, then the
    /// files.
    pub(crate) fn beside<'a>(
        &'a self,
        t: T,
        attached: &'a attach::State,
    ) -> Option<Element<'a, AppMessage>> {
        let files = attached.line(t, Slot::New);
        let Some(capture) = &self.picked else {
            return files;
        };
        let mut said = format!("{}: {}", capture.app.name, capture.widget);
        let words = capture
            .widget
            .text
            .as_ref()
            .or(capture.widget.texts.first());
        if let Some(words) = words {
            let words: String = words.chars().take(WORDS_SHOWN).collect();
            said.push_str(&format!(", reads {words}"));
        }
        let off = button(ui::icon(Icon::Close, t.size.small - 2.0).color(t.muted))
            .padding([1.0, 4.0])
            .style(t.ghost())
            .on_press(AppMessage::Queue(Message::Unpick));
        let chip = row![
            ui::icon(Icon::Pick, t.size.small).color(t.accent),
            text(said).size(t.size.small).color(t.ink),
            off
        ]
        .spacing(5)
        .align_y(Alignment::Center);
        let chip = container(chip)
            .padding(Padding::from([1.0, 2.0]).left(8))
            .style(move |_| theme::outline(t.accent_tint, t.line, 1.0, 6.0));
        Some(column![chip].push(files).spacing(6).into())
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
    fn a_task_filed_after_a_pick_takes_it_and_gives_it_back_when_not_filed() {
        let mut model = Model::default();
        let load = model.start_load();
        model.finish_load(load, snapshot());
        let capture: AppCapture =
            serde_json::from_str(include_str!("../../tasket-probe/src/capture-sample.json"))
                .unwrap();
        let mut queue = State::default();
        queue.pick(capture.clone());
        assert!(queue.new_task(&model).is_none(), "nothing typed yet");
        let _ = queue.update(Message::Draft("Make it wider".into()), &model);
        let task = queue.new_task(&model).unwrap();
        assert_eq!(task.body, "Make it wider");
        assert_eq!(task.context.as_ref().and_then(Context::app), Some(&capture));
        // The next task is about nothing picked, unless the first was not filed.
        let _ = queue.update(Message::Draft("Another".into()), &model);
        assert!(queue.new_task(&model).unwrap().context.is_none());
        queue.give_back(task.body, task.context);
        assert_eq!(queue.draft(), "Make it wider");
        assert_eq!(
            queue
                .new_task(&model)
                .unwrap()
                .context
                .as_ref()
                .and_then(Context::app),
            Some(&capture)
        );
    }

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

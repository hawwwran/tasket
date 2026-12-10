//! The app's copy of the server's state, kept current by the event stream (the server's
//! `stream` module says how), and what the views read from it.

use std::collections::{BTreeMap, BTreeSet};

use tasket_types::{
    Agent, AgentId, AgentView, Change, Comment, CommentKind, Millis, Point, Project, Task, TaskId,
    TaskKind, TaskStatus, Turn,
};

/// What the app loads when the stream says it is ready, or that it missed events.
#[derive(Debug, Clone, Default)]
pub(crate) struct Snapshot {
    pub(crate) tasks: Vec<Task>,
    pub(crate) agents: Vec<AgentView>,
    pub(crate) projects: Vec<Project>,
    /// The question each task with one waits on.
    pub(crate) questions: Vec<Comment>,
}

#[derive(Debug, Default)]
pub(crate) struct Model {
    tasks: BTreeMap<TaskId, Task>,
    agents: BTreeMap<AgentId, Agent>,
    projects: BTreeSet<String>,
    /// The last question asked on a task: read through [`question`](Self::question),
    /// which knows whether the task still waits on it.
    questions: BTreeMap<TaskId, Comment>,
    /// Changes that arrived while a snapshot loads. Each carries the whole entity, so
    /// applied in order on top of the snapshot they leave the newest state.
    held: Option<Vec<Change>>,
    /// Counts the loads: only the latest one's snapshot is taken, since a second load
    /// starts over the changes held for the first.
    load: Load,
    loaded: bool,
}

/// Which load a snapshot answers.
pub(crate) type Load = u64;

/// What a task on hold asks the user.
pub(crate) struct Asked<'a> {
    pub(crate) who: &'a str,
    pub(crate) text: &'a str,
    /// What it asks the user to decide, when it lists that.
    pub(crate) points: &'a [Point],
    pub(crate) at: Millis,
    /// A question of its own: the task is the question, with no title besides.
    pub(crate) own: bool,
}

/// Why an open task needs the user to reassign it (plan section 10, Queue).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flag {
    /// Its agent's session ended.
    AgentEnded,
    /// In progress, but its agent's turn is over: it may never have called `complete`.
    AgentIdle,
}

/// Who a group of the queue belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Owner {
    /// Tasks waiting for the user's answer, whoever they belong to.
    Questions,
    Agent(AgentId),
    /// Unassigned tasks of a project, which its agents may take.
    Pool(String),
    /// Unassigned tasks of no project.
    Backlog,
    /// Done and cancelled tasks, newest first.
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub(crate) owner: Owner,
    pub(crate) tasks: Vec<TaskId>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Show {
    #[default]
    Open,
    Closed,
}

/// Whose tasks the queue lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Lane {
    #[default]
    All,
    /// Only the tasks that wait for the user's answer.
    NeedsYou,
    Agent(AgentId),
    Pool(String),
    Backlog,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Filter {
    pub(crate) show: Show,
    pub(crate) lane: Lane,
    /// Whether every lane's questions come first, in a group of their own, when all
    /// lanes show. Otherwise a question stays with its agent's tasks, at their head.
    pub(crate) questions_first: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            show: Show::Open,
            lane: Lane::All,
            questions_first: true,
        }
    }
}

/// The closed tasks the queue lists; older ones are a search away in the CLI.
const CLOSED_SHOWN: usize = 200;

impl Model {
    pub(crate) fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.held.is_some()
    }

    /// Holds the changes that follow until [`finish_load`](Self::finish_load) of the
    /// load this returns.
    pub(crate) fn start_load(&mut self) -> Load {
        self.load += 1;
        self.held = Some(Vec::new());
        self.load
    }

    /// Whether `load` is the latest one, whose result counts.
    pub(crate) fn is_current(&self, load: Load) -> bool {
        load == self.load
    }

    /// Takes the snapshot of the latest load; one an earlier load brought is older than
    /// the changes held since, so it is dropped.
    pub(crate) fn finish_load(&mut self, load: Load, snapshot: Snapshot) {
        if !self.is_current(load) {
            return;
        }
        self.tasks = snapshot
            .tasks
            .into_iter()
            .map(|task| (task.id, task))
            .collect();
        self.agents = snapshot
            .agents
            .into_iter()
            .map(|view| (view.agent.id, view.agent))
            .collect();
        self.projects = snapshot.projects.into_iter().map(|p| p.name).collect();
        self.questions = snapshot
            .questions
            .into_iter()
            .map(|question| (question.task, question))
            .collect();
        for change in self.held.take().unwrap_or_default() {
            self.apply_now(change);
        }
        self.loaded = true;
    }

    pub(crate) fn apply(&mut self, change: Change) {
        match &mut self.held {
            Some(held) => held.push(change),
            None => self.apply_now(change),
        }
    }

    fn apply_now(&mut self, change: Change) {
        match change {
            Change::Task { task } => {
                if let Some(project) = &task.project {
                    self.projects.insert(project.clone());
                }
                self.tasks.insert(task.id, *task);
            }
            Change::Agent { agent } => {
                if let Some(project) = &agent.project {
                    self.projects.insert(project.clone());
                }
                self.agents.insert(agent.id, agent);
            }
            Change::AgentForgotten { agent } => {
                self.agents.remove(&agent);
            }
            Change::TaskDeleted { task } => {
                self.tasks.remove(&task);
                self.questions.remove(&task);
            }
            Change::Project { project } => {
                self.projects.insert(project.name);
            }
            // The task view keeps the discussion of the task it shows; the lists show
            // only what a task waits on.
            Change::Comment { comment } => {
                if comment.kind == CommentKind::Question {
                    self.questions.insert(comment.task, *comment);
                }
            }
        }
    }

    pub(crate) fn task(&self, id: TaskId) -> Option<&Task> {
        self.tasks.get(&id)
    }

    pub(crate) fn agent(&self, id: AgentId) -> Option<&Agent> {
        self.agents.get(&id)
    }

    /// Agents whose session runs, by name.
    pub(crate) fn live_agents(&self) -> Vec<&Agent> {
        let mut live: Vec<&Agent> = self
            .agents
            .values()
            .filter(|agent| agent.ended_at.is_none())
            .collect();
        live.sort_by_key(|agent| agent.name.to_lowercase());
        live
    }

    /// Agents whose session ended, the most recently seen first.
    pub(crate) fn ended_agents(&self) -> Vec<&Agent> {
        let mut ended: Vec<&Agent> = self
            .agents
            .values()
            .filter(|agent| agent.ended_at.is_some())
            .collect();
        ended.sort_by_key(|agent| std::cmp::Reverse(agent.last_seen));
        ended
    }

    pub(crate) fn projects(&self) -> impl Iterator<Item = &str> {
        self.projects.iter().map(String::as_str)
    }

    /// The task the agent works on: of several, the one it claimed first, as the server
    /// and the status line have it.
    pub(crate) fn current_task(&self, agent: AgentId) -> Option<&Task> {
        self.tasks
            .values()
            .filter(|task| task.assignee == Some(agent) && task.status == TaskStatus::InProgress)
            .min_by_key(|task| (task.claimed_at, task.id))
    }

    /// The first task of the agent that waits for the user's answer.
    pub(crate) fn asked_by(&self, agent: AgentId) -> Option<&Task> {
        self.tasks
            .values()
            .filter(|task| task.assignee == Some(agent) && task.status == TaskStatus::Blocked)
            .min_by(|a, b| a.position.total_cmp(&b.position))
    }

    /// Tasks waiting in the agent's own queue.
    pub(crate) fn queued_for(&self, agent: AgentId) -> usize {
        self.tasks
            .values()
            .filter(|task| task.assignee == Some(agent) && task.status == TaskStatus::Queued)
            .count()
    }

    pub(crate) fn questions(&self) -> usize {
        self.tasks
            .values()
            .filter(|task| task.status == TaskStatus::Blocked)
            .count()
    }

    /// The question `task` waits on.
    pub(crate) fn question<'a>(&'a self, task: &'a Task) -> Option<Asked<'a>> {
        if task.status != TaskStatus::Blocked {
            return None;
        }
        if task.kind == TaskKind::Question {
            return Some(Asked {
                who: task.created_by.name(),
                text: &task.body,
                points: &task.points,
                at: task.created_at,
                own: true,
            });
        }
        self.questions.get(&task.id).map(|question| Asked {
            who: question.author.name(),
            text: &question.body,
            points: &question.points,
            at: question.created_at,
            own: false,
        })
    }

    /// The projects whose pool the rail lists: with a task for anyone, or an agent at
    /// work in them.
    pub(crate) fn pools(&self) -> BTreeSet<&str> {
        let waiting = self
            .tasks
            .values()
            .filter(|task| task.status.is_open() && task.assignee.is_none())
            .filter_map(|task| task.project.as_deref());
        let staffed = self
            .agents
            .values()
            .filter(|agent| agent.ended_at.is_none())
            .filter_map(|agent| agent.project.as_deref());
        waiting.chain(staffed).collect()
    }

    /// The open tasks of a lane.
    pub(crate) fn open_in(&self, lane: &Lane) -> usize {
        self.tasks
            .values()
            .filter(|task| task.status.is_open() && in_lane(task, lane))
            .count()
    }

    /// How many tasks were closed before `before`, and are closed still.
    pub(crate) fn closed_before(&self, before: tasket_types::Millis) -> usize {
        self.tasks
            .values()
            .filter(|task| !task.status.is_open())
            .filter(|task| task.finished_at.is_some_and(|at| at <= before))
            .count()
    }

    /// The tasks closed since `since`, newest first.
    pub(crate) fn closed_since(&self, since: tasket_types::Millis) -> Vec<&Task> {
        let mut closed: Vec<&Task> = self
            .tasks
            .values()
            .filter(|task| task.finished_at.is_some_and(|at| at >= since))
            .filter(|task| !task.status.is_open())
            .collect();
        closed.sort_by_key(|task| std::cmp::Reverse((task.finished_at, task.id)));
        closed
    }

    pub(crate) fn flag(&self, task: &Task) -> Option<Flag> {
        if !task.status.is_open() {
            return None;
        }
        let agent = self.agents.get(&task.assignee?)?;
        if agent.ended_at.is_some() {
            Some(Flag::AgentEnded)
        } else if task.status == TaskStatus::InProgress && agent.turn == Turn::Idle {
            Some(Flag::AgentIdle)
        } else {
            None
        }
    }

    /// The queue as the views list it: questions first when the filter says so, then
    /// each agent's tasks, the pools and the backlog, each in queue order after the task
    /// in progress.
    pub(crate) fn queue(&self, filter: &Filter) -> Vec<Group> {
        let shown = self
            .tasks
            .values()
            .filter(|task| in_lane(task, &filter.lane));
        if filter.show == Show::Closed {
            let mut closed: Vec<&Task> = shown.filter(|task| !task.status.is_open()).collect();
            closed.sort_by_key(|task| std::cmp::Reverse((task.finished_at, task.id)));
            closed.truncate(CLOSED_SHOWN);
            if closed.is_empty() {
                return Vec::new();
            }
            return vec![Group {
                owner: Owner::Closed,
                tasks: closed.into_iter().map(|task| task.id).collect(),
            }];
        }
        let apart = match filter.lane {
            Lane::All => filter.questions_first,
            Lane::NeedsYou => true,
            Lane::Agent(_) | Lane::Pool(_) | Lane::Backlog => false,
        };
        let mut groups: BTreeMap<Owner, Vec<&Task>> = BTreeMap::new();
        for task in shown.filter(|task| task.status.is_open()) {
            let owner = match (task.status, task.assignee, &task.project) {
                (TaskStatus::Blocked, _, _) if apart => Owner::Questions,
                (_, Some(agent), _) => Owner::Agent(agent),
                (_, None, Some(project)) => Owner::Pool(project.clone()),
                (_, None, None) => Owner::Backlog,
            };
            groups.entry(owner).or_default().push(task);
        }
        let mut list: Vec<Group> = groups
            .into_iter()
            .map(|(owner, mut tasks)| {
                tasks.sort_by(|a, b| {
                    // What an agent has in hand, then what waits for it.
                    let waiting = |task: &Task| match task.status {
                        TaskStatus::Blocked => 0,
                        TaskStatus::InProgress => 1,
                        _ => 2,
                    };
                    waiting(a)
                        .cmp(&waiting(b))
                        .then(a.position.total_cmp(&b.position))
                        .then(a.id.cmp(&b.id))
                });
                Group {
                    owner,
                    tasks: tasks.into_iter().map(|task| task.id).collect(),
                }
            })
            .collect();
        // Live agents by name, then the ended sessions whose tasks wait to be reassigned;
        // the other groups keep their place.
        list.sort_by_key(|group| match &group.owner {
            Owner::Questions => (0, String::new()),
            Owner::Agent(id) => match self.agents.get(id) {
                Some(agent) if agent.ended_at.is_none() => (1, agent.name.to_lowercase()),
                Some(agent) => (2, agent.name.to_lowercase()),
                None => (2, String::new()),
            },
            Owner::Pool(project) => (3, project.clone()),
            Owner::Backlog => (4, String::new()),
            Owner::Closed => (5, String::new()),
        });
        list
    }
}

fn in_lane(task: &Task, lane: &Lane) -> bool {
    match lane {
        Lane::All => true,
        Lane::NeedsYou => task.status == TaskStatus::Blocked,
        Lane::Agent(agent) => task.assignee == Some(*agent),
        Lane::Pool(project) => task.assignee.is_none() && task.project.as_ref() == Some(project),
        Lane::Backlog => task.assignee.is_none() && task.project.is_none(),
    }
}

#[cfg(test)]
mod tests {
    use tasket_types::{Author, AutoTake, Client, Source};

    use super::*;

    fn task(id: TaskId, status: TaskStatus, assignee: Option<AgentId>, position: f64) -> Task {
        Task {
            points: Vec::new(),
            id,
            title: format!("task {id}"),
            body: String::new(),
            done_when: None,
            status,
            assignee,
            assignee_name: None,
            project: None,
            position,
            created_by: Author::User,
            source: Source::App,
            context: None,
            result: None,
            created_at: id,
            claimed_at: None,
            finished_at: (!status.is_open()).then_some(id),
            updated_at: id,
            kind: tasket_types::TaskKind::Task,
            anchor: None,
            new_comments: 0,
        }
    }

    fn agent(id: AgentId, name: &str) -> Agent {
        Agent {
            id,
            name: name.into(),
            client: Client::ClaudeCode,
            session_key: format!("s{id}"),
            cwd: None,
            project: None,
            note: None,
            auto_take: AutoTake::Named,
            paused: false,
            turn: Turn::Busy,
            last_seen: 1,
            created_at: 1,
            ended_at: None,
        }
    }

    fn view(agent: Agent) -> AgentView {
        AgentView {
            agent,
            queued: 0,
            questions: 0,
            current: None,
        }
    }

    fn loaded(tasks: Vec<Task>, agents: Vec<Agent>) -> Model {
        let mut model = Model::default();
        let load = model.start_load();
        model.finish_load(
            load,
            Snapshot {
                tasks,
                agents: agents.into_iter().map(view).collect(),
                ..Snapshot::default()
            },
        );
        model
    }

    #[test]
    fn changes_during_a_load_land_on_top_of_it() {
        let mut model = Model::default();
        let load = model.start_load();
        let mut newer = task(1, TaskStatus::InProgress, None, 1.0);
        newer.title = "newer".into();
        model.apply(Change::Task {
            task: Box::new(newer),
        });
        assert!(model.task(1).is_none(), "held until the snapshot is in");
        model.finish_load(
            load,
            Snapshot {
                tasks: vec![task(1, TaskStatus::Queued, None, 1.0)],
                ..Snapshot::default()
            },
        );
        assert_eq!(model.task(1).unwrap().title, "newer");
        assert!(model.is_loaded() && !model.is_loading());
    }

    #[test]
    fn only_the_latest_load_counts() {
        let mut model = Model::default();
        let first = model.start_load();
        let second = model.start_load();
        let mut newer = task(1, TaskStatus::Done, None, 1.0);
        newer.title = "newer".into();
        model.apply(Change::Task {
            task: Box::new(newer),
        });
        model.finish_load(
            first,
            Snapshot {
                tasks: vec![task(1, TaskStatus::Queued, None, 1.0)],
                ..Snapshot::default()
            },
        );
        assert!(
            model.is_loading(),
            "the first load's snapshot is too old to take"
        );
        model.finish_load(
            second,
            Snapshot {
                tasks: vec![task(1, TaskStatus::InProgress, None, 1.0)],
                ..Snapshot::default()
            },
        );
        assert_eq!(model.task(1).unwrap().status, TaskStatus::Done);
        assert!(model.is_loaded() && !model.is_loading());
    }

    #[test]
    fn the_queue_lists_questions_first_then_owners_in_queue_order() {
        let mut pooled = task(5, TaskStatus::Queued, None, 1.0);
        pooled.project = Some("shop-web".into());
        let model = loaded(
            vec![
                task(1, TaskStatus::Queued, Some(2), 2.0),
                task(2, TaskStatus::Queued, Some(2), 1.0),
                task(3, TaskStatus::InProgress, Some(2), 9.0),
                task(4, TaskStatus::Blocked, Some(1), 3.0),
                pooled,
                task(6, TaskStatus::Queued, None, 1.0),
                task(7, TaskStatus::Done, Some(1), 1.0),
                task(8, TaskStatus::Queued, Some(1), 1.0),
            ],
            vec![agent(1, "Zoe"), agent(2, "Paul")],
        );
        let groups = model.queue(&Filter::default());
        let owners: Vec<&Owner> = groups.iter().map(|group| &group.owner).collect();
        assert_eq!(
            owners,
            [
                &Owner::Questions,
                &Owner::Agent(2),
                &Owner::Agent(1),
                &Owner::Pool("shop-web".into()),
                &Owner::Backlog,
            ]
        );
        assert_eq!(
            groups[1].tasks,
            [3, 2, 1],
            "in progress first, then by position"
        );

        let closed = model.queue(&Filter {
            show: Show::Closed,
            ..Filter::default()
        });
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].tasks, [7]);

        let zoe = model.queue(&Filter {
            lane: Lane::Agent(1),
            ..Filter::default()
        });
        assert_eq!(zoe.len(), 1, "an agent's lane keeps its question");
        assert_eq!(zoe[0].tasks, [4, 8], "what waits for the user first");

        let roll = model.queue(&Filter {
            questions_first: false,
            ..Filter::default()
        });
        assert_eq!(roll[0].owner, Owner::Agent(2));
        assert_eq!(roll[1].tasks, [4, 8]);

        let asked = model.queue(&Filter {
            lane: Lane::NeedsYou,
            ..Filter::default()
        });
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].tasks, [4]);
        assert_eq!(model.open_in(&Lane::Backlog), 1);
        assert_eq!(model.open_in(&Lane::Pool("shop-web".into())), 1);
    }

    #[test]
    fn a_task_shows_its_question_only_while_it_waits_on_it() {
        let mut model = loaded(vec![task(4, TaskStatus::Blocked, Some(1), 3.0)], Vec::new());
        let question = Comment {
            points: Vec::new(),
            id: 1,
            task: 4,
            author: Author::Agent {
                id: Some(1),
                name: "Zoe".into(),
            },
            body: "Which one?".into(),
            kind: CommentKind::Question,
            created_at: 1,
            reply_to: None,
            anchor: None,
            done: false,
            attachments: Vec::new(),
        };
        model.apply(Change::Comment {
            comment: Box::new(question),
        });
        let asked = model.task(4).unwrap();
        assert_eq!(model.question(asked).unwrap().text, "Which one?");
        model.apply(Change::Task {
            task: Box::new(task(4, TaskStatus::Queued, Some(1), 3.0)),
        });
        assert!(model.question(model.task(4).unwrap()).is_none());
    }

    #[test]
    fn tasks_of_an_ended_or_idle_agent_are_flagged() {
        let mut ended = agent(1, "Zoe");
        ended.ended_at = Some(5);
        let mut idle = agent(2, "Paul");
        idle.turn = Turn::Idle;
        let model = loaded(Vec::new(), vec![ended, idle, agent(3, "Kira")]);
        assert_eq!(
            model.flag(&task(1, TaskStatus::Queued, Some(1), 1.0)),
            Some(Flag::AgentEnded)
        );
        assert_eq!(
            model.flag(&task(2, TaskStatus::InProgress, Some(2), 1.0)),
            Some(Flag::AgentIdle)
        );
        assert_eq!(model.flag(&task(3, TaskStatus::Queued, Some(2), 1.0)), None);
        assert_eq!(
            model.flag(&task(4, TaskStatus::InProgress, Some(3), 1.0)),
            None
        );
        assert_eq!(model.flag(&task(5, TaskStatus::Done, Some(1), 1.0)), None);
    }

    #[test]
    fn a_deleted_task_leaves_the_model() {
        let mut model = loaded(vec![task(1, TaskStatus::Blocked, None, 1.0)], Vec::new());
        model.apply(Change::TaskDeleted { task: 1 });
        assert!(model.task(1).is_none());
        assert_eq!(model.questions(), 0);
    }

    #[test]
    fn a_forgotten_agent_leaves_the_model() {
        let mut model = loaded(Vec::new(), vec![agent(1, "Zoe")]);
        model.apply(Change::AgentForgotten { agent: 1 });
        assert!(model.agent(1).is_none());
        assert!(model.live_agents().is_empty());
    }
}

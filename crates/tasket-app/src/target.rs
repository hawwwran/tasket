//! Who a task is for: an agent, a project's pool or the backlog, as the extension's
//! panel offers them (plan section 9).

use std::fmt;

use tasket_types::{NewTask, Source, TaskPatch};

use crate::model::Model;

#[derive(Debug, Clone)]
pub(crate) enum Target {
    Agent {
        name: String,
        project: Option<String>,
        /// "Paul (working on shop-web), paused".
        label: String,
    },
    Pool(String),
    Backlog,
}

/// The same choice, whatever its label says by now.
impl PartialEq for Target {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Agent { name: a, .. }, Self::Agent { name: b, .. }) => a == b,
            (Self::Pool(a), Self::Pool(b)) => a == b,
            (Self::Backlog, Self::Backlog) => true,
            _ => false,
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Agent { label, .. } => f.write_str(label),
            Self::Pool(project) => write!(f, "Project pool: {project}"),
            Self::Backlog => f.write_str("Backlog: nobody yet"),
        }
    }
}

/// The live agents, then each project's pool, then the backlog.
pub(crate) fn choices(model: &Model) -> Vec<Target> {
    let mut list: Vec<Target> = model
        .live_agents()
        .into_iter()
        .map(|agent| {
            let mut label = agent.label();
            if let Some(project) = &agent.project {
                label.push_str(&format!(" in {project}"));
            }
            if agent.paused {
                label.push_str(", paused");
            }
            Target::Agent {
                name: agent.name.clone(),
                project: agent.project.clone(),
                label,
            }
        })
        .collect();
    list.extend(
        model
            .projects()
            .map(|project| Target::Pool(project.to_owned())),
    );
    list.push(Target::Backlog);
    list
}

impl Target {
    pub(crate) fn new_task(&self, body: String) -> NewTask {
        let (assignee, project) = match self {
            Self::Agent { name, project, .. } => (Some(name.clone()), project.clone()),
            Self::Pool(project) => (None, Some(project.clone())),
            Self::Backlog => (None, None),
        };
        NewTask {
            title: None,
            body,
            done_when: None,
            assignee,
            project,
            source: Source::App,
            context: None,
            attachments: Vec::new(),
            by: None,
        }
    }

    /// Moves a task here. An agent keeps the task's project; the pool and the backlog
    /// set it, as that is what they are made of. An empty name or project clears it.
    pub(crate) fn patch(&self) -> TaskPatch {
        let (assignee, project) = match self {
            Self::Agent { name, .. } => (name.clone(), None),
            Self::Pool(project) => (String::new(), Some(project.clone())),
            Self::Backlog => (String::new(), Some(String::new())),
        };
        TaskPatch {
            assignee: Some(assignee),
            project,
            ..TaskPatch::default()
        }
    }
}

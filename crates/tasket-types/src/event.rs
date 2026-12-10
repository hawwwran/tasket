use serde::{Deserialize, Serialize};

use crate::{Agent, AgentId, Comment, EventId, Millis, Project, Task, TaskId};

/// The name of the server-sent event that carries a change of a kind a client of v0.3.0
/// reads.
pub const CHANGE_EVENT: &str = "change";
/// The name of the server-sent event that carries `Change::TaskDeleted`.
pub const TASK_DELETED_EVENT: &str = "task_deleted";

/// One entry of the server's event stream (`GET /events`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Event {
    pub id: EventId,
    pub at: Millis,
    #[serde(flatten)]
    pub change: Change,
}

/// What changed. Each carries the entity as it is after the change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    Task {
        task: Box<Task>,
    },
    Comment {
        comment: Box<Comment>,
    },
    Agent {
        agent: Agent,
    },
    /// Tasks and comments it wrote keep its name but lose its id; clients drop the
    /// id themselves, as the server sends no event for each of them.
    AgentForgotten {
        /// Not `id`: an `Event` flattens its change, and has an `id` of its own.
        agent: AgentId,
    },
    Project {
        project: Project,
    },
    /// The task is gone, with its comments and its files.
    TaskDeleted {
        /// Not `id`, as in `AgentForgotten`.
        task: TaskId,
    },
}

impl Change {
    /// The name of the server-sent event that carries it. A kind added after v0.3.0 goes
    /// out under a name of its own: a client that does not know the name skips the
    /// event, while a `change` of a kind it cannot read ends its stream.
    pub fn stream_name(&self) -> &'static str {
        match self {
            Self::TaskDeleted { .. } => TASK_DELETED_EVENT,
            Self::Task { .. }
            | Self::Comment { .. }
            | Self::Agent { .. }
            | Self::AgentForgotten { .. }
            | Self::Project { .. } => CHANGE_EVENT,
        }
    }
}

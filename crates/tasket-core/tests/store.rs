use tasket_core::{CoreError, Replay, Store};
use tasket_types::{
    AgentPatch, AgentView, AutoTake, Change, Choice, Claim, Client, CommentKind, Complete, Event,
    MAX_AUTODELETE_DAYS, NewComment, NewProject, NewTask, Pick, Place, Point, ProcessRef,
    ProjectPatch, RegisterAgent, SessionSource, SettingsPatch, Source, Task, TaskPatch, TaskQuery,
    TaskStatus, Turn,
};

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn register(store: &mut Store, key: &str, project: Option<&str>) -> AgentView {
    store
        .register(&RegisterAgent {
            client: Client::ClaudeCode,
            session_key: key.into(),
            cwd: project.map(Into::into),
            project: project.map(Into::into),
            source: Some(SessionSource::Startup),
            process: None,
        })
        .unwrap()
}

fn add(store: &mut Store, body: &str, to: Option<&str>, project: Option<&str>) -> i64 {
    store
        .create_task(&NewTask {
            points: Vec::new(),
            title: None,
            body: body.into(),
            done_when: None,
            assignee: to.map(Into::into),
            project: project.map(Into::into),
            source: Source::Cli,
            context: None,
            attachments: Vec::new(),
            by: None,
            question: false,
            page: None,
            element: None,
        })
        .unwrap()
        .id
}

fn claimed_id(claim: Claim) -> i64 {
    match claim {
        Claim::Claimed { task } => task.task.id,
        other => panic!("expected a claim, got {other:?}"),
    }
}

#[test]
fn claims_follow_queue_order_and_never_repeat() {
    let mut store = store();
    let paul = register(&mut store, "s1", Some("/w/shop")).agent;
    let first = add(&mut store, "first", Some(&paul.name), None);
    let second = add(&mut store, "second", Some(&paul.name), None);

    assert_eq!(
        claimed_id(store.claim(paul.id, false, None).unwrap()),
        first
    );
    // An agent may hold several, as one that hands each to a worker does.
    assert_eq!(
        claimed_id(store.claim(paul.id, false, None).unwrap()),
        second
    );
    assert!(matches!(
        store.claim(paul.id, false, None).unwrap(),
        Claim::Empty
    ));
    // Holding tasks, it is handed none at the end of a turn or woken for one.
    let third = add(&mut store, "third", Some(&paul.name), None);
    assert!(store.agent_stop(paul.id, false).unwrap().task.is_none());
    assert!(store.wake(paul.id).unwrap().task.is_none());
    assert_eq!(store.agent(paul.id).unwrap().current.unwrap().id, first);
    for done in [first, second] {
        let summary = Complete {
            summary: "done".into(),
            by: Some(paul.id),
            attachments: Vec::new(),
        };
        store.complete(done, &summary).unwrap();
    }
    assert_eq!(
        claimed_id(store.claim(paul.id, false, None).unwrap()),
        third
    );
    let view = store.agent(paul.id).unwrap();
    assert_eq!(view.current.unwrap().id, third);
    assert_eq!(view.agent.turn, Turn::Busy);
}

#[test]
fn an_agent_holding_a_task_passes_over_one_and_takes_a_later_one() {
    let mut store = store();
    let paul = register(&mut store, "s1", Some("/w/shop")).agent;
    let first = add(&mut store, "first", Some(&paul.name), None);
    // The second would collide with the first, so the agent leaves it queued.
    let second = add(&mut store, "second", Some(&paul.name), None);
    let third = add(&mut store, "third", Some(&paul.name), None);

    assert_eq!(
        claimed_id(store.claim(paul.id, false, None).unwrap()),
        first
    );
    assert_eq!(
        claimed_id(store.claim(paul.id, false, Some(third)).unwrap()),
        third
    );
    assert_eq!(store.task(second).unwrap().task.status, TaskStatus::Queued);
    assert_eq!(
        claimed_id(store.claim(paul.id, false, None).unwrap()),
        second
    );
}

#[test]
fn stop_chains_the_next_task() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let id = add(&mut store, "fix the label", Some(&paul.name), None);

    let handed = store.agent_stop(paul.id, false).unwrap().task.unwrap();
    assert_eq!(handed.task.id, id);
    assert_eq!(handed.task.status, TaskStatus::InProgress);
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Busy);
    // Holding it now, so the next stop hands over nothing.
    assert!(store.agent_stop(paul.id, false).unwrap().task.is_none());
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Idle);
}

#[test]
fn stop_after_a_question_to_the_user_takes_nothing() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let id = add(&mut store, "waiting", Some(&paul.name), None);

    assert!(store.agent_stop(paul.id, true).unwrap().task.is_none());
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Waiting);
    assert_eq!(store.task(id).unwrap().task.status, TaskStatus::Queued);

    store.agent_prompt(paul.id).unwrap();
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Busy);
    assert_eq!(
        store
            .agent_stop(paul.id, false)
            .unwrap()
            .task
            .unwrap()
            .task
            .id,
        id
    );
}

#[test]
fn a_turn_the_user_stopped_leaves_the_agent_free_for_the_wake() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    store.agent_prompt(paul.id).unwrap();
    let id = add(&mut store, "fix the label", Some(&paul.name), None);
    // Busy, as no Stop came: the wake names nothing.
    assert!(store.wake(paul.id).unwrap().task.is_none());

    let cut = store.agent_cut(paul.id, true, None).unwrap();
    assert_eq!(cut.agent.turn, Turn::Idle);
    assert_eq!(
        store.wake(paul.id).unwrap().task.map(|task| task.id),
        Some(id)
    );
    // Claimed by nothing here: the wake's line tells the agent to call `next`.
    assert_eq!(store.task(id).unwrap().task.status, TaskStatus::Queued);
}

#[test]
fn a_turn_cut_by_anything_else_waits_for_the_user() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    store.agent_prompt(paul.id).unwrap();
    let id = add(&mut store, "fix the label", Some(&paul.name), None);

    let cut = store.agent_cut(paul.id, false, None).unwrap();
    assert_eq!(cut.agent.turn, Turn::Waiting);
    // No task from the wake: after a failed request it would fail again at each try.
    assert!(store.wake(paul.id).unwrap().task.is_none());

    store.agent_prompt(paul.id).unwrap();
    let handed = store.agent_stop(paul.id, false).unwrap().task.unwrap();
    assert_eq!(handed.task.id, id);
}

/// Times are whole milliseconds: what follows the wait must come in a later one.
fn after_a_moment() {
    std::thread::sleep(std::time::Duration::from_millis(5));
}

fn user_comment(store: &mut Store, task: i64, body: &str) {
    store
        .comment(
            task,
            &NewComment {
                picks_on: None,
                picks: Vec::new(),
                points: Vec::new(),
                body: body.into(),
                by: None,
                question: false,
                answer: false,
                reply_to: None,
                page: None,
                element: None,
                attachments: Vec::new(),
            },
        )
        .unwrap();
}

#[test]
fn a_waiting_agent_is_woken_once_the_user_queues_a_task_in_tasket() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let woken = |store: &Store| store.wake(paul.id).unwrap().task.map(|task| task.id);
    let earlier = add(&mut store, "queued before it asked", Some(&paul.name), None);
    store.agent_stop(paul.id, true).unwrap();
    assert_eq!(woken(&store), None);

    after_a_moment();
    add(&mut store, "queued after it", Some(&paul.name), None);
    // The user went on in Tasket; the agent gets the task `next` hands, first in line.
    assert_eq!(woken(&store), Some(earlier));
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Waiting);
}

#[test]
fn an_agent_waiting_after_a_failure_is_woken_by_a_task_the_user_queues_since() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    store.agent_prompt(paul.id).unwrap();
    store.agent_cut(paul.id, false, None).unwrap();
    assert!(store.wake(paul.id).unwrap().task.is_none());

    after_a_moment();
    let id = add(&mut store, "try again", Some(&paul.name), None);
    assert_eq!(
        store.wake(paul.id).unwrap().task.map(|task| task.id),
        Some(id)
    );
}

#[test]
fn a_waiting_agent_is_woken_for_a_task_the_user_reopened() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let woken = |store: &Store| store.wake(paul.id).unwrap().task.map(|task| task.id);
    let id = add(&mut store, "fix the label", Some(&paul.name), None);
    claimed_id(store.claim(paul.id, false, None).unwrap());
    let summary = Complete {
        summary: "done".into(),
        by: Some(paul.id),
        attachments: Vec::new(),
    };
    store.complete(id, &summary).unwrap();
    store.agent_stop(paul.id, true).unwrap();
    assert_eq!(woken(&store), None);

    after_a_moment();
    user_comment(&mut store, id, "and the button too");
    assert_eq!(store.task(id).unwrap().task.status, TaskStatus::Queued);
    assert_eq!(woken(&store), Some(id));
}

#[test]
fn a_task_from_another_agent_leaves_a_waiting_agent_alone() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let lead = register(&mut store, "s2", None).agent;
    store.agent_stop(paul.id, true).unwrap();

    after_a_moment();
    store
        .create_task(&NewTask {
            points: Vec::new(),
            title: None,
            body: "from the lead".into(),
            done_when: None,
            assignee: Some(paul.name.clone()),
            project: None,
            source: Source::Mcp,
            context: None,
            attachments: Vec::new(),
            by: Some(lead.id),
            question: false,
            page: None,
            element: None,
        })
        .unwrap();
    // Only the user ends the wait: the question is still unanswered.
    assert!(store.wake(paul.id).unwrap().task.is_none());
}

#[test]
fn word_of_a_turn_that_comes_in_late_changes_nothing() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let id = add(&mut store, "fix the label", Some(&paul.name), None);
    let woken = |store: &Store| store.wake(paul.id).unwrap().task.map(|task| task.id);
    // The times of what follows lie between the session's start and now: a later one
    // would count as now.
    std::thread::sleep(std::time::Duration::from_millis(60));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let at = |ms: i64| now - 50 + ms;

    // A prompt typed during a turn got a turn of its own when the user stopped the
    // first; word of the stop comes in after word of that turn's start.
    assert_eq!(
        store.agent_turn(paul.id, at(20)).unwrap().agent.turn,
        Turn::Busy
    );
    let late = store.agent_cut(paul.id, true, Some(at(10))).unwrap();
    assert_eq!(late.agent.turn, Turn::Busy);
    assert_eq!(woken(&store), None);

    // The user stopped a turn right after it began; word of its start comes in last
    // and must not leave the agent busy with no end to come.
    let cut = store.agent_cut(paul.id, true, Some(at(30))).unwrap();
    assert_eq!(cut.agent.turn, Turn::Idle);
    assert_eq!(
        store.agent_turn(paul.id, at(25)).unwrap().agent.turn,
        Turn::Idle
    );
    assert_eq!(woken(&store), Some(id));

    // In the order they happened, each counts.
    assert_eq!(
        store.agent_turn(paul.id, at(40)).unwrap().agent.turn,
        Turn::Busy
    );
    let cut = store.agent_cut(paul.id, false, Some(at(45))).unwrap();
    assert_eq!(cut.agent.turn, Turn::Waiting);
}

#[test]
fn a_turn_start_from_before_the_last_stop_changes_nothing() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    store.agent_prompt(paul.id).unwrap();
    assert!(store.agent_stop(paul.id, false).unwrap().task.is_none());

    // The turn was short, and word of its start slow.
    assert_eq!(
        store.agent_turn(paul.id, 2_000).unwrap().agent.turn,
        Turn::Idle
    );
    // A time ahead of the server's clock counts as now: the next turn's start.
    let ahead = store.agent_turn(paul.id, i64::MAX).unwrap();
    assert_eq!(ahead.agent.turn, Turn::Busy);
    // And it shuts out nothing that comes after it.
    let cut = store.agent_cut(paul.id, true, None).unwrap();
    assert_eq!(cut.agent.turn, Turn::Idle);
}

#[test]
fn a_paused_queue_hands_out_nothing_unless_the_user_asks() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let id = add(&mut store, "later", Some(&paul.name), None);
    store
        .update_agent(
            paul.id,
            &AgentPatch {
                paused: Some(true),
                ..AgentPatch::default()
            },
        )
        .unwrap();

    assert!(store.agent_stop(paul.id, false).unwrap().task.is_none());
    assert!(matches!(
        store.claim(paul.id, false, None).unwrap(),
        Claim::Paused
    ));
    assert_eq!(
        claimed_id(store.claim(paul.id, true, Some(id)).unwrap()),
        id
    );
    assert!(store.agent(paul.id).unwrap().agent.paused);
}

#[test]
fn an_answered_question_comes_back_first() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let unclear = add(&mut store, "unclear", Some(&paul.name), None);
    let other = add(&mut store, "clear", Some(&paul.name), None);

    assert_eq!(
        claimed_id(store.claim(paul.id, false, None).unwrap()),
        unclear
    );
    let detail = store
        .comment(
            unclear,
            &NewComment {
                picks_on: None,
                picks: Vec::new(),
                points: Vec::new(),
                body: "Which button?".into(),
                by: Some(paul.id),
                question: true,
                answer: false,
                reply_to: None,
                page: None,
                element: None,
                attachments: Vec::new(),
            },
        )
        .unwrap();
    assert_eq!(detail.task.status, TaskStatus::Blocked);
    assert_eq!(store.agent(paul.id).unwrap().questions, 1);

    assert_eq!(
        claimed_id(store.claim(paul.id, false, None).unwrap()),
        other
    );
    store
        .complete(
            other,
            &Complete {
                summary: "ok".into(),
                by: Some(paul.id),
                attachments: Vec::new(),
            },
        )
        .unwrap();

    let answered = store
        .comment(
            unclear,
            &NewComment {
                picks_on: None,
                picks: Vec::new(),
                points: Vec::new(),
                body: "The save one".into(),
                by: None,
                question: false,
                answer: false,
                reply_to: None,
                page: None,
                element: None,
                attachments: Vec::new(),
            },
        )
        .unwrap();
    assert_eq!(answered.task.status, TaskStatus::Queued);
    assert_eq!(answered.comments.last().unwrap().kind, CommentKind::Answer);

    let back = store.agent_stop(paul.id, false).unwrap().task.unwrap();
    assert_eq!(back.task.id, unclear);
    assert_eq!(back.comments.len(), 2);
}

#[test]
fn a_question_needs_an_agent() {
    let mut store = store();
    let id = add(&mut store, "x", None, None);
    let err = store
        .comment(
            id,
            &NewComment {
                picks_on: None,
                picks: Vec::new(),
                points: Vec::new(),
                body: "?".into(),
                by: None,
                question: true,
                answer: false,
                reply_to: None,
                page: None,
                element: None,
                attachments: Vec::new(),
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));
}

#[test]
fn the_project_pool_needs_the_wider_scope() {
    let mut store = store();
    let paul = register(&mut store, "s1", Some("/w/shop")).agent;
    let pooled = add(&mut store, "pool task", None, Some("/w/shop"));
    add(&mut store, "other project", None, Some("/w/blog"));

    assert!(store.agent_stop(paul.id, false).unwrap().task.is_none());
    store
        .update_agent(
            paul.id,
            &AgentPatch {
                auto_take: Some(AutoTake::NamedAndProject),
                ..AgentPatch::default()
            },
        )
        .unwrap();
    let handed = store.agent_stop(paul.id, false).unwrap().task.unwrap();
    assert_eq!(handed.task.id, pooled);
    assert_eq!(handed.task.assignee, Some(paul.id));
    assert!(store.agent_stop(paul.id, false).unwrap().task.is_none());
}

#[test]
fn an_idle_agent_is_woken_for_the_task_next_would_take() {
    let mut store = store();
    let paul = register(&mut store, "s1", Some("/w/shop")).agent;
    let patch = |store: &mut Store, patch: AgentPatch| store.update_agent(paul.id, &patch).unwrap();
    let woken = |store: &Store| store.wake(paul.id).unwrap().task.map(|task| task.id);
    assert_eq!(woken(&store), None);

    let pooled = add(&mut store, "pool task", None, Some("/w/shop"));
    // The pool is not its to take by itself in the default scope.
    assert_eq!(woken(&store), None);
    patch(
        &mut store,
        AgentPatch {
            auto_take: Some(AutoTake::NamedAndProject),
            ..AgentPatch::default()
        },
    );
    assert_eq!(woken(&store), Some(pooled));
    // Its own queue first, as with `next`; and nothing is claimed.
    let own = add(&mut store, "fix the label", Some(&paul.name), None);
    assert_eq!(woken(&store), Some(own));
    assert_eq!(store.task(own).unwrap().task.status, TaskStatus::Queued);

    patch(
        &mut store,
        AgentPatch {
            paused: Some(true),
            ..AgentPatch::default()
        },
    );
    assert_eq!(woken(&store), None);
    patch(
        &mut store,
        AgentPatch {
            paused: Some(false),
            ..AgentPatch::default()
        },
    );
    // Busy, then waiting for the user's answer: left alone.
    store.agent_prompt(paul.id).unwrap();
    assert_eq!(woken(&store), None);
    store.agent_stop(paul.id, true).unwrap();
    assert_eq!(woken(&store), None);
    // Idle again but holding a task, which it is not pushed away from.
    assert_eq!(claimed_id(store.claim(paul.id, true, None).unwrap()), own);
    assert!(store.agent_stop(paul.id, false).unwrap().task.is_none());
    assert_eq!(woken(&store), None);
    store.agent_end(paul.id).unwrap();
    assert_eq!(woken(&store), None);
}

#[test]
fn naming_a_task_of_another_agent_is_refused() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let ada = register(&mut store, "s2", None).agent;
    let id = add(&mut store, "for ada", Some(&ada.name), None);
    assert!(matches!(
        store.claim(paul.id, true, Some(id)).unwrap_err(),
        CoreError::Conflict(_)
    ));
}

#[test]
fn clear_moves_the_agent_and_a_reused_pid_does_not() {
    let mut store = store();
    let process = ProcessRef {
        pid: 4242,
        start: 100,
    };
    let start = |store: &mut Store, key: &str, source, process| {
        store
            .register(&RegisterAgent {
                client: Client::ClaudeCode,
                session_key: key.into(),
                cwd: None,
                project: None,
                source: Some(source),
                process: Some(process),
            })
            .unwrap()
    };
    let paul = start(&mut store, "a", SessionSource::Startup, process).agent;
    let held = add(&mut store, "work", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();

    let after = start(&mut store, "b", SessionSource::Clear, process);
    assert_eq!(after.agent.id, paul.id);
    assert_eq!(after.agent.name, paul.name);
    assert_eq!(after.agent.session_key, "b");
    assert_eq!(after.current.unwrap().id, held);

    // The bridge was spawned with "a" but follows the process to "b".
    let found = store
        .agent_by_process(
            Client::ClaudeCode,
            "a",
            &[ProcessRef { pid: 1, start: 1 }, process],
        )
        .unwrap()
        .unwrap();
    assert_eq!(found.agent.id, paul.id);
    // Before the process is known, the spawn id counts.
    let ada = register(&mut store, "c", None).agent;
    let found = store
        .agent_by_process(Client::ClaudeCode, "c", &[ProcessRef { pid: 9, start: 9 }])
        .unwrap()
        .unwrap();
    assert_eq!(found.agent.id, ada.id);

    // Same pid, different start time: a new process, so no move.
    let fresh = start(
        &mut store,
        "d",
        SessionSource::Clear,
        ProcessRef {
            pid: 4242,
            start: 200,
        },
    );
    assert_ne!(fresh.agent.id, paul.id);
}

#[test]
fn in_session_resume_switches_the_process() {
    let mut store = store();
    let process = ProcessRef { pid: 7, start: 1 };
    for (key, source) in [("a", SessionSource::Startup), ("b", SessionSource::Resume)] {
        store
            .register(&RegisterAgent {
                client: Client::ClaudeCode,
                session_key: key.into(),
                cwd: None,
                project: None,
                source: Some(source),
                process: Some(process),
            })
            .unwrap();
    }
    let found = store
        .agent_by_process(Client::ClaudeCode, "a", &[process])
        .unwrap()
        .unwrap();
    assert_eq!(found.agent.session_key, "b");
}

#[test]
fn registering_again_keeps_the_name_and_revives_an_ended_agent() {
    let mut store = store();
    let first = register(&mut store, "s1", Some("/w/shop")).agent;
    assert_eq!(first.note.as_deref(), Some("working on shop"));
    store.agent_end(first.id).unwrap();
    assert!(store.agents(false).unwrap().is_empty());
    let again = register(&mut store, "s1", Some("/w/shop")).agent;
    assert_eq!(again.id, first.id);
    assert_eq!(again.name, first.name);
    assert!(again.ended_at.is_none());
}

#[test]
fn names_are_unique_and_renames_are_checked() {
    let mut store = store();
    let views: Vec<_> = (0..200)
        .map(|n| register(&mut store, &format!("session-{n}"), None).agent)
        .collect();
    let mut names: Vec<_> = views
        .iter()
        .map(|agent| agent.name.to_lowercase())
        .collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 200);
    let taken = views[1].name.clone();
    assert!(matches!(
        store
            .update_agent(
                views[0].id,
                &AgentPatch {
                    name: Some(taken),
                    ..AgentPatch::default()
                }
            )
            .unwrap_err(),
        CoreError::Conflict(_)
    ));
}

#[test]
fn forgetting_an_agent_requeues_its_task() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let id = add(&mut store, "work", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    store.forget_agent(paul.id).unwrap();
    let task = store.task(id).unwrap().task;
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.assignee, None);
    let events = store.take_events();
    let forgotten = events.last().unwrap();
    assert_eq!(forgotten.change, Change::AgentForgotten { agent: paul.id });
    // The stream sends it as JSON: one `id`, the event's, and it reads back the same.
    let json = serde_json::to_string(forgotten).unwrap();
    assert_eq!(serde_json::from_str::<Event>(&json).unwrap(), *forgotten);
}

#[test]
fn places_order_the_queue() {
    let mut store = store();
    let a = add(&mut store, "a", None, None);
    let b = add(&mut store, "b", None, None);
    let c = add(&mut store, "c", None, None);
    store
        .update_task(
            c,
            &TaskPatch {
                place: Some(Place::Before(b)),
                ..TaskPatch::default()
            },
        )
        .unwrap();
    store
        .update_task(
            a,
            &TaskPatch {
                place: Some(Place::Back),
                ..TaskPatch::default()
            },
        )
        .unwrap();
    let order: Vec<_> = store
        .tasks(&TaskQuery::default())
        .unwrap()
        .iter()
        .map(|task| task.id)
        .collect();
    assert_eq!(order, [c, b, a]);
}

#[test]
fn changes_are_recorded_as_events() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    add(&mut store, "work", Some(&paul.name), None);
    let events = store.take_events();
    assert!(matches!(events[0].change, Change::Agent { .. }));
    assert!(matches!(events[1].change, Change::Task { .. }));
    assert!(store.take_events().is_empty());
    let Replay::Events(stored) = store.events_since(events[0].id).unwrap() else {
        panic!("no gap expected");
    };
    assert_eq!(stored.len(), 1);
    assert!(matches!(
        store.events_since(events[1].id + 5).unwrap(),
        Replay::Gap
    ));
    assert_eq!(store.last_event_id().unwrap(), events[1].id);
}

#[test]
fn a_forgotten_agent_stays_the_author_of_its_words() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let id = add(&mut store, "work", Some(&paul.name), None);
    store
        .comment(
            id,
            &NewComment {
                picks_on: None,
                picks: Vec::new(),
                points: Vec::new(),
                body: "noted".into(),
                by: Some(paul.id),
                question: false,
                answer: false,
                reply_to: None,
                page: None,
                element: None,
                attachments: Vec::new(),
            },
        )
        .unwrap();
    store.forget_agent(paul.id).unwrap();
    let author = &store.task(id).unwrap().comments[0].author;
    assert!(!author.is_user());
    assert_eq!(author.name(), paul.name);
}

#[test]
fn reassigning_a_task_in_progress_puts_it_back_in_the_queue() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let ada = register(&mut store, "s2", None).agent;
    let id = add(&mut store, "work", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    let task = store
        .update_task(
            id,
            &TaskPatch {
                assignee: Some(ada.name.clone()),
                ..TaskPatch::default()
            },
        )
        .unwrap();
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(claimed_id(store.claim(ada.id, false, None).unwrap()), id);
}

#[test]
fn status_edits_follow_the_rules() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let id = add(&mut store, "work", Some(&paul.name), None);
    let to = |status| TaskPatch {
        status: Some(status),
        ..TaskPatch::default()
    };
    assert!(matches!(
        store
            .update_task(id, &to(TaskStatus::InProgress))
            .unwrap_err(),
        CoreError::Invalid(_)
    ));
    store.claim(paul.id, false, None).unwrap();
    let done = store
        .complete(
            id,
            &Complete {
                summary: "fixed".into(),
                by: Some(paul.id),
                attachments: Vec::new(),
            },
        )
        .unwrap();
    let cancelled = store.update_task(id, &to(TaskStatus::Cancelled)).unwrap();
    assert_eq!(cancelled.finished_at, done.finished_at);
    let reopened = store.update_task(id, &to(TaskStatus::Queued)).unwrap();
    assert_eq!(reopened.result, None);
    assert_eq!(reopened.finished_at, None);
}

#[test]
fn many_moves_into_one_gap_keep_the_order() {
    let mut store = store();
    let first = add(&mut store, "first", None, None);
    let last = add(&mut store, "last", None, None);
    let mut moved = Vec::new();
    for n in 0..80 {
        let id = add(&mut store, &format!("moved {n}"), None, None);
        store
            .update_task(
                id,
                &TaskPatch {
                    place: Some(Place::After(first)),
                    ..TaskPatch::default()
                },
            )
            .unwrap();
        moved.push(id);
    }
    let order: Vec<_> = store
        .tasks(&TaskQuery::default())
        .unwrap()
        .iter()
        .map(|task| task.id)
        .collect();
    let mut expected = vec![first];
    expected.extend(moved.iter().rev());
    expected.push(last);
    assert_eq!(order, expected);
}

#[test]
fn compaction_and_bridge_registrations_leave_the_session_alone() {
    let mut store = store();
    let process = ProcessRef { pid: 5, start: 5 };
    let reg = |key: &str, source| RegisterAgent {
        client: Client::ClaudeCode,
        session_key: key.into(),
        cwd: None,
        project: None,
        source,
        process: Some(process),
    };
    let paul = store
        .register(&reg("a", Some(SessionSource::Startup)))
        .unwrap()
        .agent;
    store.agent_prompt(paul.id).unwrap();
    let compacted = store
        .register(&reg("a", Some(SessionSource::Compact)))
        .unwrap();
    assert_eq!(compacted.agent.turn, Turn::Busy);

    store
        .register(&reg("b", Some(SessionSource::Clear)))
        .unwrap();
    // The bridge still knows only its spawn id "a"; registering with it must not
    // point the process back at the old session.
    store.register(&reg("a", None)).unwrap();
    let found = store
        .agent_by_process(Client::ClaudeCode, "a", &[process])
        .unwrap()
        .unwrap();
    assert_eq!(found.agent.id, paul.id);
    assert_eq!(found.agent.session_key, "b");
}

#[test]
fn unblocking_by_edit_also_moves_the_task_first() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let asked = add(&mut store, "asked", Some(&paul.name), None);
    let other = add(&mut store, "other", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    store
        .comment(
            asked,
            &NewComment {
                picks_on: None,
                picks: Vec::new(),
                points: Vec::new(),
                body: "?".into(),
                by: Some(paul.id),
                question: true,
                answer: false,
                reply_to: None,
                page: None,
                element: None,
                attachments: Vec::new(),
            },
        )
        .unwrap();
    store
        .update_task(
            asked,
            &TaskPatch {
                status: Some(TaskStatus::Queued),
                ..TaskPatch::default()
            },
        )
        .unwrap();
    // Sending the status it already has changes nothing.
    store
        .update_task(
            other,
            &TaskPatch {
                status: Some(TaskStatus::Queued),
                ..TaskPatch::default()
            },
        )
        .unwrap();
    assert_eq!(
        claimed_id(store.claim(paul.id, false, None).unwrap()),
        asked
    );
}

#[test]
fn agents_ask_on_and_complete_only_their_own_tasks() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let ada = register(&mut store, "s2", None).agent;
    let id = add(&mut store, "for paul", Some(&paul.name), None);
    let ask = NewComment {
        picks_on: None,
        picks: Vec::new(),
        points: Vec::new(),
        body: "?".into(),
        by: Some(ada.id),
        question: true,
        answer: false,
        reply_to: None,
        page: None,
        element: None,
        attachments: Vec::new(),
    };
    assert!(matches!(
        store.comment(id, &ask).unwrap_err(),
        CoreError::Conflict(_)
    ));
    let done = Complete {
        summary: "x".into(),
        by: Some(ada.id),
        attachments: Vec::new(),
    };
    assert!(matches!(
        store.complete(id, &done).unwrap_err(),
        CoreError::Conflict(_)
    ));
    // The user may close anything.
    store
        .complete(
            id,
            &Complete {
                summary: "x".into(),
                by: None,
                attachments: Vec::new(),
            },
        )
        .unwrap();
}

#[test]
fn projects_come_from_agents_and_tasks_and_map_pages() {
    let mut store = store();
    register(&mut store, "s1", Some("shop-web"));
    add(&mut store, "Fix the docs", None, Some("docs"));
    let names: Vec<_> = store
        .projects()
        .unwrap()
        .into_iter()
        .map(|project| project.name)
        .collect();
    assert_eq!(names, ["docs", "shop-web"]);
    let announced = store
        .take_events()
        .into_iter()
        .filter(|event| matches!(event.change, Change::Project { .. }))
        .count();
    assert_eq!(announced, 2);
    register(&mut store, "s2", Some("shop-web"));
    assert!(
        !store
            .take_events()
            .iter()
            .any(|event| matches!(event.change, Change::Project { .. })),
        "a known project is announced once"
    );

    let admin = store
        .create_project(&NewProject {
            name: "admin".into(),
            urls: vec!["http://localhost:5173/admin/".into()],
        })
        .unwrap();
    assert_eq!(admin.urls, ["http://localhost:5173/admin"]);
    assert!(matches!(
        store.create_project(&NewProject {
            name: "admin".into(),
            urls: Vec::new(),
        }),
        Err(CoreError::Conflict(_))
    ));
    let shop = store
        .update_project(
            "shop-web",
            &ProjectPatch {
                urls: Some(vec!["HTTP://LOCALHOST:5173".into()]),
                ..ProjectPatch::default()
            },
        )
        .unwrap();
    assert_eq!(shop.urls, ["http://localhost:5173"]);

    let owner = |store: &Store, url: &str| {
        store
            .project_for_url(url)
            .unwrap()
            .map(|project| project.name)
    };
    assert_eq!(
        owner(&store, "http://localhost:5173/orders").as_deref(),
        Some("shop-web")
    );
    assert_eq!(
        owner(&store, "http://localhost:5173/admin/users").as_deref(),
        Some("admin")
    );
    assert_eq!(owner(&store, "http://localhost:3000/"), None);

    // The prefix moves: the latest mapping wins, and both projects are announced.
    store.take_events();
    store
        .update_project(
            "docs",
            &ProjectPatch {
                urls: Some(vec!["http://localhost:5173".into()]),
                ..ProjectPatch::default()
            },
        )
        .unwrap();
    assert_eq!(
        owner(&store, "http://localhost:5173/orders").as_deref(),
        Some("docs")
    );
    let announced: Vec<_> = store
        .take_events()
        .into_iter()
        .filter_map(|event| match event.change {
            Change::Project { project } => Some((project.name, project.urls.len())),
            _ => None,
        })
        .collect();
    assert_eq!(announced, [("docs".into(), 1), ("shop-web".into(), 0)]);

    // A page moves with the prefix that gives it its project, and alone when that prefix
    // is a path; a page no prefix covers brings its origin.
    let page = |page: &str| ProjectPatch {
        page: Some(page.into()),
        ..ProjectPatch::default()
    };
    store
        .update_project("shop-web", &page("http://localhost:5173/admin/users?id=1"))
        .unwrap();
    assert_eq!(
        owner(&store, "http://localhost:5173/admin/users").as_deref(),
        Some("shop-web")
    );
    assert_eq!(
        owner(&store, "http://localhost:5173/orders").as_deref(),
        Some("docs")
    );
    let shop = store
        .update_project(
            "shop-web",
            &page(" HTTP://me:secret@Example.org/Shop/cart#top"),
        )
        .unwrap();
    assert_eq!(
        shop.urls,
        ["http://example.org", "http://localhost:5173/admin"]
    );
    assert!(store.update_project("shop-web", &page("nope")).is_err());
    assert!(
        store
            .update_project("nope", &ProjectPatch::default())
            .is_err()
    );
}

fn says(body: &str, by: Option<i64>) -> NewComment {
    NewComment {
        picks_on: None,
        picks: Vec::new(),
        points: Vec::new(),
        body: body.into(),
        by,
        question: false,
        answer: false,
        reply_to: None,
        page: None,
        element: None,
        attachments: Vec::new(),
    }
}

fn asks(store: &mut Store, by: i64, body: &str, page: Option<&str>, element: Option<&str>) -> i64 {
    store
        .create_task(&NewTask {
            points: Vec::new(),
            title: None,
            body: body.into(),
            done_when: None,
            assignee: None,
            project: None,
            source: Source::Mcp,
            context: None,
            attachments: Vec::new(),
            by: Some(by),
            question: true,
            page: page.map(Into::into),
            element: element.map(Into::into),
        })
        .unwrap()
        .id
}

#[test]
fn a_comment_answers_another_of_its_task_only() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let task = add(&mut store, "one", Some(&paul.name), None);
    let other = add(&mut store, "two", Some(&paul.name), None);
    let first = store
        .comment(task, &says("Started.", Some(paul.id)))
        .unwrap();
    let first = first.comments[0].id;

    let reply = NewComment {
        reply_to: Some(first),
        ..says("Good.", None)
    };
    let detail = store.comment(task, &reply).unwrap();
    assert_eq!(detail.comments[1].reply_to, Some(first));
    assert!(matches!(
        store.comment(other, &reply),
        Err(CoreError::Invalid(message)) if message.contains(&format!("c{first}"))
    ));
}

#[test]
fn an_agents_comments_are_new_until_the_user_sees_them() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let task = add(&mut store, "one", Some(&paul.name), None);
    store
        .comment(task, &says("Started.", Some(paul.id)))
        .unwrap();
    store
        .comment(task, &says("Half way.", Some(paul.id)))
        .unwrap();
    assert_eq!(store.task(task).unwrap().task.new_comments, 2);
    assert_eq!(store.inbox(None).unwrap().unseen[0].id, task);
    store.take_events();

    assert_eq!(store.seen(task).unwrap().new_comments, 0);
    assert!(store.inbox(None).unwrap().unseen.is_empty());
    assert!(
        matches!(&store.take_events()[..], [Event { change: Change::Task { task }, .. }] if task.new_comments == 0)
    );
    // Seen twice changes nothing, and says nothing.
    store.seen(task).unwrap();
    assert!(store.take_events().is_empty());

    // What the user writes under a discussion, the user has read.
    store.comment(task, &says("More.", Some(paul.id))).unwrap();
    let detail = store.comment(task, &says("Fine.", None)).unwrap();
    assert_eq!(detail.task.new_comments, 0);
}

#[test]
fn the_users_comment_on_a_task_in_progress_is_news_handed_over_once() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let task = add(&mut store, "one", Some(&paul.name), None);
    // Said while it was queued: part of the discussion the claim hands over.
    store
        .comment(task, &says("Mind the footer.", None))
        .unwrap();
    assert!(store.take_news(paul.id).unwrap().is_empty());
    let claimed = store.claim(paul.id, false, None).unwrap();
    assert_eq!(claimed_id(claimed), task);
    assert!(store.take_news(paul.id).unwrap().is_empty());

    store.comment(task, &says("And the header.", None)).unwrap();
    // The agent is busy: the wake leaves the news to the end of its turn.
    assert!(store.wake(paul.id).unwrap().news.is_empty());
    let stop = store.agent_stop(paul.id, false).unwrap();
    assert!(stop.task.is_none());
    assert_eq!(stop.news.len(), 1);
    assert_eq!(stop.news[0].comment.body, "And the header.");
    assert!(!stop.news[0].answers_question);
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Busy);
    assert!(store.agent_stop(paul.id, false).unwrap().news.is_empty());
    assert!(store.take_news(paul.id).unwrap().is_empty());
}

#[test]
fn a_busy_agents_watch_hands_it_a_comment_in_its_turn_once() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let task = add(&mut store, "one", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    store.comment(task, &says("And the header.", None)).unwrap();

    let told = store.hand_news_in_turn(paul.id).unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].comment.body, "And the header.");
    assert!(store.hand_news_in_turn(paul.id).unwrap().is_empty());
    // Told in the turn, it is not handed over again at the turn's end.
    let stop = store.agent_stop(paul.id, false).unwrap();
    assert!(stop.news.is_empty());
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Idle);

    // Between turns the news waits for the end of the turn or `next`, as before.
    store.comment(task, &says("And the menu.", None)).unwrap();
    assert!(store.hand_news_in_turn(paul.id).unwrap().is_empty());
    assert_eq!(store.take_news(paul.id).unwrap().len(), 1);
}

#[test]
fn a_comment_made_before_the_agent_finished_still_reaches_it() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let task = add(&mut store, "one", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    store
        .comment(task, &says("Leave the footer alone.", None))
        .unwrap();
    let done = Complete {
        summary: "done".into(),
        by: Some(paul.id),
        attachments: Vec::new(),
    };
    store.complete(task, &done).unwrap();
    let stop = store.agent_stop(paul.id, false).unwrap();
    assert_eq!(stop.news.len(), 1);
    assert_eq!(stop.news[0].comment.body, "Leave the footer alone.");
    assert!(store.take_news(paul.id).unwrap().is_empty());

    // A task closed before its agent took it was never the agent's to hear about.
    let unclaimed = add(&mut store, "two", Some(&paul.name), None);
    store.comment(unclaimed, &says("Or not.", None)).unwrap();
    let cancel = TaskPatch {
        status: Some(TaskStatus::Cancelled),
        ..TaskPatch::default()
    };
    store.update_task(unclaimed, &cancel).unwrap();
    assert!(store.take_news(paul.id).unwrap().is_empty());
}

#[test]
fn the_users_comment_reopens_a_done_task_first_in_its_agents_queue() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let task = add(&mut store, "Make it green", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    let done = |summary: &str| Complete {
        summary: summary.into(),
        by: Some(paul.id),
        attachments: Vec::new(),
    };
    store
        .complete(task, &done("Made the button green"))
        .unwrap();
    assert!(store.agent_stop(paul.id, false).unwrap().task.is_none());
    let later = add(&mut store, "Later", Some(&paul.name), None);

    let reopened = store
        .comment(task, &says("Revert the change.", None))
        .unwrap()
        .task;
    assert_eq!(reopened.status, TaskStatus::Queued);
    assert!(reopened.reopened());
    assert_eq!(reopened.result.as_deref(), Some("Made the button green"));
    assert_eq!(reopened.assignee, Some(paul.id));
    assert_eq!(reopened.claimed_at, None);
    assert!(reopened.finished_at.is_some(), "it keeps when it was done");
    // The idle agent is woken for it, ahead of the task queued before the comment.
    assert_eq!(store.wake(paul.id).unwrap().task.map(|t| t.id), Some(task));
    let back = store.agent_stop(paul.id, false).unwrap();
    let back = back.task.unwrap();
    assert_eq!(back.task.id, task);
    assert!(back.task.reopened());
    assert_eq!(back.comments.last().unwrap().body, "Revert the change.");
    store.complete(task, &done("Reverted")).unwrap();
    let again = store.task(task).unwrap().task;
    assert_eq!(again.result.as_deref(), Some("Reverted"));
    assert!(!again.reopened());

    // Marked done by the user once reopened, it closes now, not when it was done before.
    std::thread::sleep(std::time::Duration::from_millis(2));
    store.comment(task, &says("Thanks.", None)).unwrap();
    let mark_done = TaskPatch {
        status: Some(TaskStatus::Done),
        ..TaskPatch::default()
    };
    store.update_task(task, &mark_done).unwrap();
    let closed = store.task(task).unwrap().task;
    assert!(closed.finished_at > again.finished_at, "{closed:?}");

    // The agent's own comment, a cancelled task and an answered question stay as they are.
    store
        .comment(task, &says("Reverted it.", Some(paul.id)))
        .unwrap();
    assert_eq!(store.task(task).unwrap().task.status, TaskStatus::Done);
    let cancel = TaskPatch {
        status: Some(TaskStatus::Cancelled),
        ..TaskPatch::default()
    };
    store.update_task(later, &cancel).unwrap();
    store.comment(later, &says("Never mind.", None)).unwrap();
    assert_eq!(
        store.task(later).unwrap().task.status,
        TaskStatus::Cancelled
    );
    let question = asks(&mut store, paul.id, "Blue or green?", None, None);
    store.comment(question, &says("Green.", None)).unwrap();
    store.comment(question, &says("Darker.", None)).unwrap();
    assert_eq!(store.task(question).unwrap().task.status, TaskStatus::Done);
}

#[test]
fn news_waits_for_an_idle_agent_in_the_wake_and_comes_with_next() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let task = add(&mut store, "one", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    // A turn that ends with a question to the user hands over nothing.
    store
        .comment(task, &says("Use the blue one.", None))
        .unwrap();
    let stop = store.agent_stop(paul.id, true).unwrap();
    assert!(stop.news.is_empty());

    let wake = store.wake(paul.id).unwrap();
    assert!(wake.task.is_none());
    assert_eq!(wake.news.len(), 1);
    // The wake hands nothing over: `next` does.
    assert_eq!(store.wake(paul.id).unwrap().news.len(), 1);
    assert_eq!(store.take_news(paul.id).unwrap().len(), 1);
    assert!(store.wake(paul.id).unwrap().news.is_empty());
}

#[test]
fn the_stop_hook_leaves_news_to_the_wake_after_six_in_a_row() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let task = add(&mut store, "one", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    for round in 0..6 {
        store
            .comment(task, &says(&format!("{round}"), None))
            .unwrap();
        assert_eq!(store.agent_stop(paul.id, false).unwrap().news.len(), 1);
    }
    store.comment(task, &says("seventh", None)).unwrap();
    assert!(store.agent_stop(paul.id, false).unwrap().news.is_empty());
    assert_eq!(store.wake(paul.id).unwrap().news.len(), 1);

    // The user's prompt starts the count again.
    store.agent_prompt(paul.id).unwrap();
    assert_eq!(store.agent_stop(paul.id, false).unwrap().news.len(), 1);

    // So does a tool call of the agent's, as it does for Claude Code.
    for round in 0..5 {
        store
            .comment(task, &says(&format!("{round}"), None))
            .unwrap();
        assert_eq!(store.agent_stop(paul.id, false).unwrap().news.len(), 1);
    }
    store.comment(task, &says("again", None)).unwrap();
    assert!(store.agent_stop(paul.id, false).unwrap().news.is_empty());
    store.comment(task, &says("On it.", Some(paul.id))).unwrap();
    assert_eq!(store.agent_stop(paul.id, false).unwrap().news.len(), 1);
}

#[test]
fn a_stop_that_hands_a_task_hands_the_news_whatever_went_before() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let question = asks(&mut store, paul.id, "Dark mode too?", None, None);
    for round in 0..6 {
        store
            .comment(question, &says(&format!("{round}"), None))
            .unwrap();
        assert_eq!(store.agent_stop(paul.id, false).unwrap().news.len(), 1);
    }
    store.comment(question, &says("seventh", None)).unwrap();
    let next = add(&mut store, "one", Some(&paul.name), None);
    // Said on the task while it was queued: it comes with the task, not as news.
    store
        .comment(next, &says("Mind the footer.", None))
        .unwrap();
    let stop = store.agent_stop(paul.id, false).unwrap();
    assert_eq!(stop.task.map(|detail| detail.task.id), Some(next));
    assert_eq!(stop.news.len(), 1);
    assert_eq!(stop.news[0].comment.body, "seventh");
}

#[test]
fn a_question_of_its_own_waits_from_the_start_and_its_answer_is_news() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let question = asks(&mut store, paul.id, "Dark mode too?", None, None);
    let task = store.task(question).unwrap().task;
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.kind, tasket_types::TaskKind::Question);
    assert_eq!(task.assignee, Some(paul.id));
    assert_eq!(store.agent(paul.id).unwrap().questions, 1);
    // Never queued: nothing to claim, and its agent cannot close it.
    assert!(matches!(
        store.claim(paul.id, false, None).unwrap(),
        Claim::Empty
    ));
    let done = Complete {
        summary: "never mind".into(),
        by: Some(paul.id),
        attachments: Vec::new(),
    };
    assert!(matches!(
        store.complete(question, &done),
        Err(CoreError::Conflict(_))
    ));

    let inbox = store.inbox(None).unwrap();
    assert_eq!(inbox.questions.len(), 1);
    assert_eq!(inbox.questions[0].text, "Dark mode too?");
    assert_eq!(inbox.questions[0].comment, None);

    let answered = store.comment(question, &says("Yes.", None)).unwrap();
    assert_eq!(answered.task.status, TaskStatus::Done);
    assert_eq!(answered.comments[0].kind, CommentKind::Answer);
    assert!(store.inbox(None).unwrap().questions.is_empty());
    let news = store.take_news(paul.id).unwrap();
    assert_eq!(news.len(), 1);
    assert!(news[0].answers_question);
    assert_eq!(news[0].task.id, question);
    // What the user adds later is a comment on it, not a second answer.
    store
        .comment(question, &says("Only in settings.", None))
        .unwrap();
    let news = store.take_news(paul.id).unwrap();
    assert_eq!(news.len(), 1);
    assert!(!news[0].answers_question);
    // It stays with the agent that asked it.
    let ada = register(&mut store, "s2", None).agent;
    let give = TaskPatch {
        assignee: Some(ada.name.clone()),
        ..TaskPatch::default()
    };
    assert!(matches!(
        store.update_task(question, &give),
        Err(CoreError::Conflict(_))
    ));
    // It is over: not queued again.
    let reopen = TaskPatch {
        status: Some(TaskStatus::Queued),
        ..TaskPatch::default()
    };
    assert!(matches!(
        store.update_task(question, &reopen),
        Err(CoreError::Invalid(_))
    ));
}

fn point(ask: &str, options: &[&str], recommended: &[u32], many: bool) -> Point {
    Point {
        ask: ask.into(),
        options: options
            .iter()
            .map(|text| Choice {
                text: (*text).into(),
                why: None,
            })
            .collect(),
        recommended: recommended.to_vec(),
        many,
    }
}

fn pick(point: u32, options: &[u32], note: &str) -> Pick {
    Pick {
        point,
        options: options.to_vec(),
        note: note.into(),
    }
}

#[test]
fn a_question_keeps_its_points_and_the_picks_are_the_answers_words() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let task = add(&mut store, "Export the trips", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    let points = vec![
        point("Which format", &["CSV", "JSON"], &[0], false),
        point("Which columns", &["Line", "Stop", "Delay"], &[0, 1], true),
    ];
    let asked = NewComment {
        question: true,
        points: points.clone(),
        ..says("Two things before I start.", Some(paul.id))
    };
    let detail = store.comment(task, &asked).unwrap();
    assert_eq!(detail.comments[0].points, points);
    assert_eq!(store.inbox(None).unwrap().questions[0].points, points);
    let question = Some(detail.comments[0].id);

    // Picks that do not fit the points change nothing.
    for (picks, why) in [
        (
            vec![pick(0, &[0, 1], "")],
            "point 1: the picked options are more than",
        ),
        (
            vec![pick(1, &[3], "")],
            "point 2: the picked options name one the point",
        ),
        (vec![pick(2, &[0], "")], "the question has no point 3"),
    ] {
        let answer = NewComment {
            picks,
            picks_on: question,
            ..says("", None)
        };
        match store.comment(task, &answer) {
            Err(CoreError::Invalid(refused)) => assert!(refused.starts_with(why), "{refused}"),
            other => panic!("{other:?}"),
        }
    }
    // Picks made on another question would name this one's options by their places.
    for other in [None, question.map(|id| id + 1)] {
        let stale = NewComment {
            picks: vec![pick(0, &[0], "")],
            picks_on: other,
            ..says("", None)
        };
        assert!(matches!(
            store.comment(task, &stale),
            Err(CoreError::Conflict(_))
        ));
    }
    // Picks with nothing in them are no answer.
    let nothing = NewComment {
        picks: vec![pick(0, &[], " ")],
        picks_on: question,
        ..says("", None)
    };
    assert!(matches!(
        store.comment(task, &nothing),
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(store.task(task).unwrap().task.status, TaskStatus::Blocked);

    let answer = NewComment {
        picks: vec![pick(1, &[2, 0], "No stop names."), pick(0, &[1], "")],
        picks_on: question,
        ..says("Start with one line.", None)
    };
    let detail = store.comment(task, &answer).unwrap();
    assert_eq!(detail.task.status, TaskStatus::Queued);
    let answered = &detail.comments[1];
    assert_eq!(answered.kind, CommentKind::Answer);
    assert_eq!(
        answered.body,
        "1. Which format\n   b) JSON\n\
         2. Which columns\n   a) Line\n   c) Delay\n   Note: No stop names.\n\n\
         Start with one line."
    );
    assert!(answered.points.is_empty());
    // Answered, the task waits for no picks.
    let late = NewComment {
        picks: vec![pick(0, &[0], "")],
        picks_on: question,
        ..says("", None)
    };
    assert!(matches!(
        store.comment(task, &late),
        Err(CoreError::Conflict(_))
    ));
}

#[test]
fn a_question_of_its_own_takes_points_and_only_questions_do() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let points = vec![point("Dark mode too", &["Yes", "No"], &[], false)];
    let new = |question, points: &[Point]| NewTask {
        points: points.to_vec(),
        title: None,
        body: "Before the theme lands.".into(),
        done_when: None,
        assignee: None,
        project: None,
        source: Source::Mcp,
        context: None,
        attachments: Vec::new(),
        by: Some(paul.id),
        question,
        page: None,
        element: None,
    };
    let question = store.create_task(&new(true, &points)).unwrap();
    assert_eq!(question.points, points);
    assert_eq!(store.inbox(None).unwrap().questions[0].points, points);
    let answer = NewComment {
        picks: vec![pick(0, &[], "Only in settings.")],
        ..says("", None)
    };
    let detail = store.comment(question.id, &answer).unwrap();
    assert_eq!(detail.task.status, TaskStatus::Done);
    assert_eq!(
        detail.comments[0].body,
        "1. Dark mode too\n   None of the options.\n   Note: Only in settings."
    );
    let news = store.take_news(paul.id).unwrap();
    assert!(news[0].answers_question);

    assert!(matches!(
        store.create_task(&new(false, &points)),
        Err(CoreError::Invalid(_))
    ));
    let one_option = vec![point("Dark mode too", &["Yes"], &[], false)];
    assert!(matches!(
        store.create_task(&new(true, &one_option)),
        Err(CoreError::Invalid(_))
    ));
    let task = add(&mut store, "Theme", Some(&paul.name), None);
    let note = NewComment {
        points,
        ..says("Not a question.", Some(paul.id))
    };
    assert!(matches!(
        store.comment(task, &note),
        Err(CoreError::Invalid(_))
    ));
    // A question in words takes no picks.
    store.claim(paul.id, false, None).unwrap();
    let asked = NewComment {
        question: true,
        ..says("Which button?", Some(paul.id))
    };
    let asked = store.comment(task, &asked).unwrap();
    let picks = NewComment {
        picks: vec![pick(0, &[0], "")],
        picks_on: Some(asked.comments[0].id),
        ..says("", None)
    };
    assert!(matches!(
        store.comment(task, &picks),
        Err(CoreError::Invalid(_))
    ));
}

#[test]
fn only_agents_ask_and_a_question_takes_no_question() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let by_user = NewTask {
        points: Vec::new(),
        title: None,
        body: "Why?".into(),
        done_when: None,
        assignee: None,
        project: None,
        source: Source::Cli,
        context: None,
        attachments: Vec::new(),
        by: None,
        question: true,
        page: None,
        element: None,
    };
    assert!(matches!(
        store.create_task(&by_user),
        Err(CoreError::Invalid(_))
    ));
    let question = asks(&mut store, paul.id, "Dark mode too?", None, None);
    let again = NewComment {
        question: true,
        ..says("And light?", Some(paul.id))
    };
    assert!(matches!(
        store.comment(question, &again),
        Err(CoreError::Conflict(_))
    ));
    // Only the user's answer closes it: no agent answers in the user's place.
    let ada = register(&mut store, "s2", None).agent;
    let answer = NewComment {
        answer: true,
        ..says("Yes.", Some(ada.id))
    };
    assert!(matches!(
        store.comment(question, &answer),
        Err(CoreError::Conflict(_))
    ));
    assert_eq!(
        store.task(question).unwrap().task.status,
        TaskStatus::Blocked
    );
}

#[test]
fn the_inbox_of_a_page_holds_the_questions_about_it() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let orders = "http://localhost:3000/orders";
    let about_orders = asks(
        &mut store,
        paul.id,
        "This button?",
        Some("http://localhost:3000/orders?tab=2"),
        Some("button.save"),
    );
    asks(&mut store, paul.id, "Anything else?", None, None);
    // An element needs its page, and a page is a URL.
    for (page, element) in [(None, Some("button.save")), (Some("/orders"), None)] {
        let without = NewTask {
            points: Vec::new(),
            title: None,
            body: "Where?".into(),
            done_when: None,
            assignee: None,
            project: None,
            source: Source::Mcp,
            context: None,
            attachments: Vec::new(),
            by: Some(paul.id),
            question: true,
            page: page.map(Into::into),
            element: element.map(Into::into),
        };
        assert!(matches!(
            store.create_task(&without),
            Err(CoreError::Invalid(_))
        ));
    }

    let here = store.inbox(Some(orders)).unwrap();
    assert_eq!(here.questions.len(), 1);
    assert_eq!(here.questions[0].task.id, about_orders);
    let anchor = here.questions[0].anchor.as_ref().unwrap();
    assert_eq!(anchor.element.as_deref(), Some("button.save"));
    assert!(here.unseen.is_empty());
    assert!(
        store
            .inbox(Some("http://localhost:3000/cart"))
            .unwrap()
            .questions
            .is_empty()
    );
    // It is among the page's tasks, as the ones filed from the page are.
    let on_page = TaskQuery {
        page: Some(orders.into()),
        open: true,
        ..TaskQuery::default()
    };
    assert_eq!(store.tasks(&on_page).unwrap()[0].id, about_orders);
}

#[test]
fn the_latest_closed_tasks_come_last_closed_first() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let close = |store: &mut Store, title: &str, status: TaskStatus| {
        let id = add(store, title, Some(&paul.name), None);
        let patch = TaskPatch {
            status: Some(status),
            ..TaskPatch::default()
        };
        store.update_task(id, &patch).unwrap();
        // Each closes in a millisecond of its own.
        std::thread::sleep(std::time::Duration::from_millis(2));
        id
    };
    let first = close(&mut store, "first", TaskStatus::Done);
    let second = close(&mut store, "second", TaskStatus::Cancelled);
    let third = close(&mut store, "third", TaskStatus::Done);
    add(&mut store, "open", Some(&paul.name), None);
    let latest = |count| TaskQuery {
        status: Some("done,cancelled".into()),
        latest: Some(count),
        ..TaskQuery::default()
    };
    let ids = |tasks: Vec<Task>| tasks.iter().map(|task| task.id).collect::<Vec<_>>();
    assert_eq!(ids(store.tasks(&latest(2)).unwrap()), [third, second]);
    assert_eq!(
        ids(store.tasks(&latest(9)).unwrap()),
        [third, second, first]
    );
}

#[test]
fn a_question_on_a_task_may_name_its_element() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let task = add(&mut store, "one", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    let about = NewComment {
        question: true,
        page: Some("http://localhost:3000/cart".into()),
        element: Some("src/cart/Total.tsx:12".into()),
        ..says("This total?", Some(paul.id))
    };
    let detail = store.comment(task, &about).unwrap();
    let asked = detail.comments.last().unwrap();
    assert_eq!(
        asked.anchor.as_ref().unwrap().element.as_deref(),
        Some("src/cart/Total.tsx:12")
    );
    let inbox = store.inbox(Some("http://localhost:3000/cart")).unwrap();
    assert_eq!(inbox.questions[0].comment, Some(asked.id));
    assert_eq!(inbox.questions[0].text, "This total?");
    // Without a page, the task was filed from none: there is no page to put it on.
    let nowhere = NewComment {
        question: true,
        element: Some(".total".into()),
        ..says("Or this?", Some(paul.id))
    };
    assert!(matches!(
        store.comment(task, &nowhere),
        Err(CoreError::Invalid(_))
    ));
}

fn attaching(body: &str, by: Option<i64>, attachments: Vec<i64>) -> NewComment {
    NewComment {
        attachments,
        ..says(body, by)
    }
}

#[test]
fn a_comment_takes_attachments_and_needs_no_words_with_them() {
    let mut store = store();
    let paul = register(&mut store, "s1", Some("/w/shop")).agent;
    let task = add(&mut store, "Fix the header", Some(&paul.name), None);
    let shot = store
        .add_attachment("image/png", None, 100, Some((800, 600)))
        .unwrap();
    let log = store
        .add_attachment("text/plain", Some("build.log"), 200, None)
        .unwrap();
    assert_eq!((shot.task, shot.comment), (None, None));

    assert!(store.comment(task, &says(" ", None)).is_err());
    let detail = store
        .comment(task, &attaching(" ", None, vec![shot.id, log.id]))
        .unwrap();
    let comment = &detail.comments[0];
    assert_eq!(comment.body, "");
    let attached: Vec<_> = comment.attachments.iter().map(|a| a.id).collect();
    assert_eq!(attached, [shot.id, log.id]);
    assert_eq!(comment.attachments[1].name.as_deref(), Some("build.log"));
    assert_eq!(comment.attachments[1].comment, Some(comment.id));
    assert_eq!(comment.attachments[1].task, Some(task));
    // They are the comment's, not the task's own.
    assert!(detail.attachments.is_empty() && detail.files.is_empty());
    // The event and the news carry them too.
    let events = store.take_events();
    let in_event = events.iter().find_map(|event| match &event.change {
        Change::Comment { comment } => Some(comment.attachments.len()),
        _ => None,
    });
    assert_eq!(in_event, Some(2));
    store.claim(paul.id, false, None).unwrap();
    let more = store
        .add_attachment("image/png", None, 100, Some((800, 600)))
        .unwrap();
    store
        .comment(task, &attaching("And this", None, vec![more.id]))
        .unwrap();
    let news = store.take_news(paul.id).unwrap();
    assert_eq!(news[0].comment.attachments[0].id, more.id);

    // Taken once: neither another comment nor a task gets it again.
    let again = store.comment(task, &attaching("again", None, vec![shot.id]));
    assert!(matches!(again, Err(CoreError::Invalid(why)) if why.contains("taken already")));
    assert_eq!(store.task(task).unwrap().comments.len(), 2);
    // A question still needs its words.
    let spare = store
        .add_attachment("image/png", None, 100, Some((800, 600)))
        .unwrap();
    let mut asks = attaching("", Some(paul.id), vec![spare.id]);
    asks.question = true;
    assert!(store.comment(task, &asks).is_err());
}

#[test]
fn a_tasks_own_files_stand_beside_its_images() {
    let mut store = store();
    let shot = store
        .add_attachment("image/webp", None, 100, Some((800, 600)))
        .unwrap();
    let pdf = store
        .add_attachment("application/pdf", Some("spec.pdf"), 200, None)
        .unwrap();
    let wide = store
        .add_attachment("image/png", Some("wide.png"), 300, Some((2880, 1800)))
        .unwrap();
    let task = store
        .create_task(&NewTask {
            points: Vec::new(),
            title: None,
            body: "Build what the spec says".into(),
            done_when: None,
            assignee: None,
            project: None,
            source: Source::Cli,
            context: None,
            attachments: vec![pdf.id, shot.id, wide.id],
            by: None,
            question: false,
            page: None,
            element: None,
        })
        .unwrap();
    let detail = store.task(task.id).unwrap();
    // A client from before files reads `attachments` as images only, and its bridge sends
    // them all to its agent: so an image too large for that stands with the files.
    assert_eq!(detail.attachments.len(), 1);
    assert_eq!(detail.attachments[0].id, shot.id);
    let files: Vec<_> = detail.files.iter().map(|file| file.id).collect();
    assert_eq!(files, [pdf.id, wide.id]);
    assert_eq!(detail.files[1].image(), Some(tasket_types::ImageType::Png));
    assert_eq!(
        (detail.files[1].width, detail.files[1].height),
        (Some(2880), Some(1800))
    );
    assert!(!detail.files[1].inline());
}

#[test]
fn a_tasks_attachments_have_a_limit_together() {
    let mut store = store();
    let task = add(&mut store, "Fix the header", None, None);
    let ten = 10 << 20;
    for _ in 0..5 {
        let file = store
            .add_attachment("application/zip", None, ten, None)
            .unwrap();
        store
            .comment(task, &attaching("", None, vec![file.id]))
            .unwrap();
    }
    let one_more = store.add_attachment("text/plain", None, 1, None).unwrap();
    let over = store.comment(task, &attaching("", None, vec![one_more.id]));
    assert!(matches!(over, Err(CoreError::Invalid(why)) if why.contains("50 MiB")));
    // Refused whole: the comment is not there, and the upload is still free.
    assert_eq!(store.task(task).unwrap().comments.len(), 5);
    assert_eq!(store.attachment(one_more.id).unwrap().task, None);
}

#[test]
fn completing_files_the_summary_as_a_done_comment() {
    let mut store = store();
    let paul = register(&mut store, "s1", Some("/w/shop")).agent;
    let task = add(&mut store, "Fix the header", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    let shot = store
        .add_attachment("image/png", None, 100, Some((800, 600)))
        .unwrap();
    store.take_events();
    let done = Complete {
        summary: "Made it sticky".into(),
        by: Some(paul.id),
        attachments: vec![shot.id],
    };
    let closed = store.complete(task, &done).unwrap();
    assert_eq!(closed.result.as_deref(), Some("Made it sticky"));
    // A summary is no comment the user has yet to see.
    assert_eq!(closed.new_comments, 0);
    assert!(store.inbox(None).unwrap().unseen.is_empty());
    let detail = store.task(task).unwrap();
    let summary = &detail.comments[0];
    assert!(summary.done);
    assert_eq!(summary.kind, CommentKind::Note);
    assert_eq!(summary.body, "Made it sticky");
    assert_eq!(summary.author.name(), paul.name);
    assert_eq!(summary.attachments[0].id, shot.id);
    let changes: Vec<_> = store
        .take_events()
        .into_iter()
        .map(|event| match event.change {
            Change::Comment { comment } => format!("comment done={}", comment.done),
            Change::Task { task } => format!("task {}", task.status),
            _ => "other".into(),
        })
        .collect();
    assert_eq!(changes[..2], ["comment done=true", "task done"]);

    // Reopened and completed again, both rounds' summaries stay in the discussion.
    store.comment(task, &says("Not on mobile", None)).unwrap();
    store.claim(paul.id, false, None).unwrap();
    let again = Complete {
        summary: "Sticky on mobile too".into(),
        by: Some(paul.id),
        attachments: Vec::new(),
    };
    let closed = store.complete(task, &again).unwrap();
    assert_eq!(closed.result.as_deref(), Some("Sticky on mobile too"));
    let detail = store.task(task).unwrap();
    let summaries: Vec<_> = detail
        .comments
        .iter()
        .filter(|comment| comment.done)
        .map(|comment| comment.body.as_str())
        .collect();
    assert_eq!(summaries, ["Made it sticky", "Sticky on mobile too"]);

    // The user closing an agent's task with a summary is no news to that agent.
    let other = add(&mut store, "Another", Some(&paul.name), None);
    store.claim(paul.id, false, None).unwrap();
    let by_user = Complete {
        summary: "Did it myself".into(),
        by: None,
        attachments: Vec::new(),
    };
    store.complete(other, &by_user).unwrap();
    assert!(store.take_news(paul.id).unwrap().is_empty());
    assert!(store.task(other).unwrap().comments[0].author.is_user());
}

#[test]
fn a_deleted_task_is_gone_with_its_comments_files_and_events() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let kept = add(&mut store, "Stays", Some(&paul.name), None);
    store.comment(kept, &says("Keep this", None)).unwrap();
    let shot = store
        .add_attachment("image/png", None, 100, Some((800, 600)))
        .unwrap();
    let gone = store
        .create_task(&NewTask {
            points: Vec::new(),
            title: None,
            body: "Goes".into(),
            done_when: None,
            assignee: Some(paul.name.clone()),
            project: None,
            source: Source::Cli,
            context: None,
            attachments: vec![shot.id],
            by: None,
            question: false,
            page: None,
            element: None,
        })
        .unwrap()
        .id;
    // An agent works on it: that keeps nobody from deleting it.
    assert_eq!(
        claimed_id(store.claim(paul.id, false, Some(gone)).unwrap()),
        gone
    );
    let log = store
        .add_attachment("text/plain", Some("build.log"), 200, None)
        .unwrap();
    store
        .comment(gone, &attaching("The log", Some(paul.id), vec![log.id]))
        .unwrap();
    store.take_events();

    let mut had: Vec<_> = store
        .delete_task(gone)
        .unwrap()
        .iter()
        .map(|attachment| attachment.id)
        .collect();
    had.sort_unstable();
    assert_eq!(had, [shot.id, log.id]);
    assert!(matches!(store.task(gone), Err(CoreError::NotFound(_))));
    assert!(matches!(
        store.attachment(log.id),
        Err(CoreError::NotFound(_))
    ));
    assert_eq!(store.task(kept).unwrap().comments.len(), 1);

    // One event says so, under a name of its own in the stream.
    let events = store.take_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].change, Change::TaskDeleted { task: gone });
    assert_eq!(events[0].change.stream_name(), "task_deleted");
    // A client that resumes is sent nothing of the task but that it is gone.
    let Replay::Events(stored) = store.events_since(0).unwrap() else {
        panic!("no gap expected");
    };
    let about = |event: &Event| match &event.change {
        Change::Task { task } => Some(task.id),
        Change::Comment { comment } => Some(comment.task),
        Change::TaskDeleted { task } => Some(*task),
        _ => None,
    };
    let of_gone: Vec<_> = stored
        .iter()
        .filter(|event| about(event) == Some(gone))
        .collect();
    assert_eq!(of_gone.len(), 1, "{of_gone:?}");
    assert_eq!(of_gone[0].id, events[0].id);
    assert!(stored.iter().any(|event| about(event) == Some(kept)));

    // Its agent learns at its next call, and takes what is next.
    let done = Complete {
        summary: "Done".into(),
        by: Some(paul.id),
        attachments: Vec::new(),
    };
    assert!(matches!(
        store.complete(gone, &done),
        Err(CoreError::NotFound(_))
    ));
    assert_eq!(claimed_id(store.claim(paul.id, false, None).unwrap()), kept);
    assert!(matches!(
        store.delete_task(gone),
        Err(CoreError::NotFound(_))
    ));
    // It was the newest task, and still no later one gets its number: a late call for
    // it must not reach another task.
    assert_eq!(add(&mut store, "Next", None, None), gone + 1);
    store.delete_task(kept).unwrap();
    assert_eq!(add(&mut store, "And one more", None, None), gone + 2);
}

#[test]
fn settings_hold_and_have_their_limits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasket.db");
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.settings().unwrap().autodelete_days, 0, "off at first");
    let set = |days| SettingsPatch {
        autodelete_days: Some(days),
    };
    assert_eq!(store.update_settings(&set(30)).unwrap().autodelete_days, 30);
    // A patch that names nothing changes nothing.
    let same = store.update_settings(&SettingsPatch::default()).unwrap();
    assert_eq!(same.autodelete_days, 30);
    assert!(matches!(
        store.update_settings(&set(MAX_AUTODELETE_DAYS + 1)),
        Err(CoreError::Invalid(_))
    ));
    drop(store);
    // As after a restart of the server.
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.settings().unwrap().autodelete_days, 30);
    assert_eq!(store.update_settings(&set(0)).unwrap().autodelete_days, 0);
}

#[test]
fn only_tasks_closed_long_enough_ago_expire() {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let open = add(&mut store, "Open", Some(&paul.name), None);
    let done = add(&mut store, "Done", Some(&paul.name), None);
    let reopened = add(&mut store, "Reopened", None, None);
    let close = |store: &mut Store, task, status| {
        let patch = TaskPatch {
            status: Some(status),
            ..TaskPatch::default()
        };
        store.update_task(task, &patch).unwrap().finished_at
    };
    let closed_at = close(&mut store, done, TaskStatus::Done).unwrap();
    close(&mut store, reopened, TaskStatus::Cancelled);
    close(&mut store, reopened, TaskStatus::Queued);

    assert!(
        store
            .delete_expired(closed_at + 400 * DAY)
            .unwrap()
            .is_empty()
    );
    store
        .update_settings(&SettingsPatch {
            autodelete_days: Some(30),
        })
        .unwrap();
    assert!(
        store
            .delete_expired(closed_at + 30 * DAY - 1)
            .unwrap()
            .is_empty()
    );
    let gone: Vec<_> = store
        .delete_expired(closed_at + 30 * DAY)
        .unwrap()
        .into_iter()
        .map(|(task, _)| task)
        .collect();
    assert_eq!(gone, [done]);
    assert!(!store.has_task(done).unwrap());
    assert!(store.has_task(open).unwrap() && store.has_task(reopened).unwrap());
    assert!(
        store
            .delete_expired(closed_at + 30 * DAY)
            .unwrap()
            .is_empty()
    );

    // The answer to a question of its own closes it. Until its agent has read the
    // answer, the question stays, however long ago that was.
    let question = asks(&mut store, paul.id, "Which one?", None, None);
    let answered = store
        .comment(question, &says("The left one", None))
        .unwrap();
    assert_eq!(answered.task.status, TaskStatus::Done);
    let later = answered.task.finished_at.unwrap() + 400 * DAY;
    assert!(store.delete_expired(later).unwrap().is_empty());
    assert_eq!(store.take_news(paul.id).unwrap().len(), 1);
    let gone = store.delete_expired(later).unwrap();
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].0, question);
}

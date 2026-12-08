use tasket_core::{CoreError, Replay, Store};
use tasket_types::{
    AgentPatch, AgentView, AutoTake, Change, Claim, Client, CommentKind, Complete, Event,
    NewComment, NewProject, NewTask, Place, ProcessRef, ProjectPatch, RegisterAgent, SessionSource,
    Source, TaskPatch, TaskQuery, TaskStatus, Turn,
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
            title: None,
            body: body.into(),
            done_when: None,
            assignee: to.map(Into::into),
            project: project.map(Into::into),
            source: Source::Cli,
            context: None,
            attachments: Vec::new(),
            by: None,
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
    // Still holding the first task: no second claim.
    assert!(matches!(
        store.claim(paul.id, false, None).unwrap(),
        Claim::Holding { task } if task.id == first
    ));
    store
        .complete(
            first,
            &Complete {
                summary: "done".into(),
                by: Some(paul.id),
            },
        )
        .unwrap();
    assert_eq!(
        claimed_id(store.claim(paul.id, false, None).unwrap()),
        second
    );
    let view = store.agent(paul.id).unwrap();
    assert_eq!(view.current.unwrap().id, second);
    assert_eq!(view.agent.turn, Turn::Busy);
}

#[test]
fn stop_chains_the_next_task() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let id = add(&mut store, "fix the label", Some(&paul.name), None);

    let handed = store.agent_stop(paul.id, false).unwrap().unwrap();
    assert_eq!(handed.task.id, id);
    assert_eq!(handed.task.status, TaskStatus::InProgress);
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Busy);
    // Holding it now, so the next stop hands over nothing.
    assert!(store.agent_stop(paul.id, false).unwrap().is_none());
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Idle);
}

#[test]
fn stop_after_a_question_to_the_user_takes_nothing() {
    let mut store = store();
    let paul = register(&mut store, "s1", None).agent;
    let id = add(&mut store, "waiting", Some(&paul.name), None);

    assert!(store.agent_stop(paul.id, true).unwrap().is_none());
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Waiting);
    assert_eq!(store.task(id).unwrap().task.status, TaskStatus::Queued);

    store.agent_prompt(paul.id).unwrap();
    assert_eq!(store.agent(paul.id).unwrap().agent.turn, Turn::Busy);
    assert_eq!(
        store.agent_stop(paul.id, false).unwrap().unwrap().task.id,
        id
    );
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

    assert!(store.agent_stop(paul.id, false).unwrap().is_none());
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
                body: "Which button?".into(),
                by: Some(paul.id),
                question: true,
                answer: false,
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
            },
        )
        .unwrap();

    let answered = store
        .comment(
            unclear,
            &NewComment {
                body: "The save one".into(),
                by: None,
                question: false,
                answer: false,
            },
        )
        .unwrap();
    assert_eq!(answered.task.status, TaskStatus::Queued);
    assert_eq!(answered.comments.last().unwrap().kind, CommentKind::Answer);

    let back = store.agent_stop(paul.id, false).unwrap().unwrap();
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
                body: "?".into(),
                by: None,
                question: true,
                answer: false,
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

    assert!(store.agent_stop(paul.id, false).unwrap().is_none());
    store
        .update_agent(
            paul.id,
            &AgentPatch {
                auto_take: Some(AutoTake::NamedAndProject),
                ..AgentPatch::default()
            },
        )
        .unwrap();
    let handed = store.agent_stop(paul.id, false).unwrap().unwrap();
    assert_eq!(handed.task.id, pooled);
    assert_eq!(handed.task.assignee, Some(paul.id));
    assert!(store.agent_stop(paul.id, false).unwrap().is_none());
}

#[test]
fn an_idle_agent_is_woken_for_the_task_next_would_take() {
    let mut store = store();
    let paul = register(&mut store, "s1", Some("/w/shop")).agent;
    let patch = |store: &mut Store, patch: AgentPatch| store.update_agent(paul.id, &patch).unwrap();
    let woken = |store: &Store| store.wake(paul.id).unwrap().map(|task| task.id);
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
    assert!(store.agent_stop(paul.id, false).unwrap().is_none());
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
                body: "noted".into(),
                by: Some(paul.id),
                question: false,
                answer: false,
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
                body: "?".into(),
                by: Some(paul.id),
                question: true,
                answer: false,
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
        body: "?".into(),
        by: Some(ada.id),
        question: true,
        answer: false,
    };
    assert!(matches!(
        store.comment(id, &ask).unwrap_err(),
        CoreError::Conflict(_)
    ));
    let done = Complete {
        summary: "x".into(),
        by: Some(ada.id),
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

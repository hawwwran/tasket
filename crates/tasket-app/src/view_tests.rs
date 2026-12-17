//! The views, rendered headless with Iced's simulator (plan section 3: the app has no
//! accessibility support, so the desktop's UI tools cannot drive it).
//!
//! `TASKET_APP_SNAPSHOTS=<dir>` also writes each screen as a PNG there, to look at.

use iced::{Size, window};
use iced_test::Simulator;
use tasket_client::StreamItem;
use tasket_install::{
    BrowserSummary, CheckSummary, ClientSummary, PlanSummary, ServiceState, ServiceSummary,
    SkippedSummary,
};
use tasket_types::paths::DataDir;
use tasket_types::{
    Agent, AgentView, AppCapture, AppInfo, AppPick, Attachment, Author, AutoTake, Capture, Change,
    Choice, Client, CodeLocation, Comment, CommentKind, ConnectedApp, Context, EXTENSION_ID,
    Element, Event, Page, PairCode, Pairing, Picked, Point, Project, Settings, Source, Task,
    TaskDetail, TaskStatus, Turn,
};

use crate::app::{Action, App, Message, Pasted, Screen, Shortcut};
use crate::host::Host;
use crate::integrations::Part;
use crate::link::Signal;
use crate::model::{Lane, Show, Snapshot};
use crate::theme::{self, Layout};
use crate::{agents, apps, attach, choices, integrations, queue, settings, task};

fn agent(id: i64, name: &str, note: Option<&str>, turn: Turn) -> Agent {
    Agent {
        id,
        name: name.into(),
        client: Client::ClaudeCode,
        session_key: format!("session-{id}"),
        cwd: None,
        project: Some("shop-web".into()),
        note: note.map(Into::into),
        auto_take: AutoTake::Named,
        paused: false,
        turn,
        last_seen: now() - 120_000,
        created_at: 1,
        ended_at: None,
    }
}

fn task(id: i64, title: &str, status: TaskStatus, assignee: Option<(i64, &str)>) -> Task {
    Task {
        points: Vec::new(),
        id,
        title: title.into(),
        body: title.into(),
        done_when: None,
        status,
        assignee: assignee.map(|(id, _)| id),
        assignee_name: assignee.map(|(_, name)| name.into()),
        project: Some("shop-web".into()),
        position: id as f64,
        created_by: Author::User,
        source: Source::App,
        context: None,
        result: None,
        created_at: now() - 20 * 60_000,
        claimed_at: None,
        finished_at: None,
        updated_at: 1,
        kind: tasket_types::TaskKind::Task,
        anchor: None,
        new_comments: 0,
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

pub(crate) fn snapshot() -> Snapshot {
    let paul = agent(1, "Paul", Some("working on shop-web"), Turn::Busy);
    let mut zoe = agent(2, "Zoe", Some("checkout flow"), Turn::Idle);
    zoe.paused = true;
    let mut kira = agent(3, "Kira", None, Turn::Idle);
    kira.ended_at = Some(5);
    let mut backlog = task(17, "Try the dark theme", TaskStatus::Queued, None);
    backlog.project = None;
    let mut done = task(
        18,
        "Fix the footer links",
        TaskStatus::Done,
        Some((1, "Paul")),
    );
    done.result = Some("Pointed them at the new routes".into());
    done.finished_at = Some(now());
    Snapshot {
        tasks: vec![
            task(
                12,
                "Which currency on the cart page?",
                TaskStatus::Blocked,
                Some((1, "Paul")),
            ),
            task(
                14,
                "Remove the ... in the button",
                TaskStatus::InProgress,
                Some((1, "Paul")),
            ),
            task(
                15,
                "Align the totals",
                TaskStatus::Queued,
                Some((1, "Paul")),
            ),
            task(16, "Translate the error page", TaskStatus::Queued, None),
            backlog,
            done,
            task(
                19,
                "Old task of an ended session",
                TaskStatus::Queued,
                Some((3, "Kira")),
            ),
        ],
        agents: [paul, zoe, kira]
            .into_iter()
            .map(|agent| AgentView {
                agent,
                queued: 0,
                questions: 0,
                current: None,
            })
            .collect(),
        projects: vec![Project {
            name: "shop-web".into(),
            urls: vec!["http://localhost:5173".into()],
            created_at: 1,
        }],
        questions: vec![Comment {
            points: Vec::new(),
            id: 9,
            task: 12,
            author: Author::Agent {
                id: Some(1),
                name: "Paul".into(),
            },
            body: "Euro or the shop's own currency?".into(),
            kind: CommentKind::Question,
            created_at: now() - 300_000,
            reply_to: None,
            anchor: None,
            done: false,
            attachments: Vec::new(),
        }],
    }
}

/// The app in Lanes, its layout when nothing else was chosen.
pub(crate) fn loaded() -> App {
    let (mut app, _) = App::boot(
        DataDir::at("/nonexistent/tasket"),
        Ok(Host::Direct("/nonexistent/bin/tasket".into())),
    );
    let _ = app.update(Message::Stream(Signal::Item(StreamItem::Ready(0))));
    // The stream's Ready started the first load.
    let _ = app.update(Message::Loaded(1, Ok(snapshot())));
    app
}

fn loaded_in_roll_call() -> App {
    let mut app = loaded();
    let _ = app.update(Message::Layout(Layout::RollCall));
    app
}

/// The window as the app draws it, at the size the app believes it has and with the
/// fonts it ships.
fn screen(app: &App) -> Simulator<'_, Message> {
    Simulator::with_size(
        theme::settings(),
        app.size(),
        app.view(window::Id::unique()),
    )
}

fn resize(app: &mut App, width: f32, height: f32) {
    let _ = app.update(Message::Resized(Size::new(width, height)));
}

fn png() -> Vec<u8> {
    let mut picture = image::RgbaImage::from_pixel(240, 80, image::Rgba([240, 240, 245, 255]));
    for x in 20..220 {
        for y in [20, 60] {
            picture.put_pixel(x, y, image::Rgba([229, 72, 77, 255]));
        }
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

pub(crate) fn detail() -> TaskDetail {
    let mut task = task(
        14,
        "Remove the ... in the button",
        TaskStatus::Blocked,
        Some((1, "Paul")),
    );
    task.body = "Remove the **...** in the button.\n\nIt reads *Save...* on the cart page.".into();
    task.context = Some(Context::Page(Box::new(Capture {
        page: Page {
            url: "http://localhost:5173/cart".into(),
            title: Some("Cart".into()),
            viewport: None,
            device_pixel_ratio: Some(1.0),
        },
        element: Some(Element {
            selector: "#save".into(),
            tag: "button".into(),
            name: Some("Save...".into()),
            ..Element::default()
        }),
        source: vec![CodeLocation {
            file: "src/cart/SaveButton.tsx".into(),
            line: Some(12),
            column: Some(5),
        }],
        components: vec!["SaveButton".into(), "CartPage".into()],
        more: vec![Picked {
            element: Element {
                selector: "#cancel".into(),
                tag: "button".into(),
                ..Element::default()
            },
            source: Vec::new(),
            components: Vec::new(),
        }],
        region: None,
    })));
    TaskDetail {
        task,
        comments: vec![Comment {
            points: Vec::new(),
            id: 1,
            task: 14,
            author: Author::Agent {
                id: Some(1),
                name: "Paul".into(),
            },
            body: "There are two Save buttons on that page. Which one?".into(),
            kind: CommentKind::Question,
            created_at: now() - 300_000,
            reply_to: None,
            anchor: None,
            done: false,
            attachments: Vec::new(),
        }],
        attachments: vec![Attachment {
            id: 7,
            task: Some(14),
            comment: None,
            name: None,
            mime: "image/png".into(),
            size: 100,
            created_at: 1,
            width: None,
            height: None,
        }],
        files: Vec::new(),
    }
}

/// The task of `detail`, with a question that lists three points to decide.
pub(crate) fn detail_with_points() -> TaskDetail {
    let choice = |text: &str, why: Option<&str>| Choice {
        text: text.into(),
        why: why.map(Into::into),
    };
    let mut asked = detail();
    asked.comments[0].body = "Three things before I touch the button.".into();
    asked.comments[0].points = vec![
        Point {
            ask: "Which of the two Save buttons".into(),
            options: vec![
                choice(
                    "The one in the form",
                    Some("It is the one in your screenshot."),
                ),
                choice("The one in the toolbar", None),
            ],
            recommended: vec![0],
            many: false,
        },
        Point {
            ask: "Where else the dots go".into(),
            options: vec![
                choice("Checkout", None),
                choice("Order history", None),
                choice("Emails", Some("Their templates are in another repository.")),
            ],
            recommended: vec![0, 1],
            many: true,
        },
        Point {
            ask: "The label when saving takes long".into(),
            options: vec![choice("Saving", None), choice("A spinner alone", None)],
            recommended: Vec::new(),
            many: false,
        },
    ];
    asked
}

/// Writes the screen as `<name>.png` into `$TASKET_APP_SNAPSHOTS`, when that is set.
fn keep(app: &App, name: &str) {
    if let Some(dir) = std::env::var_os("TASKET_APP_SNAPSHOTS") {
        let path = std::path::Path::new(&dir).join(name);
        let _ = std::fs::remove_file(path.with_extension("png"));
        screen(app)
            .snapshot(&app.theme(window::Id::unique()))
            .unwrap()
            .matches_image(path)
            .unwrap();
    }
}

fn open(app: &mut App, id: i64) {
    open_with(app, id, detail());
}

fn open_with(app: &mut App, id: i64, detail: TaskDetail) {
    let _ = app.update(Message::Open(id));
    let _ = app.update(Message::Task(task::Message::Detail(
        id,
        Ok(Box::new(detail)),
    )));
    let _ = app.update(Message::Task(task::Message::Image(id, 7, Ok(png()))));
}

/// Paul asked on #14 after the queue loaded: the events bring the task's new status and
/// the question.
fn paul_asks(app: &mut App) {
    asks(app, detail());
}

fn asks(app: &mut App, asked: TaskDetail) {
    for (id, change) in [
        Change::Task {
            task: Box::new(asked.task),
        },
        Change::Comment {
            comment: Box::new(asked.comments[0].clone()),
        },
    ]
    .into_iter()
    .enumerate()
    {
        let _ = app.update(Message::Stream(Signal::Item(StreamItem::Change(Event {
            id: id as i64 + 1,
            at: now(),
            change,
        }))));
    }
}

#[test]
fn lanes_lists_the_agents_in_its_rail_and_the_queue_by_who_it_is_for() {
    let app = loaded();
    let mut ui = screen(&app);
    for text in [
        "Needs you",
        "All tasks",
        "Paul",
        "asks you",
        "#12 Which currency on the cart page?",
        "Zoe",
        "paused",
        "Kira",
        "1 task to reassign",
        "shop-web pool",
        "Backlog",
        "Paul asks: Euro or the shop's own currency?",
        "Remove the ... in the button",
        "reassign",
        "Integrations",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the queue");
    }
    assert!(
        ui.find("Fix the footer links").is_err(),
        "closed tasks wait behind Closed"
    );
    drop(ui);
    keep(&app, "lanes-queue");
}

#[test]
fn a_lane_shows_its_own_tasks_and_what_to_do_with_its_agent() {
    let mut app = loaded();
    let mut ui = screen(&app);
    ui.click("Zoe").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(messages[..], [Message::Lane(Lane::Agent(2))]),
        "{messages:?}"
    );
    let _ = app.update(Message::Lane(Lane::Agent(1)));
    let mut ui = screen(&app);
    for text in [
        "Which currency on the cart page?",
        "Align the totals",
        "Pause Paul, rename it or change what it takes by itself.",
        "Pause",
        "Rename",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not in Paul's lane");
    }
    assert!(
        ui.find("Translate the error page").is_err(),
        "the pool's task is not Paul's"
    );
    drop(ui);
    keep(&app, "lanes-agent");

    // A session that ended is forgotten from its lane.
    let _ = app.update(Message::Lane(Lane::Agent(3)));
    let mut ui = screen(&app);
    ui.click("Forget").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(messages[..], [Message::Agents(agents::Message::Forget(3))]),
        "{messages:?}"
    );
}

#[test]
fn a_click_on_a_task_opens_it_beside_its_list() {
    let mut app = loaded();
    let mut ui = screen(&app);
    ui.click("Align the totals").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(matches!(messages[..], [Message::Open(15)]), "{messages:?}");
    paul_asks(&mut app);
    open(&mut app, 14);
    let mut ui = screen(&app);
    for text in [
        "Align the totals",
        "http://localhost:5173/cart",
        "#save",
        "src/cart/SaveButton.tsx:12:5",
        "SaveButton in CartPage",
        "#cancel",
        "Filed 20 min ago",
        "c1",
        "There are two Save buttons on that page. Which one?",
        "Mark done",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the window");
    }
    drop(ui);
    keep(&app, "lanes-task");

    // At the least width that shows both, the pane's buttons still read in one line.
    resize(&mut app, crate::lanes::BESIDE, 700.0);
    let mut ui = screen(&app);
    assert!(ui.find("Cancel task").is_ok());
    assert!(ui.find("Align the totals").is_ok());
    drop(ui);
    keep(&app, "lanes-task-tight");

    // The keys still move in the list, and the task beside it follows.
    let _ = app.update(Message::Key(Shortcut::Down));
    assert_eq!(app.selected(), Some(15));

    // Too narrow for both: the task takes the list's place, and leads back to it.
    resize(&mut app, 900.0, 700.0);
    let mut ui = screen(&app);
    assert!(ui.find("Align the totals").is_err());
    ui.click("Back to the list").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(matches!(messages[..], [Message::Back]), "{messages:?}");
    keep(&app, "lanes-task-narrow");
}

#[test]
fn answer_on_a_question_opens_its_task() {
    let app = loaded();
    let mut ui = screen(&app);
    ui.click("Answer").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(messages[..], [Message::Answer(12)]),
        "{messages:?}"
    );
}

#[test]
fn the_layouts_switch_and_keep_what_is_open() {
    let mut app = loaded();
    open(&mut app, 14);
    let mut ui = screen(&app);
    ui.click("Roll call").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(messages[..], [Message::Layout(Layout::RollCall)]),
        "{messages:?}"
    );
    let _ = app.update(Message::Key(Shortcut::Layout));
    let mut ui = screen(&app);
    assert!(ui.find("Back to the roll").is_ok());
    assert!(ui.find("src/cart/SaveButton.tsx:12:5").is_ok());
    drop(ui);
    keep(&app, "roll-task");
    let _ = app.update(Message::Back);
    let mut ui = screen(&app);
    assert!(ui.find("Nobody's yet").is_ok());
    ui.click("Lanes").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(messages[..], [Message::Layout(Layout::Lanes)]),
        "{messages:?}"
    );
}

#[test]
fn roll_call_shows_a_question_where_its_agent_stands_and_takes_the_answer_there() {
    let mut app = loaded_in_roll_call();
    let mut ui = screen(&app);
    for text in [
        "Paul asks",
        "Euro or the shop's own currency?",
        "Reassign",
        "Nobody's yet",
        "for anyone on shop-web",
        "Done since yesterday",
        "Paul, just now",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the roll");
    }
    drop(ui);
    keep(&app, "roll");

    let _ = app.update(Message::Reply(12, "Euro".into()));
    let mut ui = screen(&app);
    assert!(ui.find("Euro").is_ok(), "the answer stays in its field");
    ui.click("Answer").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(messages[..], [Message::SendReply(12)]),
        "{messages:?}"
    );
    let _ = app.update(Message::SendReply(12));
    let mut ui = screen(&app);
    assert!(ui.find("Euro").is_err(), "sent, the field is empty again");
}

#[test]
fn a_question_with_points_is_answered_in_a_form() {
    let form = |message| Message::Task(task::Message::Form(message));
    for (mut app, name) in [(loaded(), "lanes"), (loaded_in_roll_call(), "roll")] {
        asks(&mut app, detail_with_points());
        open_with(&mut app, 14, detail_with_points());
        let mut ui = screen(&app);
        for text in [
            "Three things before I touch the button.",
            "3 points to decide",
            "Take the recommended",
            "Which of the two Save buttons",
            "It is the one in your screenshot.",
            "Pick any number",
            "A spinner alone",
            "Pick in each point, or answer in words",
        ] {
            assert!(ui.find(text).is_ok(), "{text} is not in the form of {name}");
        }
        ui.click("The one in the toolbar").unwrap();
        let messages: Vec<Message> = ui.into_messages().collect();
        assert!(
            matches!(
                messages[..],
                [Message::Task(task::Message::Form(choices::Message::Pick(
                    0, 1
                )))]
            ),
            "{messages:?}"
        );
        let _ = app.update(form(choices::Message::Pick(0, 1)));
        // Points left open hold the answer back.
        assert!(screen(&app).find("2 points left").is_ok());
        let send = || Message::Task(task::Message::Send);
        assert_eq!(app.update(send()).units(), 0, "it went with points open");

        let _ = app.update(form(choices::Message::Recommended));
        let note = "Only while it takes over a second.";
        let _ = app.update(form(choices::Message::Note(2, note.into())));
        let mut ui = screen(&app);
        assert!(ui.find(note).is_ok());
        assert!(ui.find("Ctrl+Enter sends").is_ok());
        drop(ui);
        keep(&app, &format!("{name}-question-form"));
        assert_eq!(app.update(send()).units(), 1);
        assert_eq!(app.update(send()).units(), 0, "the picks went twice");

        // Answered, the question lists its points to read, under the answer's words.
        let mut answered = detail_with_points();
        answered.task.status = TaskStatus::Queued;
        let answer = Comment {
            id: 2,
            author: Author::User,
            body: "1. Which of the two Save buttons\n   a) The one in the form".into(),
            kind: CommentKind::Answer,
            points: Vec::new(),
            ..answered.comments[0].clone()
        };
        answered.comments.push(answer);
        let mut app = if name == "lanes" {
            loaded()
        } else {
            loaded_in_roll_call()
        };
        open_with(&mut app, 14, answered);
        let mut ui = screen(&app);
        assert!(ui.find("3 points to decide").is_err());
        assert!(ui.find("Where else the dots go").is_ok());
        drop(ui);
        keep(&app, &format!("{name}-question-answered"));
    }
}

#[test]
fn roll_call_sends_a_question_with_points_to_its_task() {
    let mut app = loaded_in_roll_call();
    let mut asked = detail_with_points().comments.remove(0);
    (asked.id, asked.task) = (10, 12);
    let _ = app.update(Message::Stream(Signal::Item(StreamItem::Change(Event {
        id: 1,
        at: now(),
        change: Change::Comment {
            comment: Box::new(asked),
        },
    }))));
    let mut ui = screen(&app);
    assert!(ui.find("Three things before I touch the button.").is_ok());
    assert!(
        ui.find("Your answer").is_err(),
        "points are not answered in a line"
    );
    ui.click("Answer 3 points").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(messages[..], [Message::Answer(12)]),
        "{messages:?}"
    );
    keep(&app, "roll-question-with-points");
}

/// The paste itself is not run here: it would read the clipboard of whoever runs the tests.
#[test]
fn ctrl_v_in_a_box_asks_what_the_clipboard_holds_beside_words() {
    use iced::keyboard::{self, Key, Modifiers, key::Physical};
    let ctrl_v = [
        keyboard::Event::ModifiersChanged(Modifiers::CTRL),
        keyboard::Event::KeyPressed {
            key: Key::Character("v".into()),
            modified_key: Key::Character("v".into()),
            physical_key: Physical::Code(keyboard::key::Code::KeyV),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::CTRL,
            text: None,
            repeat: false,
        },
    ];
    let app = loaded();
    let mut ui = screen(&app);
    ui.click(iced_test::selector::id(queue::QUICK_ADD)).unwrap();
    ui.simulate(ctrl_v.map(iced::Event::Keyboard));
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            &messages[..],
            [Message::Paste(attach::Slot::New, Pasted::Line(line))] if line.is_empty()
        ),
        "{messages:?}"
    );
}

#[test]
fn files_dragged_over_the_window_are_told_where_a_drop_puts_them() {
    let over = |app: &mut App| {
        let _ = app.update(Message::Hovered(true));
    };
    let mut app = loaded();
    over(&mut app);
    assert!(screen(&app).find("Drop to attach to the new task").is_ok());
    keep(&app, "lanes-files-dragged-over");
    // Leaving the window takes the note down.
    let _ = app.update(Message::Hovered(false));
    assert!(screen(&app).find("Drop to attach to the new task").is_err());

    open(&mut app, 14);
    over(&mut app);
    assert!(
        screen(&app)
            .find("Drop to attach to your reply on #14")
            .is_ok()
    );
    keep(&app, "lanes-files-dragged-over-a-task");
    // A task that goes while files are over the window takes the drop's place with it.
    let _ = app.update(Message::Back);
    assert!(screen(&app).find("Drop to attach to the new task").is_ok());
    open(&mut app, 14);
    // So does the drop, whatever becomes of the file.
    let _ = app.update(Message::Dropped("/nowhere/gone.png".into()));
    assert!(
        screen(&app)
            .find("Drop to attach to your reply on #14")
            .is_err()
    );

    let nowhere = "No box on this screen takes files";
    let mut settings = loaded();
    let _ = settings.update(Message::Show(Screen::Settings));
    over(&mut settings);
    assert!(screen(&settings).find(nowhere).is_ok());
    // Roll call's Done lists what is closed, without a box for a new task.
    let mut roll = loaded_in_roll_call();
    over(&mut roll);
    assert!(screen(&roll).find("Drop to attach to the new task").is_ok());
    keep(&roll, "roll-files-dragged-over");
    let show = queue::Message::Show(Show::Closed);
    let _ = roll.update(Message::Queue(show));
    over(&mut roll);
    assert!(screen(&roll).find(nowhere).is_ok());
}

fn connected(apps: &[(u64, &str)]) -> Message {
    let apps = apps
        .iter()
        .map(|&(id, name)| ConnectedApp {
            id,
            app: AppInfo {
                name: name.into(),
                pid: 4242 + id as u32,
                toolkit: "iced 0.14".into(),
                title: None,
            },
        })
        .collect();
    Message::Stream(Signal::Item(StreamItem::Apps(apps)))
}

/// What tasket-probe sends of Tasket's own new-task box: the shared sample.
fn app_capture() -> AppCapture {
    serde_json::from_str(include_str!("../../tasket-probe/src/capture-sample.json")).unwrap()
}

fn picked_in_app() -> Message {
    let shot = Attachment {
        id: 31,
        task: None,
        comment: None,
        name: Some("widget.png".into()),
        mime: "image/png".into(),
        size: 2048,
        width: Some(1027),
        height: Some(97),
        created_at: 1,
    };
    let pick = AppPick {
        capture: app_capture(),
        attachments: vec![shot],
    };
    Message::Stream(Signal::Item(StreamItem::Picked(Box::new(pick))))
}

const CHIP: &str = r#"tasket-app: container "new-task", reads New task: what should change?"#;

#[test]
fn pick_element_is_offered_beside_the_paperclip_while_an_app_waits() {
    let pick = || iced_test::selector::id(apps::PICK);
    let mut app = loaded();
    assert!(screen(&app).find(pick()).is_err());

    let _ = app.update(connected(&[(3, "bakkit")]));
    let mut ui = screen(&app);
    ui.click(pick()).unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(messages[..], [Message::Act(Action::PickIn(3))]),
        "{messages:?}"
    );
    keep(&app, "lanes-pick-element");

    // Several are listed by name to choose from.
    let _ = app.update(connected(&[(3, "bakkit"), (4, "tasket-app")]));
    assert!(screen(&app).find(pick()).is_ok());
    keep(&app, "lanes-pick-in-several");
    let mut roll = loaded_in_roll_call();
    let _ = roll.update(connected(&[(3, "bakkit")]));
    assert!(screen(&roll).find(pick()).is_ok());
    keep(&roll, "roll-pick-element");

    // Without a server, no app waits for one either.
    let lost = Signal::Lost("the Tasket server ended the event stream".into());
    let _ = app.update(Message::Stream(lost));
    assert!(screen(&app).find(pick()).is_err());
}

#[test]
fn a_pick_fills_the_new_tasks_box_with_the_widget_and_its_screenshot() {
    let mut app = loaded();
    open(&mut app, 14);
    let _ = app.update(picked_in_app());
    let mut ui = screen(&app);
    assert!(ui.find(CHIP).is_ok());
    assert!(ui.find("widget.png · 2 KiB").is_ok());
    // The queue is in view with the box, rather than the task that was open.
    assert!(ui.find("c1").is_err());
    drop(ui);
    keep(&app, "lanes-picked");

    // The pick can be taken off, and its screenshot stays to be taken off by itself.
    let mut ui = screen(&app);
    ui.click(iced_test::selector::id(queue::QUICK_ADD)).unwrap();
    drop(ui);
    let _ = app.update(Message::Queue(queue::Message::Unpick));
    let mut ui = screen(&app);
    assert!(ui.find(CHIP).is_err());
    assert!(ui.find("widget.png · 2 KiB").is_ok());

    // Done, Roll call's list of closed tasks, has no box: the pick brings the one that has.
    let mut roll = loaded_in_roll_call();
    let _ = roll.update(Message::Queue(queue::Message::Show(Show::Closed)));
    let _ = roll.update(picked_in_app());
    assert!(screen(&roll).find(CHIP).is_ok());
    keep(&roll, "roll-picked");
}

#[test]
fn a_task_filed_from_a_pick_shows_the_app_and_where_the_widget_is() {
    let mut app = loaded();
    let mut filed = detail();
    filed.task.context = Some(Context::App(Box::new(app_capture())));
    open_with(&mut app, 14, filed);
    let mut ui = screen(&app);
    for text in [
        "tasket-app, iced 0.14: Tasket",
        r#"container "new-task""#,
        "New task: what should change?",
        "quick-add",
        r#"container "header" (New task: what should change?) in container (Tasket)"#,
        "963x32 at 257,14 in a 1240x800 window",
        "crates/tasket-app/src/queue.rs:512:9",
        "crates/tasket-app/src/view.rs:88:13",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the window");
    }
    drop(ui);
    keep(&app, "lanes-task-from-an-app");
}

#[test]
fn roll_call_lists_what_is_done_and_the_agents() {
    let mut app = loaded_in_roll_call();
    let mut ui = screen(&app);
    ui.click("Done").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    for message in messages {
        let _ = app.update(message);
    }
    let mut ui = screen(&app);
    assert!(ui.find("Pointed them at the new routes").is_ok());
    assert!(ui.find("Nobody's yet").is_err());
    drop(ui);
    keep(&app, "roll-done");

    let _ = app.update(Message::Show(Screen::Agents));
    let mut ui = screen(&app);
    assert!(ui.find("Paul").is_ok());
    assert!(ui.find("Resume").is_ok(), "Zoe is paused");
    assert!(ui.find("Show the ended session").is_ok());
    assert!(ui.find("Kira").is_err());
    ui.click("Show the ended session").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Agents(agents::Message::ToggleEnded)]
        ),
        "{messages:?}"
    );
    keep(&app, "roll-agents");
}

#[test]
fn both_layouts_draw_in_the_dark() {
    for (layout, name) in [
        (Layout::Lanes, "lanes-dark"),
        (Layout::RollCall, "roll-dark"),
    ] {
        let mut app = loaded();
        let _ = app.update(Message::Layout(layout));
        let _ = app.update(Message::Mode(iced::theme::Mode::Dark));
        paul_asks(&mut app);
        if layout == Layout::Lanes {
            open(&mut app, 14);
        }
        let mut ui = screen(&app);
        assert!(ui.find("Tasket").is_ok());
        drop(ui);
        keep(&app, name);
    }
}

fn not_set_up() -> CheckSummary {
    CheckSummary {
        version: "0.1.0".into(),
        claude_code: ClientSummary {
            present: true,
            set_up: false,
            outdated: false,
            lines: vec![
                "tasket: /home/user/.local/bin/tasket".into(),
                "claude: /home/user/.local/bin/claude".into(),
                "~/.claude:".into(),
                "  marketplace: not added".into(),
                "  plugin: not installed".into(),
            ],
            lacks_read_rule: false,
        },
        codex: ClientSummary::default(),
    }
}

fn integrations(message: integrations::Message) -> Message {
    Message::Integrations(message)
}

fn service_set_up() -> ServiceSummary {
    ServiceSummary {
        set_up: true,
        outdated: false,
        lines: vec![
            "Unit: /home/user/.config/systemd/user/com.hawwwran.tasket.service".into(),
            "Starts at login: yes".into(),
            "Server: run by the service, pid 4242".into(),
        ],
        state: Some(ServiceState::Active),
        blocked: None,
    }
}

/// Boot checked the service in the first run and both clients in the second. The third, of
/// the extension, is left out: its section then shows nothing to set up.
fn checked(app: &mut App, service: ServiceSummary, clients: CheckSummary) {
    let _ = app.update(integrations(integrations::Message::Checked(
        Part::Service,
        1,
        Ok(service.into()),
    )));
    for (part, client) in [
        (Part::ClaudeCode, clients.claude_code),
        (Part::Codex, clients.codex),
    ] {
        let _ = app.update(integrations(integrations::Message::Checked(
            part,
            2,
            Ok(client.into()),
        )));
    }
}

#[test]
fn a_banner_offers_to_set_up_what_is_not() {
    let mut app = loaded();
    let mut stopped = service_set_up();
    stopped.set_up = false;
    stopped.state = Some(ServiceState::NotInstalled);
    checked(&mut app, stopped, not_set_up());
    let mut ui = screen(&app);
    assert!(
        ui.find("The background server service is not set up yet.")
            .is_ok()
    );
    assert!(ui.find("Tasket is not set up for Claude Code yet.").is_ok());
    keep(&app, "banner");

    let mut app = loaded();
    checked(&mut app, service_set_up(), not_set_up());
    let mut ui = screen(&app);
    assert!(
        ui.find("The background server service is not set up yet.")
            .is_err()
    );
    ui.click("Set up").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::SetUp(
                Part::ClaudeCode
            ))]
        ),
        "{messages:?}"
    );
}

#[test]
fn a_band_closed_in_the_banner_stays_on_the_integrations_view() {
    let mut app = loaded();
    checked(&mut app, service_set_up(), not_set_up());
    let mut ui = screen(&app);
    ui.click("\u{e005}").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::Hide(
                Part::ClaudeCode
            ))]
        ),
        "{messages:?}"
    );
    let _ = app.update(integrations(integrations::Message::Hide(Part::ClaudeCode)));
    let mut ui = screen(&app);
    assert!(
        ui.find("Tasket is not set up for Claude Code yet.")
            .is_err()
    );
    assert!(
        ui.find("Hidden. You can still find it in Integrations.")
            .is_ok()
    );
    assert!(ui.find("Needs setup").is_ok(), "the rail still says so");
    keep(&app, "banner-hidden");
    drop(ui);

    // Boot's three checks took the first runs, so the toast is the fourth.
    let _ = app.update(integrations(integrations::Message::ToastGone(4)));
    let mut ui = screen(&app);
    assert!(
        ui.find("Hidden. You can still find it in Integrations.")
            .is_err()
    );
    drop(ui);
    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = screen(&app);
    assert!(ui.find("Tasket is not set up for Claude Code yet.").is_ok());
    drop(ui);

    // Coming to the view checked again, in the fifth to seventh runs: the clients' run
    // finds it set up. A check after that, the eighth to tenth, finds it not set up any
    // more, and the band is back.
    let claude_code = |app: &mut App, run, set_up| {
        let mut clients = not_set_up();
        clients.claude_code.set_up = set_up;
        let _ = app.update(integrations(integrations::Message::Checked(
            Part::ClaudeCode,
            run,
            Ok(clients.claude_code.into()),
        )));
    };
    claude_code(&mut app, 6, true);
    let _ = app.update(Message::Show(Screen::Queue));
    let mut ui = screen(&app);
    assert!(
        ui.find("Tasket is not set up for Claude Code yet.")
            .is_err()
    );
    drop(ui);
    let _ = app.update(integrations(integrations::Message::Check));
    claude_code(&mut app, 9, false);
    let mut ui = screen(&app);
    assert!(ui.find("Tasket is not set up for Claude Code yet.").is_ok());
}

#[test]
fn claude_code_that_asks_before_reading_attachments_is_offered_the_rule() {
    let mut app = loaded();
    let mut clients = not_set_up();
    clients.claude_code.set_up = true;
    clients.claude_code.lacks_read_rule = true;
    checked(&mut app, service_set_up(), clients);
    let mut ui = screen(&app);
    assert!(
        ui.find("Allow reading").is_err(),
        "Tasket is set up without the rule: the banner has no band for it"
    );
    drop(ui);
    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = screen(&app);
    for text in [
        "asks to read",
        "Tasket is set up for Claude Code. Claude Code still asks before an agent reads an \
         attachment.",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the view");
    }
    keep(&app, "integrations-read-rule-offer");
    ui.click("Allow reading").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::SetUp(
                Part::ClaudeCode
            ))]
        ),
        "{messages:?}"
    );

    // The install went through, but could not write the rule: it warns, and the user
    // can have it tried again.
    let _ = app.update(integrations(integrations::Message::Applied(
        Part::ClaudeCode,
        Ok(integrations::Said {
            last: "Nothing changed.".into(),
            warnings: vec![
                "the rule for reading attachments was not added, so Claude Code asks before \
                 it reads one: /home/user/.claude/settings.json: Permission denied (os error \
                 13)"
                .into(),
                "install again to try once more".into(),
            ],
        }),
    )));
    let mut ui = screen(&app);
    for text in [
        "The rule for reading attachments was not added, so Claude Code asks before it reads \
         one: /home/user/.claude/settings.json: Permission denied (os error 13).",
        "Install again to try once more.",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the view");
    }
    keep(&app, "integrations-read-rule-warning");
    ui.click("Try again").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::SetUp(
                Part::ClaudeCode
            ))]
        ),
        "{messages:?}"
    );
}

#[test]
fn codex_is_offered_from_the_same_check_as_claude_code() {
    let mut app = loaded();
    let mut clients = not_set_up();
    clients.codex = ClientSummary {
        present: true,
        set_up: false,
        outdated: false,
        lines: vec![
            "tasket: /home/user/.local/bin/tasket".into(),
            "codex: /usr/bin/codex".into(),
            "~/.codex/config.toml:".into(),
            "  MCP server tasket: not added".into(),
        ],
        lacks_read_rule: false,
    };
    checked(&mut app, service_set_up(), clients);
    let mut ui = screen(&app);
    assert!(ui.find("Tasket is not set up for Codex yet.").is_ok());
    drop(ui);
    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = screen(&app);
    assert!(
        ui.find("  MCP server tasket: not added").is_err(),
        "what the check printed waits behind Details"
    );
    drop(ui);
    let _ = app.update(integrations(integrations::Message::Details(Part::Codex)));
    let mut ui = screen(&app);
    assert!(ui.find("  MCP server tasket: not added").is_ok());
    keep(&app, "integrations-codex");
}

fn service_elsewhere() -> ServiceSummary {
    ServiceSummary {
        set_up: false,
        state: Some(ServiceState::Elsewhere {
            tasket: "~/.local/share/tasket/bin/tasket".into(),
            data: "~/.local/share/tasket".into(),
            other_data: false,
            active: true,
        }),
        ..service_set_up()
    }
}

#[test]
fn a_service_of_another_install_is_not_taken_over_in_passing() {
    let mut app = loaded();
    checked(&mut app, service_elsewhere(), not_set_up());
    let mut ui = screen(&app);
    assert!(
        ui.find("The background server service belongs to another install of Tasket.")
            .is_ok()
    );
    // The banner's one Set up is Claude Code's: the service's leads to the view instead.
    ui.click("Details").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(messages[..], [Message::Show(Screen::Integrations)]),
        "{messages:?}"
    );
    keep(&app, "banner-service-elsewhere");

    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = screen(&app);
    for text in [
        "another install",
        "active",
        "Using this install turns the service over to it.",
        "Use this install",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the view");
    }
    assert!(
        ui.find("Starts at login: yes").is_err(),
        "what the check printed waits behind Details"
    );
    ui.click("Details").unwrap();
    for message in ui.into_messages().collect::<Vec<_>>() {
        let _ = app.update(message);
    }
    let mut ui = screen(&app);
    assert!(ui.find("Starts at login: yes").is_ok());
    assert!(ui.find("Hide details").is_ok());
    keep(&app, "integrations-service-elsewhere");
}

#[test]
fn a_tasket_that_cannot_install_the_service_offers_no_button() {
    let mut app = loaded();
    let mut blocked = service_elsewhere();
    blocked.blocked = Some(
        "/home/user/git/tasket/target/release/tasket does not last (it is in a cargo target \
         dir or an AppImage mount), and no tasket is on PATH; install tasket first"
            .into(),
    );
    let mut set_up = not_set_up();
    set_up.claude_code.set_up = true;
    checked(&mut app, blocked, set_up);
    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = screen(&app);
    assert!(ui.find("Use this install").is_err());
    assert!(
        ui.find("Using this install turns the service over to it.")
            .is_err(),
        "nothing to warn of without the button"
    );
    keep(&app, "integrations-service-blocked");
}

#[test]
fn after_an_update_the_server_restarts_once_and_the_plugin_waits_for_the_user() {
    let mut app = loaded();
    let outdated_service = || ServiceSummary {
        set_up: false,
        outdated: true,
        state: Some(ServiceState::Outdated {
            version: "0.1.0".into(),
        }),
        ..service_set_up()
    };
    let mut older_plugin = not_set_up();
    older_plugin.claude_code.outdated = true;
    checked(&mut app, outdated_service(), older_plugin);
    let mut ui = screen(&app);
    assert!(
        ui.find("The server runs another version of Tasket than this app.")
            .is_err(),
        "the app restarts it without asking"
    );
    assert!(
        ui.find("Claude Code has Tasket's plugin of another version than this app.")
            .is_ok()
    );
    ui.click("Update").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::SetUp(
                Part::ClaudeCode
            ))]
        ),
        "{messages:?}"
    );

    // The restart failed, and the check after it, the fourth run, finds the same: the
    // banner offers it now, and the app does not try again by itself.
    let _ = app.update(integrations(integrations::Message::Applied(
        Part::Service,
        Err("the service did not start the server".into()),
    )));
    let mut still = outdated_service();
    still.state = Some(ServiceState::Outdated {
        version: "0.0.9".into(),
    });
    let _ = app.update(integrations(integrations::Message::Checked(
        Part::Service,
        4,
        Ok(still.into()),
    )));
    let mut ui = screen(&app);
    assert!(
        ui.find("The server runs another version of Tasket than this app.")
            .is_ok()
    );
    drop(ui);
    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = screen(&app);
    for text in [
        "other version",
        "The service did not start the server.",
        "Try again",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the view");
    }
    let version = env!("CARGO_PKG_VERSION");
    let says = format!("The service runs the server of Tasket 0.0.9, and this app is {version}.");
    assert!(ui.find(says.as_str()).is_ok(), "{says} is not on the view");
}

/// Chrome on this computer, told to install the extension or not, and Brave not found.
fn browsers(app: &mut App, run: integrations::Run, set_up: bool, profiles: &[&str]) {
    let file = "File: /usr/share/google-chrome/extensions/fkhengkdpbohahkncljcfggaegpphmbe.json";
    let chrome = BrowserSummary {
        id: "chrome".into(),
        present: true,
        set_up,
        profiles: profiles.iter().map(|&profile| profile.into()).collect(),
        lines: vec![
            "Chrome: /opt/google/chrome/chrome".into(),
            if set_up {
                file.into()
            } else {
                format!("{file}, not written")
            },
        ],
    };
    let brave = BrowserSummary {
        id: "brave".into(),
        present: false,
        set_up: false,
        profiles: Vec::new(),
        lines: vec!["Brave: not found".into()],
    };
    for (part, browser) in [(Part::Chrome, chrome), (Part::Brave, brave)] {
        let _ = app.update(integrations(integrations::Message::Checked(
            part,
            run,
            Ok(browser.into()),
        )));
    }
}

#[test]
fn chrome_is_set_up_then_the_extension_paired_with_a_code() {
    let mut app = loaded();
    let mut clients = not_set_up();
    clients.claude_code.set_up = true;
    checked(&mut app, service_set_up(), clients);
    browsers(&mut app, 3, false, &[]);
    let mut ui = screen(&app);
    assert!(
        ui.find("Set up").is_err(),
        "the extension is offered on the Integrations view only, not in the banner"
    );
    drop(ui);
    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = screen(&app);
    assert!(
        ui.find("Chrome has not been told to install Tasket's extension.")
            .is_ok()
    );
    ui.click("Set up").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::SetUp(
                Part::Chrome
            ))]
        ),
        "{messages:?}"
    );

    let mut app = loaded();
    checked(&mut app, service_set_up(), not_set_up());
    browsers(&mut app, 3, true, &[]);
    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = screen(&app);
    assert!(ui.find("Chrome extension").is_ok());
    assert!(
        ui.find(
            "Chrome installs the extension at its next start, in every profile, and keeps it \
             up to date. Only its default user data dir is checked."
        )
        .is_ok()
    );
    ui.click("Pair").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::Pair)]
        ),
        "{messages:?}"
    );
    let code = |code: &str| {
        Ok(PairCode {
            code: code.into(),
            port: 7787,
            expires_in: 300,
        })
    };
    // Pair, clicked twice: the server keeps only the second code, the eighth run's, after
    // boot's three checks and the screen's three.
    let _ = app.update(integrations(integrations::Message::Pair));
    let _ = app.update(integrations(integrations::Message::Pair));
    let _ = app.update(integrations(integrations::Message::Paired(
        8,
        code("1234-5678"),
    )));
    let _ = app.update(integrations(integrations::Message::Paired(
        7,
        code("1111-1111"),
    )));
    let mut ui = screen(&app);
    assert!(
        ui.find("In the Tasket extension's options, enter port 7787 and this code:")
            .is_ok()
    );
    assert!(
        ui.find(
            "Click the code to copy it. The options open when the extension is installed; \
             later, right-click Tasket's icon and choose Options. Each profile pairs with its \
             own code: Pair gives a new one, which works once, within 5 minutes."
        )
        .is_ok()
    );
    keep(&app, "pairing");
    ui.click("1234-5678").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::CopyCode)]
        ),
        "{messages:?}"
    );
    let _ = app.update(integrations(integrations::Message::CopyCode));
    let mut ui = screen(&app);
    assert!(ui.find("Code copied to the clipboard.").is_ok());
    drop(ui);
    // The toast's timer is the ninth run, after the two codes asked for.
    let _ = app.update(integrations(integrations::Message::ToastGone(9)));
    let mut ui = screen(&app);
    assert!(ui.find("Code copied to the clipboard.").is_err());
    assert!(ui.find("1234-5678").is_ok(), "the code stays up");
}

#[test]
fn what_is_not_on_this_computer_is_listed_last_and_looked_for_again() {
    let mut app = loaded();
    let mut clients = not_set_up();
    clients.claude_code.set_up = true;
    checked(&mut app, service_set_up(), clients);
    let _ = app.update(Message::Show(Screen::Integrations));
    // Coming to the screen checks every part again: the fifth and the sixth run.
    let _ = app.update(integrations(integrations::Message::Checked(
        Part::Codex,
        5,
        Ok(ClientSummary::default().into()),
    )));
    browsers(&mut app, 6, true, &["Default", "Profile 1"]);
    let mut ui = screen(&app);
    for text in [
        "Chrome has the extension in the profiles Default, Profile 1, and keeps it up to date.",
        "Not on this computer",
        "Codex was not found on this computer.",
        "Brave was not found on this computer.",
        "Firefox extension",
        "not available yet",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the view");
    }
    keep(&app, "integrations-lacking");
    ui.click("Look again").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::Look(
                Part::Codex
            ))]
        ),
        "{messages:?}"
    );
}

#[test]
fn the_paired_extensions_are_listed_and_a_new_one_takes_the_code_down() {
    let mut app = loaded();
    checked(&mut app, service_set_up(), not_set_up());
    let _ = app.update(Message::Show(Screen::Integrations));
    let paired = |paired| integrations(integrations::Message::Pairings(paired));
    let _ = app.update(paired(Ok(Vec::new())));
    let mut ui = screen(&app);
    assert!(
        ui.find("Pair browser extension").is_ok(),
        "an extension loaded unpacked pairs with no browser told to install it"
    );
    drop(ui);
    // The screen's check of the browsers, the sixth run.
    browsers(&mut app, 6, true, &[]);
    let mut ui = screen(&app);
    assert!(ui.find("Pair browser extension").is_ok());
    assert!(ui.find("No extension is paired yet.").is_ok());
    assert!(
        ui.find("Pair the extension with this computer's Tasket:")
            .is_ok()
    );
    drop(ui);

    let unpacked = Pairing {
        id: 1,
        origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop".into(),
        paired_at: now() - 3 * 3_600_000,
    };
    // The seventh run, after boot's three checks and the screen's three.
    let _ = app.update(integrations(integrations::Message::Pair));
    let _ = app.update(integrations(integrations::Message::Paired(
        7,
        Ok(PairCode {
            code: "1234-5678".into(),
            port: 7787,
            expires_in: 120,
        }),
    )));
    let _ = app.update(paired(Ok(vec![unpacked.clone()])));
    let mut ui = screen(&app);
    assert!(
        ui.find("1234-5678").is_ok(),
        "a pairing from before the code leaves it up"
    );
    assert!(
        ui.find(
            "Paired 3 h ago: another build, chrome-extension://abcdefghijklmnopabcdefghijklmnop"
        )
        .is_ok()
    );
    assert!(ui.find("Pair another profile or browser:").is_ok());
    drop(ui);

    let released = Pairing {
        id: 2,
        origin: format!("chrome-extension://{EXTENSION_ID}"),
        paired_at: now(),
    };
    let _ = app.update(paired(Ok(vec![unpacked, released])));
    let mut ui = screen(&app);
    assert!(
        ui.find("Paired just now: the extension the browsers install")
            .is_ok()
    );
    assert!(ui.find("1234-5678").is_err(), "the code works once");
    keep(&app, "paired");
    drop(ui);

    let _ = app.update(paired(Err("no Tasket server answers".into())));
    let mut ui = screen(&app);
    assert!(
        ui.find("Which extensions are paired is not known: No Tasket server answers.")
            .is_ok()
    );
}

#[test]
fn setting_up_shows_the_changes_before_making_them() {
    let mut app = loaded();
    checked(&mut app, service_set_up(), not_set_up());
    // The dry run is the fourth run; coming to the screen checks every part again.
    let _ = app.update(integrations(integrations::Message::SetUp(Part::ClaudeCode)));
    let _ = app.update(Message::Show(Screen::Integrations));
    let plan = PlanSummary {
        changes: vec![
            "write the plugin files to ~/.local/share/tasket/integrations/claude-code".into(),
            "~/.claude: claude plugin install tasket@tasket".into(),
        ],
        skipped: vec![SkippedSummary {
            text: "~/.claude/settings.json: rule for reading attachments left alone".into(),
            blocking: false,
        }],
        shortfall: None,
    };
    let _ = app.update(integrations(integrations::Message::Planned(
        Part::ClaudeCode,
        4,
        Ok(plan),
    )));
    let mut ui = screen(&app);
    for text in [
        "Background server service",
        "active",
        "Tasket's server starts when you log in, and it is running.",
        "not set up",
        "Tasket is not set up for Claude Code yet.",
        "Changes:",
        "2. ~/.claude: claude plugin install tasket@tasket",
        "- ~/.claude/settings.json: rule for reading attachments left alone",
    ] {
        assert!(
            ui.find(text).is_ok(),
            "{text} is not on the integrations view"
        );
    }
    // The section offers no Set up while its changes are shown, so one would be the banner's.
    assert!(
        ui.find("Set up").is_err(),
        "the banner leads here and is not shown here"
    );
    keep(&app, "integrations");
    ui.click("Apply").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::Apply(
                Part::ClaudeCode
            ))]
        ),
        "{messages:?}"
    );
}

#[test]
fn removing_tasket_shows_the_changes_then_only_a_way_out() {
    let mut app = loaded();
    checked(&mut app, service_set_up(), not_set_up());
    // The dry run is the fourth run, before the screen's own checks.
    let _ = app.update(integrations(integrations::Message::Remove));
    let _ = app.update(Message::Show(Screen::Integrations));
    let plan = PlanSummary {
        changes: vec![
            "~/.claude: uninstall the plugin".into(),
            "stop the server a client started, pid 4242".into(),
        ],
        skipped: vec![SkippedSummary {
            text: "~/.local/share/tasket stays, with every task, comment and attachment".into(),
            blocking: false,
        }],
        shortfall: None,
    };
    let _ = app.update(integrations(integrations::Message::RemovalPlanned(
        4,
        Ok(plan),
    )));
    // Tall enough for the removal under every section, without scrolling.
    resize(&mut app, 1240.0, 1700.0);
    let mut ui = screen(&app);
    for text in [
        "Remove Tasket from this computer",
        "2. stop the server a client started, pid 4242",
        "- ~/.local/share/tasket stays, with every task, comment and attachment",
        "Also delete every task, comment and attachment",
    ] {
        assert!(
            ui.find(text).is_ok(),
            "{text} is not on the integrations view"
        );
    }
    keep(&app, "removal");
    ui.click("Remove").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Integrations(integrations::Message::ApplyRemoval)]
        ),
        "{messages:?}"
    );

    let _ = app.update(integrations(integrations::Message::ApplyRemoval));
    let _ = app.update(integrations(integrations::Message::Removed(Ok(
        "Done. Restart the Claude Code sessions that are open.".into(),
    ))));
    let mut ui = screen(&app);
    assert!(ui.find("Tasket is removed from this computer").is_ok());
    assert!(
        ui.find("All tasks").is_err(),
        "nothing else is left to show"
    );
    keep(&app, "removed");
    ui.click("Quit").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(matches!(messages[..], [Message::Quit]), "{messages:?}");
}

#[test]
fn a_late_detail_of_another_task_is_dropped() {
    let mut app = loaded();
    let _ = app.update(Message::Open(14));
    let _ = app.update(Message::Back);
    let _ = app.update(Message::Open(12));
    let _ = app.update(Message::Task(task::Message::Detail(
        14,
        Ok(Box::new(detail())),
    )));
    let mut ui = screen(&app);
    assert!(ui.find("Loading...").is_ok(), "#12 still loads");
    assert!(ui.find("src/cart/SaveButton.tsx:12:5").is_err());
}

#[test]
fn a_comment_that_comes_in_while_the_task_loads_is_kept() {
    let mut app = loaded();
    let _ = app.update(Message::Open(14));
    let answer = Comment {
        points: Vec::new(),
        id: 2,
        task: 14,
        author: Author::User,
        body: "The one in the footer".into(),
        kind: CommentKind::Answer,
        created_at: now(),
        reply_to: None,
        anchor: None,
        done: false,
        attachments: Vec::new(),
    };
    let _ = app.update(Message::Stream(Signal::Item(StreamItem::Change(Event {
        id: 1,
        at: now(),
        change: Change::Comment {
            comment: Box::new(answer),
        },
    }))));
    let _ = app.update(Message::Task(task::Message::Detail(
        14,
        Ok(Box::new(detail())),
    )));
    let mut ui = screen(&app);
    assert!(
        ui.find("There are two Save buttons on that page. Which one?")
            .is_ok()
    );
    assert!(ui.find("The one in the footer").is_ok());
}

#[test]
fn a_comment_shows_its_id_and_a_reply_names_the_one_it_answers() {
    let mut app = loaded();
    let mut unseen = detail();
    unseen.task.new_comments = 1;
    open_with(&mut app, 14, unseen);
    let mut ui = screen(&app);
    for text in ["c1", "new", "Reply"] {
        assert!(ui.find(text).is_ok(), "{text} is not on the window");
    }
    ui.click("Reply").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Task(task::Message::ReplyTo(Some(1)))]
        ),
        "{messages:?}"
    );
    let _ = app.update(Message::Task(task::Message::ReplyTo(Some(1))));
    let mut ui = screen(&app);
    assert!(ui.find("Replying to c1").is_ok());
    drop(ui);
    keep(&app, "lanes-task-reply");

    // Seen once, a comment is not new the next time the task opens.
    open(&mut app, 14);
    assert!(screen(&app).find("new").is_err());
}

#[test]
fn a_question_of_its_own_is_dismissed_not_done() {
    let mut app = loaded();
    let mut asked = detail();
    asked.task.kind = tasket_types::TaskKind::Question;
    asked.task.status = TaskStatus::Blocked;
    asked.task.created_by = tasket_types::Author::Agent {
        id: asked.task.assignee,
        name: "Paul".into(),
    };
    asked.task.body = "May I update the lock file while I am at it?".into();
    asked.comments.clear();
    let _ = app.update(Message::Stream(Signal::Item(StreamItem::Change(Event {
        id: 1,
        at: now(),
        change: Change::Task {
            task: Box::new(asked.task.clone()),
        },
    }))));
    // It waits with the question on a task, each in a row of its own.
    let mut ui = screen(&app);
    assert!(
        ui.find("Paul asks: Euro or the shop's own currency?")
            .is_ok()
    );
    assert!(
        ui.find("Paul asks: May I update the lock file while I am at it?")
            .is_ok()
    );
    keep(&app, "lanes-questions");
    drop(ui);
    open_with(&mut app, 14, asked);
    let mut ui = screen(&app);
    assert!(ui.find("Dismiss").is_ok());
    assert!(ui.find("Mark done").is_err());
    assert!(ui.find("Cancel task").is_err());
}

#[test]
fn a_task_reopened_by_a_comment_keeps_the_earlier_result_and_shows_where_it_was_reopened() {
    let mut app = loaded();
    let mut task = detail().task;
    task.status = TaskStatus::Done;
    task.result = Some("Took the dots out".into());
    task.finished_at = Some(now() - 60_000);
    // The pane draws the task and the comments the events keep up to date.
    let changed = |app: &mut App, id: i64, change: Change| {
        let event = Event {
            id,
            at: now(),
            change,
        };
        let _ = app.update(Message::Stream(Signal::Item(StreamItem::Change(event))));
    };
    let of = |task: &Task| Change::Task {
        task: Box::new(task.clone()),
    };
    changed(&mut app, 1, of(&task));
    open(&mut app, 14);
    let mut ui = screen(&app);
    assert!(ui.find("Result").is_ok());
    assert!(ui.find("Earlier result").is_err());
    assert!(ui.find("Reopened by your comment").is_err());
    drop(ui);

    task.status = TaskStatus::Queued;
    changed(&mut app, 2, of(&task));
    let comment = Comment {
        points: Vec::new(),
        id: 2,
        task: 14,
        author: Author::User,
        body: "Put one dot back.".into(),
        kind: CommentKind::Note,
        created_at: now(),
        reply_to: None,
        anchor: None,
        done: false,
        attachments: Vec::new(),
    };
    changed(
        &mut app,
        3,
        Change::Comment {
            comment: Box::new(comment),
        },
    );
    let mut ui = screen(&app);
    for text in [
        "reopened",
        "Earlier result",
        "Took the dots out",
        "Reopened by your comment",
        "Put one dot back.",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the view");
    }
    drop(ui);
    keep(&app, "lanes-task-reopened");
}

#[test]
fn a_summary_filed_with_the_completion_is_its_agents_message_with_what_is_attached() {
    let mut app = loaded();
    let mut task = detail().task;
    task.status = TaskStatus::Done;
    task.result = Some("Took the dots out".into());
    task.finished_at = Some(now());
    let changed = |app: &mut App, id: i64, change: Change| {
        let event = Event {
            id,
            at: now(),
            change,
        };
        let _ = app.update(Message::Stream(Signal::Item(StreamItem::Change(event))));
    };
    open(&mut app, 14);
    let summary = Comment {
        points: Vec::new(),
        id: 2,
        task: 14,
        author: Author::Agent {
            id: Some(1),
            name: "Paul".into(),
        },
        body: "Took the dots out".into(),
        kind: CommentKind::Note,
        created_at: now(),
        reply_to: None,
        anchor: None,
        done: true,
        attachments: vec![Attachment {
            id: 9,
            task: Some(14),
            comment: Some(2),
            name: Some("after.png".into()),
            mime: "image/png".into(),
            size: 2048,
            created_at: now(),
            width: None,
            height: None,
        }],
    };
    changed(
        &mut app,
        1,
        Change::Comment {
            comment: Box::new(summary),
        },
    );
    changed(
        &mut app,
        2,
        Change::Task {
            task: Box::new(task),
        },
    );
    // The picture is drawn in the chat once its bytes are there, and is no line of text.
    assert!(screen(&app).find("Loading the picture...").is_ok());
    let _ = app.update(Message::Task(task::Message::Image(14, 9, Ok(png()))));
    let mut ui = screen(&app);
    for text in ["Done", "Took the dots out"] {
        assert!(ui.find(text).is_ok(), "{text} is not on the view");
    }
    for text in ["Loading the picture...", "after.png · 2 KiB"] {
        assert!(ui.find(text).is_err(), "{text} is on the view");
    }
    // The summary stands once, as the message: not as the task's result under nobody's name.
    assert!(ui.find("Result").is_err());
    drop(ui);
    keep(&app, "lanes-task-done-with-summary");
    // A picture whose bytes do not come is a line like any file, to open or to save.
    let unread = task::Message::Image(14, 9, Err("gone".into()));
    let _ = app.update(Message::Task(unread));
    assert!(screen(&app).find("after.png · 2 KiB").is_ok());
}

#[test]
fn a_task_with_files_offers_its_folder() {
    // The folder of `Tasket-Icons.ttf`.
    const FOLDER: &str = "\u{E007}";
    let bare = || TaskDetail {
        attachments: Vec::new(),
        ..detail()
    };

    let mut app = loaded();
    open(&mut app, 14);
    assert!(
        screen(&app).find(FOLDER).is_ok(),
        "the task has a screenshot"
    );
    keep(&app, "lanes-task-with-folder");

    open_with(&mut app, 14, bare());
    assert!(screen(&app).find(FOLDER).is_err(), "nothing is attached");

    // A comment's file lies in the task's folder too.
    let mut commented = bare();
    commented.comments[0].attachments = vec![Attachment {
        id: 9,
        task: Some(14),
        comment: Some(1),
        name: Some("build.log".into()),
        mime: "text/plain".into(),
        size: 2048,
        created_at: now(),
        width: None,
        height: None,
    }];
    open_with(&mut app, 14, commented.clone());
    assert!(screen(&app).find(FOLDER).is_ok(), "a comment has a file");

    let mut app = loaded_in_roll_call();
    open_with(&mut app, 14, commented);
    assert!(screen(&app).find(FOLDER).is_ok());
    keep(&app, "roll-call-task-with-folder");
    open_with(&mut app, 14, bare());
    assert!(screen(&app).find(FOLDER).is_err());
}

#[test]
fn a_click_on_an_attachment_opens_its_file() {
    let log = |id, comment| Attachment {
        id,
        task: Some(14),
        comment,
        name: Some("build.log".into()),
        mime: "text/plain".into(),
        size: 2048,
        created_at: now(),
        width: None,
        height: None,
    };
    let mut with_files = detail();
    with_files.files = vec![log(8, None)];
    with_files.comments[0].attachments = vec![Attachment {
        name: Some("after.pdf".into()),
        ..log(9, Some(1))
    }];
    for mut app in [loaded(), loaded_in_roll_call()] {
        open_with(&mut app, 14, with_files.clone());
        // The task's own file and a comment's each ask for their own.
        for (line, id) in [("build.log · 2 KiB", 8), ("after.pdf · 2 KiB", 9)] {
            let mut ui = screen(&app);
            ui.click(line).unwrap();
            let messages: Vec<Message> = ui.into_messages().collect();
            assert!(
                matches!(messages[..], [Message::Task(task::Message::OpenFile(asked))] if asked == id),
                "{messages:?}"
            );
        }
        // Each has its Save as, which asks where to before anything is copied.
        let mut ui = screen(&app);
        ui.click("Save as").unwrap();
        let messages: Vec<Message> = ui.into_messages().collect();
        assert!(
            matches!(messages[..], [Message::Task(task::Message::SaveFile(_))]),
            "{messages:?}"
        );
        // This test's data dir holds no file: the app says so instead of opening nothing.
        let _ = app.update(Message::Task(task::Message::OpenFile(9)));
        let missing = "after.pdf: its file is not in Tasket's folder";
        assert!(screen(&app).find(missing).is_ok());
    }
}

#[test]
fn files_wait_under_their_box_until_it_is_sent() {
    // The paper clip and the cross of `Tasket-Icons.ttf`.
    const CLIP: &str = "\u{E009}";
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str, size: usize| {
        let path = folder.path().join(name);
        std::fs::write(&path, vec![b'.'; size]).unwrap();
        path
    };
    let (log, shot) = (file("build.log", 900), file("after.png", 300_000));
    for (mut app, name) in [(loaded(), "lanes"), (loaded_in_roll_call(), "roll")] {
        // The paper clip of the new-task box asks for files for it.
        let mut ui = screen(&app);
        ui.click(CLIP).unwrap();
        let messages: Vec<Message> = ui.into_messages().collect();
        let choose = attach::Message::Choose(attach::Slot::New);
        assert!(
            matches!(&messages[..], [Message::Attach(asked)] if format!("{asked:?}") == format!("{choose:?}")),
            "{messages:?}"
        );
        // Without an open task a dropped file is for the new task.
        let chosen = attach::Message::Chosen(attach::Slot::New, Ok(vec![log.clone()]));
        let _ = app.update(Message::Attach(chosen));
        let _ = app.update(Message::Dropped(shot.clone()));
        let mut ui = screen(&app);
        for line in ["build.log · 1 KiB", "after.png · 293 KiB"] {
            assert!(ui.find(line).is_ok(), "{line} is not under the box");
        }
        drop(ui);
        keep(&app, &format!("{name}-new-task-with-files"));
        // Taken off again, a file is gone from the line.
        let _ = app.update(Message::Attach(attach::Message::Off(attach::Slot::New, 0)));
        let mut ui = screen(&app);
        assert!(ui.find("build.log · 1 KiB").is_err());
        assert!(ui.find("after.png · 293 KiB").is_ok());
        drop(ui);

        // With a task open, its reply box takes what is dropped.
        open(&mut app, 14);
        let _ = app.update(Message::Dropped(log.clone()));
        assert!(screen(&app).find("build.log · 1 KiB").is_ok());
        keep(&app, &format!("{name}-reply-with-files"));
        // A file over the limit is not taken, and the app says which.
        let _ = app.update(Message::Dropped(file("huge.bin", 10 * 1024 * 1024 + 1)));
        let refused = "Over 10 MiB, which Tasket does not take: huge.bin";
        assert!(screen(&app).find(refused).is_ok());
    }
}

#[test]
fn a_task_is_deleted_only_once_the_user_means_it() {
    // The bin of `Tasket-Icons.ttf`.
    const BIN: &str = "\u{E008}";
    const ASKS: &str = "Delete this task for good, with its comments and files?";
    let click = |app: &mut App, on: &str| {
        let mut ui = screen(app);
        ui.click(on).unwrap();
        let messages: Vec<Message> = ui.into_messages().collect();
        for message in messages.clone() {
            let _ = app.update(message);
        }
        messages
    };
    let named = format!("Paul is working on this task. {ASKS}");
    for (mut app, shot) in [
        (loaded(), "lanes-task-delete"),
        (loaded_in_roll_call(), "roll-call-task-delete"),
    ] {
        open(&mut app, 14);
        assert!(screen(&app).find(named.as_str()).is_err());
        click(&mut app, BIN);
        // Paul has the task in hand: the question says so.
        assert!(screen(&app).find(named.as_str()).is_ok());
        keep(&app, shot);
        click(&mut app, "Keep");
        assert!(screen(&app).find(named.as_str()).is_err());

        click(&mut app, BIN);
        let asked = click(&mut app, "Delete");
        assert!(
            matches!(asked[..], [Message::Task(task::Message::Delete)]),
            "{asked:?}"
        );
        // The task stays in view until the server says it is gone.
        assert!(screen(&app).find("Mark done").is_ok());
        let _ = app.update(Message::Stream(Signal::Item(StreamItem::Change(Event {
            id: 90,
            at: now(),
            change: Change::TaskDeleted { task: 14 },
        }))));
        assert!(app.selected().is_none());
        assert!(screen(&app).find("Mark done").is_err());
    }

    // Nobody works on a queued task: the question names no one.
    let mut app = loaded();
    open(&mut app, 17);
    click(&mut app, BIN);
    assert!(screen(&app).find(ASKS).is_ok());

    // Deleted while the stream was away: the load that follows has no such task, and
    // its view goes as with the event.
    let _ = app.update(Message::Stream(Signal::Item(StreamItem::Reload(95))));
    let mut without = snapshot();
    without.tasks.retain(|task| task.id != 17);
    let _ = app.update(Message::Loaded(2, Ok(without)));
    assert!(app.selected().is_none());
    assert!(screen(&app).find(ASKS).is_err());
    assert!(screen(&app).find("Mark done").is_err());
}

#[test]
fn the_settings_page_sets_the_theme() {
    let click = |app: &mut App, on: &str| {
        let mut ui = screen(app);
        ui.click(on).unwrap();
        let messages: Vec<Message> = ui.into_messages().collect();
        for message in messages {
            let _ = app.update(message);
        }
    };
    let desktop = |app: &mut App, mode| {
        let _ = app.update(Message::Mode(mode));
    };
    for (layout, name) in [(Layout::Lanes, "lanes"), (Layout::RollCall, "roll-call")] {
        let draws = |app: &App, dark: bool| {
            assert_eq!(
                app.theme(window::Id::unique()),
                layout.tokens(dark).theme(),
                "dark: {dark}"
            );
        };
        let mut app = loaded();
        let _ = app.update(Message::Layout(layout));
        click(&mut app, "Settings");
        assert!(screen(&app).find("Theme").is_ok());
        assert!(screen(&app).find("Appearance").is_ok());
        draws(&app, false);
        keep(&app, &format!("{name}-settings-light"));

        // The choice holds whatever the desktop says.
        click(&mut app, "Dark");
        draws(&app, true);
        keep(&app, &format!("{name}-settings-dark"));
        desktop(&mut app, iced::theme::Mode::Light);
        draws(&app, true);
        click(&mut app, "Light");
        desktop(&mut app, iced::theme::Mode::Dark);
        draws(&app, false);
        // System follows the desktop again, which is dark by now.
        click(&mut app, "System");
        draws(&app, true);
        desktop(&mut app, iced::theme::Mode::Light);
        draws(&app, false);
    }
}

#[test]
fn the_settings_page_shows_the_version() {
    let mut app = loaded();
    let _ = app.update(Message::Show(Screen::Settings));
    let version = env!("CARGO_PKG_VERSION");
    let line = if cfg!(feature = "tasket") {
        format!("Tasket {version} dev")
    } else {
        format!("Tasket {version}")
    };
    assert!(
        screen(&app).find(line.as_str()).is_ok(),
        "{line} is not on the page"
    );
}

#[test]
fn the_settings_page_says_what_deleting_closed_tasks_takes() {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let settings = |message| Message::Settings(settings::Message::Days(message));
    // Each read names itself: the app's first of the page is read 1.
    let read = |asked, days| {
        let settings = Settings {
            autodelete_days: days,
        };
        Message::Settings(settings::Message::Read(asked, Ok(settings)))
    };
    for (layout, name) in [(Layout::Lanes, "lanes"), (Layout::RollCall, "roll-call")] {
        let mut app = loaded();
        let _ = app.update(Message::Layout(layout));
        // Closed ten days ago, where the snapshot's own closed task was closed just now.
        let mut old = task(30, "Long done", TaskStatus::Done, Some((1, "Paul")));
        old.finished_at = Some(now() - 10 * DAY);
        let _ = app.update(Message::Stream(Signal::Item(StreamItem::Change(Event {
            id: 90,
            at: now(),
            change: Change::Task {
                task: Box::new(old),
            },
        }))));
        let _ = app.update(Message::Show(Screen::Settings));
        assert!(screen(&app).find("Loading...").is_ok());
        let _ = app.update(read(1, 0));
        assert!(screen(&app).find("Delete closed tasks after").is_ok());
        let deletes = "Saving deletes 1 task, closed more than 7 days ago, within the hour.";
        assert!(screen(&app).find(deletes).is_err());

        // Only a number of days is taken, and not more than the server keeps.
        let _ = app.update(settings("soon".into()));
        let _ = app.update(settings("7".into()));
        assert!(screen(&app).find(deletes).is_ok());
        keep(&app, &format!("{name}-settings-autodelete"));
        let _ = app.update(settings("20".into()));
        assert!(screen(&app).find(deletes).is_err(), "nothing is that old");
        let _ = app.update(settings("9999".into()));
        assert!(screen(&app).find("At most 3650 days.").is_ok());

        let _ = app.update(settings("7".into()));
        let mut ui = screen(&app);
        ui.click("Save").unwrap();
        let asked: Vec<Message> = ui.into_messages().collect();
        assert!(
            matches!(asked[..], [Message::Settings(settings::Message::Save)]),
            "{asked:?}"
        );
        let _ = app.update(Message::Settings(settings::Message::Save));
        // A read that was under way when Save was pressed is older than the save.
        let _ = app.update(read(1, 0));
        let _ = app.update(Message::Settings(settings::Message::Saved(Ok(Settings {
            autodelete_days: 7,
        }))));
        // Saved: nothing is left to warn of, or to save.
        assert!(screen(&app).find(deletes).is_err());
        let mut ui = screen(&app);
        ui.click("Save").unwrap();
        assert_eq!(ui.into_messages().count(), 0);

        assert!(screen(&app).find("7").is_ok());

        // Back on the page, a read that fails says so and offers another. The save
        // was the second thing asked of the server, so this read is the third.
        let _ = app.update(Message::Show(Screen::Queue));
        let _ = app.update(Message::Show(Screen::Settings));
        let failed = settings::Message::Read(3, Err("no server".into()));
        let _ = app.update(Message::Settings(failed));
        let unread = "The server's settings could not be read: no server";
        assert!(screen(&app).find(unread).is_ok());
        // What the user types next is said of that number alone.
        let _ = app.update(settings("5".into()));
        let fewer = "Saving deletes 1 task, closed more than 5 days ago, within the hour.";
        assert!(screen(&app).find(unread).is_err() && screen(&app).find(fewer).is_ok());
        let _ = app.update(settings("7".into()));
        let _ = app.update(Message::Settings(settings::Message::Retry));
        let _ = app.update(read(4, 30));
        assert!(screen(&app).find("30").is_ok());

        // A save that fails says so beside what the number would delete.
        let _ = app.update(settings("5".into()));
        let _ = app.update(Message::Settings(settings::Message::Save));
        let unsaved = settings::Message::Saved(Err("no server".into()));
        let _ = app.update(Message::Settings(unsaved));
        assert!(screen(&app).find("Not saved: no server").is_ok());
        assert!(screen(&app).find(fewer).is_ok());
    }
}

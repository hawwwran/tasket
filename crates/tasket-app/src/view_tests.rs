//! The views, rendered headless with Iced's simulator (plan section 3: the app has no
//! accessibility support, so the desktop's UI tools cannot drive it).
//!
//! `TASKET_APP_SNAPSHOTS=<dir>` also writes each screen as a PNG there, to look at.

use iced::{Theme, window};
use iced_test::simulator;
use tasket_client::StreamItem;
use tasket_install::{
    CheckSummary, ClientSummary, ExtensionSummary, PlanSummary, ServiceSummary, SkippedSummary,
};
use tasket_types::paths::DataDir;
use tasket_types::{
    Agent, AgentView, Attachment, Author, AutoTake, Capture, Change, Client, CodeLocation, Comment,
    CommentKind, EXTENSION_ID, Element, Event, ImageType, Page, PairCode, Pairing, Picked, Project,
    Source, Task, TaskDetail, TaskStatus, Turn,
};

use crate::app::{App, Message, Screen};
use crate::host::Host;
use crate::integrations::Part;
use crate::link::Signal;
use crate::model::Snapshot;
use crate::{agents, integrations, queue, task};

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
        created_at: 1,
        claimed_at: None,
        finished_at: None,
        updated_at: 1,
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
    }
}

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
    task.context = Some(Capture {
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
    });
    TaskDetail {
        task,
        comments: vec![Comment {
            id: 1,
            task: 14,
            author: Author::Agent {
                id: Some(1),
                name: "Paul".into(),
            },
            body: "There are two Save buttons on that page. Which one?".into(),
            kind: CommentKind::Question,
            created_at: now() - 300_000,
        }],
        attachments: vec![Attachment {
            id: 7,
            task: Some(14),
            mime: ImageType::Png,
            size: 100,
            created_at: 1,
        }],
    }
}

/// Writes the screen as `<name>.png` into `$TASKET_APP_SNAPSHOTS`, when that is set.
fn keep(ui: &mut iced_test::Simulator<'_, Message>, name: &str) {
    if let Some(dir) = std::env::var_os("TASKET_APP_SNAPSHOTS") {
        let path = std::path::Path::new(&dir).join(name);
        let _ = std::fs::remove_file(path.with_extension("png"));
        ui.snapshot(&Theme::Light)
            .unwrap()
            .matches_image(path)
            .unwrap();
    }
}

#[test]
fn the_queue_groups_tasks_by_who_they_are_for() {
    let app = loaded();
    let mut ui = simulator(app.view(window::Id::unique()));
    for heading in [
        "Questions for you",
        "Paul",
        "Kira",
        "Project pool: shop-web",
        "Backlog",
        "Remove the ... in the button",
        "session ended: reassign",
    ] {
        assert!(ui.find(heading).is_ok(), "{heading} is not on the queue");
    }
    assert!(
        ui.find("Fix the footer links").is_err(),
        "closed tasks wait behind Closed"
    );
    keep(&mut ui, "queue");
}

#[test]
fn a_click_on_a_task_selects_it_and_a_second_opens_it() {
    let mut app = loaded();
    let mut ui = simulator(app.view(window::Id::unique()));
    ui.click("Align the totals").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(messages[..], [Message::Queue(queue::Message::Click(15))]),
        "{messages:?}"
    );
    for message in messages {
        let _ = app.update(message);
    }
    let mut ui = simulator(app.view(window::Id::unique()));
    keep(&mut ui, "queue-selected");
}

#[test]
fn the_task_view_shows_the_capture_the_question_and_an_answer_box() {
    let mut app = loaded();
    // Paul asked on #14 after the queue loaded: the event brings the task's new status.
    let _ = app.update(Message::Stream(Signal::Item(StreamItem::Change(Event {
        id: 1,
        at: now(),
        change: Change::Task {
            task: Box::new(detail().task),
        },
    }))));
    let _ = app.update(Message::Open(14));
    let _ = app.update(Message::Task(task::Message::Detail(
        14,
        Ok(Box::new(detail())),
    )));
    let _ = app.update(Message::Task(task::Message::Image(14, 7, Ok(png()))));
    let mut ui = simulator(app.view(window::Id::unique()));
    for text in [
        "http://localhost:5173/cart",
        "#save",
        "src/cart/SaveButton.tsx:12:5",
        "SaveButton in CartPage",
        "#cancel",
        "There are two Save buttons on that page. Which one?",
        "Answer",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the task view");
    }
    keep(&mut ui, "task");
}

#[test]
fn the_agents_view_lists_live_agents_and_hides_ended_sessions() {
    let mut app = loaded();
    let _ = app.update(Message::Show(crate::app::Screen::Agents));
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(ui.find("Paul").is_ok());
    assert!(ui.find("Resume").is_ok(), "Zoe is paused");
    assert!(ui.find("Show the ended session").is_ok());
    assert!(ui.find("Kira").is_err());
    keep(&mut ui, "agents");
    ui.click("Show the ended session").unwrap();
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        matches!(
            messages[..],
            [Message::Agents(agents::Message::ToggleEnded)]
        ),
        "{messages:?}"
    );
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
    checked(&mut app, stopped, not_set_up());
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(ui.find("The server at login is not set up yet.").is_ok());
    assert!(ui.find("Tasket is not set up for Claude Code yet.").is_ok());
    keep(&mut ui, "banner");

    let mut app = loaded();
    checked(&mut app, service_set_up(), not_set_up());
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(ui.find("The server at login is not set up yet.").is_err());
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
    };
    checked(&mut app, service_set_up(), clients);
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(ui.find("Tasket is not set up for Codex yet.").is_ok());
    drop(ui);
    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(ui.find("  MCP server tasket: not added").is_ok());
    keep(&mut ui, "integrations-codex");
}

#[test]
fn after_an_update_the_server_restarts_once_and_the_plugin_waits_for_the_user() {
    let mut app = loaded();
    let outdated_service = || ServiceSummary {
        set_up: false,
        outdated: true,
        ..service_set_up()
    };
    let mut older_plugin = not_set_up();
    older_plugin.claude_code.outdated = true;
    checked(&mut app, outdated_service(), older_plugin);
    let mut ui = simulator(app.view(window::Id::unique()));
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
    still.lines[2] = "Server: run by the service, pid 4343, of version 0.0.9".into();
    let _ = app.update(integrations(integrations::Message::Checked(
        Part::Service,
        4,
        Ok(still.into()),
    )));
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(
        ui.find("The server runs another version of Tasket than this app.")
            .is_ok()
    );
    drop(ui);
    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = simulator(app.view(window::Id::unique()));
    for text in [
        "Set up by another version",
        "Server: run by the service, pid 4343, of version 0.0.9",
        "The service did not start the server.",
        "Try again",
    ] {
        assert!(ui.find(text).is_ok(), "{text} is not on the view");
    }
}

fn extension(set_up: bool) -> ExtensionSummary {
    let file = "File: /usr/share/google-chrome/extensions/fkhengkdpbohahkncljcfggaegpphmbe.json";
    ExtensionSummary {
        present: true,
        set_up,
        lines: vec![
            "Chrome: /opt/google/chrome/chrome".into(),
            if set_up {
                file.into()
            } else {
                format!("{file}, not written")
            },
        ],
    }
}

#[test]
fn chrome_is_set_up_then_the_extension_paired_with_a_code() {
    let mut app = loaded();
    let mut clients = not_set_up();
    clients.claude_code.set_up = true;
    checked(&mut app, service_set_up(), clients);
    let _ = app.update(integrations(integrations::Message::Checked(
        Part::Extension,
        3,
        Ok(extension(false).into()),
    )));
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(
        ui.find("Set up").is_err(),
        "the extension is offered on the Integrations view only, not in the banner"
    );
    drop(ui);

    let mut app = loaded();
    checked(&mut app, service_set_up(), not_set_up());
    let _ = app.update(integrations(integrations::Message::Checked(
        Part::Extension,
        3,
        Ok(extension(true).into()),
    )));
    let _ = app.update(Message::Show(Screen::Integrations));
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(ui.find("Browser extension").is_ok());
    assert!(
        ui.find(
            "Chrome and Brave install it in every profile at their next start, and keep it up \
             to date."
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
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(
        ui.find("In the Tasket extension's options, enter port 7787 and code 1234-5678.")
            .is_ok()
    );
    assert!(
        ui.find(
            "The options open when the extension is installed; later, right-click Tasket's \
             icon and choose Options. Each profile pairs with its own code: Pair gives a new \
             one, which works once, within 5 minutes."
        )
        .is_ok()
    );
    keep(&mut ui, "pairing");
}

#[test]
fn the_paired_extensions_are_listed_and_a_new_one_takes_the_code_down() {
    let mut app = loaded();
    checked(&mut app, service_set_up(), not_set_up());
    let _ = app.update(Message::Show(Screen::Integrations));
    let paired = |paired| integrations(integrations::Message::Pairings(paired));
    let _ = app.update(paired(Ok(Vec::new())));
    let mut ui = simulator(app.view(window::Id::unique()));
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
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(
        ui.find("In the Tasket extension's options, enter port 7787 and code 1234-5678.")
            .is_ok(),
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
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(
        ui.find("Paired just now: the extension the browsers install")
            .is_ok()
    );
    assert!(
        ui.find("In the Tasket extension's options, enter port 7787 and code 1234-5678.")
            .is_err(),
        "the code works once"
    );
    keep(&mut ui, "paired");
    drop(ui);

    let _ = app.update(paired(Err("no Tasket server answers".into())));
    let mut ui = simulator(app.view(window::Id::unique()));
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
            text: "~/.claude/settings.json: the status line runs another tool".into(),
            blocking: false,
            status_line_taken: true,
        }],
        shortfall: None,
    };
    let _ = app.update(integrations(integrations::Message::Planned(
        Part::ClaudeCode,
        4,
        Ok(plan),
    )));
    let mut ui = simulator(app.view(window::Id::unique()));
    for text in [
        "Server at login",
        "Starts at login: yes",
        "Not set up",
        "  plugin: not installed",
        "Changes:",
        "2. ~/.claude: claude plugin install tasket@tasket",
        "- ~/.claude/settings.json: the status line runs another tool",
        "Replace the other tool's status line with Tasket's",
    ] {
        assert!(
            ui.find(text).is_ok(),
            "{text} is not on the integrations view"
        );
    }
    assert!(
        ui.find("Tasket is not set up for Claude Code yet.")
            .is_err(),
        "the banner leads here and is not shown here"
    );
    keep(&mut ui, "integrations");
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
            status_line_taken: false,
        }],
        shortfall: None,
    };
    let _ = app.update(integrations(integrations::Message::RemovalPlanned(
        4,
        Ok(plan),
    )));
    // Tall enough for the removal under every section, without scrolling.
    let mut ui = iced_test::Simulator::with_size(
        iced::Settings::default(),
        (1024.0, 1400.0),
        app.view(window::Id::unique()),
    );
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
    keep(&mut ui, "removal");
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
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(ui.find("Tasket is removed from this computer").is_ok());
    assert!(ui.find("Queue").is_err(), "nothing else is left to show");
    keep(&mut ui, "removed");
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
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(ui.find("Loading...").is_ok(), "#12 still loads");
    assert!(ui.find("src/cart/SaveButton.tsx:12:5").is_err());
}

#[test]
fn a_comment_that_comes_in_while_the_task_loads_is_kept() {
    let mut app = loaded();
    let _ = app.update(Message::Open(14));
    let answer = Comment {
        id: 2,
        task: 14,
        author: Author::User,
        body: "The one in the footer".into(),
        kind: CommentKind::Answer,
        created_at: now(),
    };
    let _ = app.update(Message::Stream(Signal::Item(StreamItem::Change(Event {
        id: 1,
        at: now(),
        change: Change::Comment { comment: answer },
    }))));
    let _ = app.update(Message::Task(task::Message::Detail(
        14,
        Ok(Box::new(detail())),
    )));
    let mut ui = simulator(app.view(window::Id::unique()));
    assert!(
        ui.find("There are two Save buttons on that page. Which one?")
            .is_ok()
    );
    assert!(ui.find("The one in the footer").is_ok());
}

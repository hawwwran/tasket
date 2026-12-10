//! The integrations view (plan section 10, Integrations): whether the server starts at
//! login, whether Tasket is set up for Claude Code and for Codex, and whether Chrome and
//! Brave install the extension, and setting each up. The host's `tasket` checks and installs,
//! so the app does exactly what `tasket service install`, `tasket install` and `tasket
//! extension install` do in a terminal; the app words the JSON they print, and keeps what
//! a terminal would show behind Details. What is on this computer comes first; what Tasket
//! could work with and did not find is listed under it. The extension is then paired with
//! a code from the server, as `tasket pair` shows it, and the view lists the extensions
//! the server holds as paired: the check reads files, and a browser run with a user data
//! dir of its own keeps the extension where no check looks. Below them, *Remove Tasket
//! from this computer* runs `tasket uninstall everything` the same way.
//!
//! After an update of the app the host's `tasket` is the new one while the service's
//! server still runs the old: the app restarts it once by itself (plan, Phase 3b,
//! Updates). A Claude Code plugin of the old version, or Codex entries not as this app
//! writes them, wait for the user, in the banner.
//!
//! The user can close a band of the banner, for a part they do not want: the app remembers
//! it until the part is set up, so a later problem with it shows again, and a toast says
//! that this view still has it.

use std::process::Output;
use std::time::{Duration, Instant};

use iced::widget::{Column, button, checkbox, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length, Padding, Task};
use tasket_install::{
    BrowserSummary, CheckSummary, ClientSummary, ExtensionSummary, PlanSummary, ServiceState,
    ServiceSummary,
};
use tasket_types::paths::{DataDir, in_flatpak};
use tasket_types::{APP_ID, EXTENSION_ID, Millis, PairCode, Pairing as PairedExtension};

use crate::app::{Message as AppMessage, Screen};
use crate::host::{self, Host};
use crate::theme::{self, Layout, MEDIUM, MONO, T};
use crate::ui::{self, Chip, Icon, SPACING, ago, heading, muted, now};
use crate::{link, prefs};

#[derive(Debug)]
pub(crate) struct State {
    /// The host's `tasket`, or why there is none.
    host: Result<Host, String>,
    /// Where the server that gives pairing codes is found, and the app's prefs.
    data: DataDir,
    service: Section,
    claude_code: Section,
    codex: Section,
    chrome: Section,
    brave: Section,
    pairing: Pairing,
    /// The extensions the server holds as paired, once it said.
    paired: Option<Result<Vec<PairedExtension>, String>>,
    /// One read of them at a time, so that an older answer never replaces a newer one.
    reading_paired: bool,
    replace_status_line: bool,
    /// The service's server of another version was restarted by the app, which it does
    /// once, so a restart that fails is not tried again and again.
    restarted_outdated: bool,
    /// Removing Tasket from this computer; once done, the app has nothing left to show.
    removal: Setup,
    /// The removal deletes the data dir too.
    delete_data: bool,
    /// The parts the user closed in the banner.
    hidden: Vec<Part>,
    /// The toast, until the latest one's time is up.
    toast: Option<(Run, Toast)>,
    runs: Run,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Toast {
    /// A band of the banner was closed.
    Hidden,
    /// The pairing code went to the clipboard.
    Copied,
}

pub(crate) type Run = u64;

/// The latest code asked for: the server keeps only the newest, so an answer to an earlier
/// request is dropped.
#[derive(Debug)]
enum Pairing {
    None,
    Asking(Run),
    /// With when it came, which its expiry counts from, and the clock's time then, which
    /// pairings made since are told by.
    Code(PairCode, Instant, Millis),
    Failed(String),
}

/// What can be set up, in the order the view shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Service,
    ClaudeCode,
    Codex,
    Chrome,
    Brave,
}

const PARTS: [Part; 5] = [
    Part::Service,
    Part::ClaudeCode,
    Part::Codex,
    Part::Chrome,
    Part::Brave,
];
/// The parts one `tasket install --check` reports on, so one run checks them all.
const CLIENTS: [Part; 2] = [Part::ClaudeCode, Part::Codex];
/// The same of `tasket extension status`.
const BROWSERS: [Part; 2] = [Part::Chrome, Part::Brave];

#[derive(Debug)]
struct Section {
    check: Option<Result<Status, String>>,
    /// The latest check under way. A result of an earlier one is dropped.
    checking: Option<Run>,
    setup: Setup,
    /// What the check printed is shown.
    details: bool,
}

/// A check's outcome, whichever part it is of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Status {
    /// On this machine at all: Claude Code may not be.
    present: bool,
    set_up: bool,
    /// Set up but for the version, as an update of the app leaves it.
    outdated: bool,
    /// What the check prints in a terminal.
    lines: Vec<String>,
    /// How the service stands, for its section: from a `tasket` that tells the states
    /// apart.
    service: Option<Service>,
    /// A browser's profiles that hold the extension.
    profiles: Vec<String>,
    /// Claude Code asks before it reads an attachment, and Install can add the rule that
    /// stops it.
    lacks_read_rule: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Service {
    state: ServiceState,
    /// Why the host's `tasket` cannot install the service.
    blocked: Option<String>,
}

/// A part's state in words.
struct Told {
    /// By the title, the first for the part as a whole.
    pills: Vec<(&'static str, Chip)>,
    says: String,
    /// What the user should know before pressing the button.
    warns: Option<&'static str>,
    /// The button that sets the part right.
    offer: Option<&'static str>,
}

impl Service {
    fn told(&self) -> Told {
        let told = |pill, says: &str, offer| Told {
            pills: vec![pill],
            says: says.to_owned(),
            warns: None,
            offer,
        };
        match &self.state {
            ServiceState::Active => told(
                ("active", Chip::Done),
                "Tasket's server starts when you log in, and it is running.",
                None,
            ),
            ServiceState::Outdated { version } => told(
                ("other version", Chip::Ask),
                &format!(
                    "The service runs the server of Tasket {version}, and this app is {}.",
                    env!("CARGO_PKG_VERSION")
                ),
                Some("Update"),
            ),
            ServiceState::NotInstalled => told(
                ("not set up", Chip::Ask),
                "Tasket's server does not start when you log in. It runs only once the app \
                 or an agent starts it.",
                Some("Set up"),
            ),
            ServiceState::Masked => told(
                ("switched off", Chip::Plain),
                "The service is masked in systemd, so nothing starts it. Details say how to \
                 unmask it.",
                None,
            ),
            ServiceState::Elsewhere {
                tasket,
                data,
                other_data,
                active,
            } => {
                let on = if *other_data {
                    format!("on the data in {data}, which is not this app's")
                } else {
                    "on the data this app uses too".to_owned()
                };
                Told {
                    pills: vec![
                        ("another install", Chip::Ask),
                        if *active {
                            ("active", Chip::Done)
                        } else {
                            ("not running", Chip::Plain)
                        },
                    ],
                    says: format!(
                        "The service belongs to another install of Tasket: it runs {tasket} {on}."
                    ),
                    warns: Some("Using this install turns the service over to it."),
                    offer: Some("Use this install"),
                }
            }
            ServiceState::Changed => told(
                ("needs update", Chip::Ask),
                "The service's file is not as this version of Tasket writes it.",
                Some("Update"),
            ),
            ServiceState::NotAtLogin => told(
                ("not at login", Chip::Ask),
                "The service is installed, but it does not start when you log in.",
                Some("Set up"),
            ),
            ServiceState::NotRunning { server: true } => told(
                ("not running", Chip::Ask),
                "The service is installed, but the server that runs now was started by the \
                 app or an agent. The service takes over at the next login, or now with Set \
                 up.",
                Some("Set up"),
            ),
            ServiceState::NotRunning { server: false } => told(
                ("not running", Chip::Ask),
                "The service is installed, but no server is running.",
                Some("Set up"),
            ),
        }
    }

    /// What the banner says of it, and the button that sets it right there, as the view
    /// labels it: none for a service of another install, which the user reads about first,
    /// nor when the host's `tasket` cannot install it.
    fn banner(&self) -> (&'static str, Option<&'static str>) {
        let says = match &self.state {
            ServiceState::Elsewhere { .. } => {
                "The background server service belongs to another install of Tasket."
            }
            ServiceState::Outdated { .. } => OUTDATED_SERVER,
            ServiceState::Changed => {
                "The background server service is not as this version of Tasket writes it."
            }
            ServiceState::Masked => "The background server service is switched off in systemd.",
            ServiceState::NotAtLogin => {
                "The background server service does not start when you log in."
            }
            ServiceState::NotRunning { .. } => "The background server service is not running.",
            ServiceState::NotInstalled | ServiceState::Active => SERVICE_NOT_SET_UP,
        };
        let offer = self.told().offer.filter(|_| {
            self.blocked.is_none() && !matches!(self.state, ServiceState::Elsewhere { .. })
        });
        (says, offer)
    }
}

impl Status {
    /// A part on this computer, in words.
    fn told(&self, part: Part) -> Told {
        if let Some(service) = &self.service {
            return service.told();
        }
        if self.set_up && self.lacks_read_rule {
            return Told {
                pills: vec![self.set_up_pill(part), ("asks to read", Chip::Ask)],
                says: format!(
                    "{} Claude Code still asks before an agent reads an attachment.",
                    self.set_up_text(part)
                ),
                warns: None,
                offer: Some("Allow reading"),
            };
        }
        let (pill, says, offer) = match (self.set_up, self.outdated) {
            (true, _) => (self.set_up_pill(part), self.set_up_text(part), None),
            // Codex's entries carry no version: only how they are written differs.
            (false, true) if part == Part::Codex => (
                ("set up differently", Chip::Ask),
                part.lacks(true).to_owned(),
                Some("Update"),
            ),
            (false, true) => (
                ("other version", Chip::Ask),
                part.lacks(true).to_owned(),
                Some("Update"),
            ),
            (false, false) => (
                ("not set up", Chip::Ask),
                part.lacks(false).to_owned(),
                Some("Set up"),
            ),
        };
        Told {
            pills: vec![pill],
            says,
            warns: None,
            offer,
        }
    }

    fn set_up_pill(&self, part: Part) -> (&'static str, Chip) {
        match part {
            // A browser told to install the extension has it from its next start on.
            Part::Chrome | Part::Brave if self.profiles.is_empty() => {
                ("at its next start", Chip::Work)
            }
            Part::Chrome | Part::Brave => ("installed", Chip::Done),
            // From a `tasket` that does not tell the service's states apart.
            Part::Service => ("active", Chip::Done),
            Part::ClaudeCode | Part::Codex => ("set up", Chip::Done),
        }
    }

    fn set_up_text(&self, part: Part) -> String {
        let name = part.target();
        match (part, &self.profiles[..]) {
            (Part::Service, _) => {
                "Tasket's server starts when you log in, and it is running.".to_owned()
            }
            (Part::ClaudeCode | Part::Codex, _) => format!("Tasket is set up for {name}."),
            // A browser run with a user data dir of its own keeps the extension there.
            (Part::Chrome | Part::Brave, []) => format!(
                "{name} installs the extension at its next start, in every profile, and \
                 keeps it up to date. Only its default user data dir is checked."
            ),
            (Part::Chrome | Part::Brave, [profile]) => format!(
                "{name} has the extension in the profile {profile}, and keeps it up to date."
            ),
            (Part::Chrome | Part::Brave, profiles) => format!(
                "{name} has the extension in the profiles {}, and keeps it up to date.",
                profiles.join(", ")
            ),
        }
    }
}

const SERVICE_NOT_SET_UP: &str = "The background server service is not set up yet.";
const OUTDATED_SERVER: &str = "The server runs another version of Tasket than this app.";

/// All the parts in a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    Checking,
    SetUp,
    /// A part is on this machine and not set up.
    Wanted,
    /// A part could not be checked.
    Unknown,
}

#[derive(Debug)]
enum Setup {
    Closed,
    Planning(Run),
    Planned(PlanSummary),
    Applying,
    /// What the install said last.
    Done(String),
    /// Done but for what Tasket is set up without, which the install warned of.
    Warned {
        said: String,
        warnings: Vec<String>,
    },
    Failed(String),
}

/// What an install that went through said last, and what it warned of.
#[derive(Debug, Clone)]
pub(crate) struct Said {
    pub(crate) last: String,
    pub(crate) warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    /// Checks every part.
    Check,
    Checked(Part, Run, Result<Status, String>),
    /// Shows or hides what the check printed.
    Details(Part),
    /// Looks again for a part that was not found.
    Look(Part),
    /// Works out the changes and shows them, which Apply then makes.
    SetUp(Part),
    Planned(Part, Run, Result<PlanSummary, String>),
    ReplaceStatusLine(bool),
    Apply(Part),
    Applied(Part, Result<Said, String>),
    Close(Part),
    /// Takes the part's band out of the banner.
    Hide(Part),
    ToastGone(Run),
    /// Works out what removing Tasket from this computer changes, and shows it.
    Remove,
    RemovalPlanned(Run, Result<PlanSummary, String>),
    DeleteData(bool),
    ApplyRemoval,
    Removed(Result<String, String>),
    CloseRemoval,
    /// Asks the server for a code that pairs the extension.
    Pair,
    Paired(Run, Result<PairCode, String>),
    /// Puts the code shown into the clipboard.
    CopyCode,
    /// The extensions the server holds as paired.
    Pairings(Result<Vec<PairedExtension>, String>),
}

/// For a check and a dry run, which read a few files and ask systemd or `claude`.
const READ_LIMIT: Duration = Duration::from_secs(60);
/// For an install, which may run `claude plugin install` in each config dir.
const APPLY_LIMIT: Duration = Duration::from_secs(300);

const REMOVAL: [&str; 2] = ["uninstall", "everything"];

const TOAST_FOR: Duration = Duration::from_secs(6);

impl Part {
    /// The name the app's prefs keep it under.
    fn key(self) -> &'static str {
        match self {
            Self::Service => "service",
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Chrome => "chrome",
            Self::Brave => "brave",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Service => "Background server service",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Chrome => "Chrome extension",
            Self::Brave => "Brave extension",
        }
    }

    /// What is looked for on this computer.
    fn target(self) -> &'static str {
        match self {
            Self::Service => "systemd",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Chrome => "Chrome",
            Self::Brave => "Brave",
        }
    }

    /// As `tasket extension` names a browser.
    fn browser(self) -> Option<&'static str> {
        match self {
            Self::Chrome => Some("chrome"),
            Self::Brave => Some("brave"),
            Self::Service | Self::ClaudeCode | Self::Codex => None,
        }
    }

    /// The parts one run of its check reports on.
    fn checked_with(self) -> &'static [Part] {
        match self {
            Self::Service => &[Part::Service],
            Self::ClaudeCode | Self::Codex => &CLIENTS,
            Self::Chrome | Self::Brave => &BROWSERS,
        }
    }

    /// What is said of the part while it is not set up.
    fn lacks(self, outdated: bool) -> &'static str {
        match (self, outdated) {
            (Self::Service, false) => SERVICE_NOT_SET_UP,
            (Self::Service, true) => OUTDATED_SERVER,
            (Self::ClaudeCode, false) => "Tasket is not set up for Claude Code yet.",
            (Self::ClaudeCode, true) => {
                "Claude Code has Tasket's plugin of another version than this app."
            }
            (Self::Codex, false) => "Tasket is not set up for Codex yet.",
            (Self::Codex, true) => "Codex has Tasket's entries, but not as this app writes them.",
            (Self::Chrome, _) => "Chrome has not been told to install Tasket's extension.",
            (Self::Brave, _) => "Brave has not been told to install Tasket's extension.",
        }
    }

    /// What the banner says while the part is not set up. The banner asks for what Tasket
    /// needs. The extension is for those who file tasks from a page, so the Integrations
    /// view offers it and the banner does not.
    fn banner_text(self, outdated: bool) -> Option<&'static str> {
        self.browser().is_none().then(|| self.lacks(outdated))
    }

    fn check_args(self) -> Vec<&'static str> {
        match self {
            Self::Service => vec!["service", "status", "--json"],
            Self::ClaudeCode | Self::Codex => vec!["install", "--check", "--json"],
            Self::Chrome | Self::Brave => vec!["extension", "status", "--json"],
        }
    }

    fn install_args(self, extra: &[&'static str], replace_status_line: bool) -> Vec<&'static str> {
        let mut args = match self {
            Self::Service => vec!["service", "install"],
            Self::ClaudeCode => vec!["install", "claude-code"],
            Self::Codex => vec!["install", "codex"],
            Self::Chrome => vec!["extension", "install", "chrome"],
            Self::Brave => vec!["extension", "install", "brave"],
        };
        args.extend_from_slice(extra);
        if self == Self::ClaudeCode && replace_status_line {
            args.push("--replace-status-line");
        }
        args
    }

    /// The JSON its check prints, read into a [`Status`].
    fn status(self, json: &[u8]) -> serde_json::Result<Status> {
        Ok(match self {
            Self::Service => serde_json::from_slice::<ServiceSummary>(json)?.into(),
            Self::ClaudeCode => serde_json::from_slice::<CheckSummary>(json)?
                .claude_code
                .into(),
            Self::Codex => serde_json::from_slice::<CheckSummary>(json)?.codex.into(),
            Self::Chrome | Self::Brave => {
                let browsers = serde_json::from_slice::<ExtensionSummary>(json)?.browsers;
                let found = browsers
                    .into_iter()
                    .find(|browser| Some(browser.id.as_str()) == self.browser());
                // One the host's `tasket` does not know is not one it finds.
                found.map_or_else(Status::default, Into::into)
            }
        })
    }
}

impl From<ServiceSummary> for Status {
    fn from(service: ServiceSummary) -> Self {
        Self {
            present: true,
            set_up: service.set_up,
            outdated: service.outdated,
            lines: service.lines,
            service: service.state.map(|state| Service {
                state,
                blocked: service.blocked,
            }),
            ..Self::default()
        }
    }
}

impl From<BrowserSummary> for Status {
    fn from(browser: BrowserSummary) -> Self {
        Self {
            present: browser.present,
            set_up: browser.set_up,
            lines: browser.lines,
            profiles: browser.profiles,
            ..Self::default()
        }
    }
}

impl From<ClientSummary> for Status {
    fn from(client: ClientSummary) -> Self {
        Self {
            present: client.present,
            set_up: client.set_up,
            outdated: client.outdated,
            lines: client.lines,
            lacks_read_rule: client.lacks_read_rule,
            ..Self::default()
        }
    }
}

impl Section {
    fn new() -> Self {
        Self {
            check: None,
            checking: None,
            setup: Setup::Closed,
            details: false,
        }
    }

    fn is_applying(&self) -> bool {
        matches!(self.setup, Setup::Applying)
    }

    /// On this machine and not set up, as far as the last check could tell.
    fn wants_setup(&self) -> bool {
        matches!(&self.check, Some(Ok(status)) if status.present && !status.set_up)
    }

    /// Checked, and not on this computer.
    fn is_lacking(&self) -> bool {
        matches!(&self.check, Some(Ok(status)) if !status.present)
    }

    fn is_outdated(&self) -> bool {
        matches!(&self.check, Some(Ok(status)) if status.outdated)
    }

    /// What the button that sets the part up says.
    fn set_up_label(&self) -> &'static str {
        if self.is_outdated() {
            "Update"
        } else {
            "Set up"
        }
    }
}

impl State {
    pub(crate) fn new(host: Result<Host, String>, data: DataDir) -> Self {
        let hidden = prefs::hidden_banners(&data);
        Self {
            hidden: PARTS
                .into_iter()
                .filter(|part| hidden.iter().any(|name| name == part.key()))
                .collect(),
            toast: None,
            host,
            data,
            service: Section::new(),
            claude_code: Section::new(),
            codex: Section::new(),
            chrome: Section::new(),
            brave: Section::new(),
            pairing: Pairing::None,
            paired: None,
            reading_paired: false,
            replace_status_line: false,
            restarted_outdated: false,
            removal: Setup::Closed,
            delete_data: false,
            runs: 0,
        }
    }

    fn section(&self, part: Part) -> &Section {
        match part {
            Part::Service => &self.service,
            Part::ClaudeCode => &self.claude_code,
            Part::Codex => &self.codex,
            Part::Chrome => &self.chrome,
            Part::Brave => &self.brave,
        }
    }

    fn section_mut(&mut self, part: Part) -> &mut Section {
        match part {
            Part::Service => &mut self.service,
            Part::ClaudeCode => &mut self.claude_code,
            Part::Codex => &mut self.codex,
            Part::Chrome => &mut self.chrome,
            Part::Brave => &mut self.brave,
        }
    }

    /// Checks every part, the clients in one run, and asks which extensions are paired.
    pub(crate) fn check(&mut self) -> Task<AppMessage> {
        let runs = [Part::Service, CLIENTS[0], BROWSERS[0]];
        let mut checks: Vec<_> = runs.map(|part| self.check_part(part)).into();
        checks.push(self.read_paired());
        Task::batch(checks)
    }

    fn read_paired(&mut self) -> Task<AppMessage> {
        if self.reading_paired {
            return Task::none();
        }
        self.reading_paired = true;
        Task::perform(link::pairings(self.data.clone()), |paired| {
            AppMessage::Integrations(Message::Pairings(paired))
        })
    }

    /// While a code is shown, asks the server again: pairing raises no event, and the
    /// extension pairs in the browser, where the app does not see it happen.
    pub(crate) fn tick(&mut self) -> Task<AppMessage> {
        if self.code_live() {
            self.read_paired()
        } else {
            Task::none()
        }
    }

    /// Starts a check: of a client or a browser, of both, which one run reports on. One
    /// started earlier still runs, and its result is dropped. None starts during an
    /// install, which would show it half done; the install checks after.
    fn check_part(&mut self, part: Part) -> Task<AppMessage> {
        let parts = part.checked_with();
        if parts.iter().any(|&part| self.section(part).is_applying()) {
            return Task::none();
        }
        let host = match self.host.clone() {
            Ok(host) => host,
            Err(err) => {
                for &part in parts {
                    self.section_mut(part).check = Some(Err(err.clone()));
                }
                return Task::none();
            }
        };
        let run = self.next_run();
        for &part in parts {
            self.section_mut(part).checking = Some(run);
        }
        let parts = parts.to_vec();
        Task::future(host::run(host, part.check_args(), READ_LIMIT)).then(move |outcome| {
            Task::batch(
                parts
                    .iter()
                    .map(|&part| {
                        let checked = read(outcome.clone(), |json| part.status(json));
                        Task::done(AppMessage::Integrations(Message::Checked(
                            part, run, checked,
                        )))
                    })
                    .collect::<Vec<_>>(),
            )
        })
    }

    /// An install under way, which closing the window waits for: the app's end would
    /// leave it half done.
    pub(crate) fn is_applying(&self) -> bool {
        PARTS.iter().any(|&part| self.section(part).is_applying())
            || matches!(self.removal, Setup::Applying)
    }

    /// Tasket is removed from this computer: no server to follow, nothing to set up.
    pub(crate) fn is_removed(&self) -> bool {
        matches!(self.removal, Setup::Done(_))
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<AppMessage> {
        match message {
            Message::Check => return self.check(),
            Message::Checked(part, run, checked) => {
                let section = self.section_mut(part);
                if section.checking == Some(run) {
                    section.checking = None;
                    let set_up = matches!(&checked, Ok(status) if status.set_up);
                    section.check = Some(checked);
                    if set_up {
                        self.unhide(part);
                    }
                    if part == Part::Service {
                        return self.restart_outdated();
                    }
                }
            }
            Message::Details(part) => {
                let section = self.section_mut(part);
                section.details = !section.details;
            }
            Message::Look(part) => return self.check_part(part),
            Message::SetUp(part) => {
                return Task::batch([
                    Task::done(AppMessage::Show(Screen::Integrations)),
                    self.plan(part),
                ]);
            }
            Message::Planned(part, run, planned) => {
                let section = self.section_mut(part);
                if matches!(section.setup, Setup::Planning(planning) if planning == run) {
                    section.setup = match planned {
                        Ok(plan) => Setup::Planned(plan),
                        Err(err) => Setup::Failed(err),
                    };
                }
            }
            Message::ReplaceStatusLine(replace) => {
                self.replace_status_line = replace;
                if matches!(
                    self.claude_code.setup,
                    Setup::Planning(_) | Setup::Planned(_)
                ) {
                    return self.plan(Part::ClaudeCode);
                }
            }
            Message::Apply(part) => return self.apply(part),
            Message::Applied(part, outcome) => {
                self.section_mut(part).setup = match outcome {
                    Ok(said) if said.warnings.is_empty() => Setup::Done(said.last),
                    Ok(said) => Setup::Warned {
                        said: said.last,
                        warnings: said.warnings,
                    },
                    Err(err) => Setup::Failed(err),
                };
                // A restart this install held back goes now. The server may answer only
                // since this install: who is paired is asked again.
                return Task::batch([
                    self.check_part(part),
                    self.restart_outdated(),
                    self.read_paired(),
                ]);
            }
            Message::Close(part) => {
                let section = self.section_mut(part);
                if !section.is_applying() {
                    section.setup = Setup::Closed;
                }
                return self.restart_outdated();
            }
            Message::Hide(part) => {
                if !self.hidden.contains(&part) {
                    self.hidden.push(part);
                    self.keep_hidden();
                }
                return self.show(Toast::Hidden);
            }
            Message::ToastGone(run) => {
                if matches!(self.toast, Some((shown, _)) if shown == run) {
                    self.toast = None;
                }
            }
            Message::Remove => return self.plan_removal(),
            Message::RemovalPlanned(run, planned) => {
                if matches!(self.removal, Setup::Planning(planning) if planning == run) {
                    self.removal = match planned {
                        Ok(plan) => Setup::Planned(plan),
                        Err(err) => Setup::Failed(err),
                    };
                }
            }
            // Kept as it is while something applies: the plan shown could not follow it.
            Message::DeleteData(_) if self.is_applying() => {}
            Message::DeleteData(delete) => {
                self.delete_data = delete;
                if matches!(self.removal, Setup::Planning(_) | Setup::Planned(_)) {
                    return self.plan_removal();
                }
            }
            Message::ApplyRemoval => return self.apply_removal(),
            Message::Removed(Ok(said)) => self.removal = Setup::Done(said),
            Message::Removed(Err(err)) => {
                self.removal = Setup::Failed(err);
                // Part of it may be gone: the sections show what is left.
                return self.check();
            }
            Message::CloseRemoval => {
                if !matches!(self.removal, Setup::Applying) {
                    self.removal = Setup::Closed;
                }
                return self.restart_outdated();
            }
            Message::Pair => {
                let run = self.next_run();
                self.pairing = Pairing::Asking(run);
                return Task::perform(link::pair_code(self.data.clone()), move |code| {
                    AppMessage::Integrations(Message::Paired(run, code))
                });
            }
            Message::Paired(run, code) => {
                if matches!(self.pairing, Pairing::Asking(asking) if asking == run) {
                    self.pairing = match code {
                        Ok(code) => Pairing::Code(code, Instant::now(), now()),
                        Err(err) => Pairing::Failed(err),
                    };
                }
            }
            Message::CopyCode => {
                // The view shows an expired code as gone only at its next second.
                if self.code_live()
                    && let Pairing::Code(code, ..) = &self.pairing
                {
                    let copy = iced::clipboard::write(code.code.clone());
                    return Task::batch([copy, self.show(Toast::Copied)]);
                }
            }
            Message::Pairings(paired) => {
                self.reading_paired = false;
                // A pairing made since the code came used it up: the server keeps one
                // code, which works once, and stamps a pairing with this machine's clock.
                if let (Pairing::Code(_, _, since), Ok(paired)) = (&self.pairing, &paired)
                    && paired.iter().any(|extension| extension.paired_at >= *since)
                {
                    self.pairing = Pairing::None;
                }
                self.paired = Some(paired);
            }
        }
        Task::none()
    }

    /// A part the user closed in the banner while it waited to be set up: set up now, it
    /// has its band again the next time it is not.
    fn unhide(&mut self, part: Part) {
        if self.hidden.contains(&part) {
            self.hidden.retain(|&hidden| hidden != part);
            self.keep_hidden();
        }
    }

    fn keep_hidden(&self) {
        let keys: Vec<&str> = self.hidden.iter().map(|part| part.key()).collect();
        prefs::keep_hidden_banners(&self.data, &keys);
    }

    fn removal_args(&self, extra: &[&'static str]) -> Vec<&'static str> {
        let mut args = REMOVAL.to_vec();
        args.extend_from_slice(extra);
        if self.delete_data {
            args.push("--delete-data");
        }
        args
    }

    fn plan_removal(&mut self) -> Task<AppMessage> {
        // Not beside an install, which would put back what the removal takes.
        if self.is_applying() {
            return Task::none();
        }
        let host = match &self.host {
            Ok(host) => host.clone(),
            Err(err) => {
                self.removal = Setup::Failed(err.clone());
                return Task::none();
            }
        };
        let run = self.next_run();
        self.removal = Setup::Planning(run);
        let args = self.removal_args(&["--dry-run", "--json"]);
        Task::perform(host::run(host, args, READ_LIMIT), move |outcome| {
            let planned = read(outcome, |json| serde_json::from_slice(json));
            AppMessage::Integrations(Message::RemovalPlanned(run, planned))
        })
    }

    /// Works the changes out again, as [`Self::apply`] does.
    fn apply_removal(&mut self) -> Task<AppMessage> {
        let (Setup::Planned(_), Ok(host)) = (&self.removal, self.host.clone()) else {
            return Task::none();
        };
        if self.is_applying() {
            return Task::none();
        }
        self.removal = Setup::Applying;
        let args = self.removal_args(&["--yes"]);
        Task::perform(host::run(host, args, APPLY_LIMIT), |outcome| {
            AppMessage::Integrations(Message::Removed(last_word(outcome)))
        })
    }

    fn next_run(&mut self) -> Run {
        self.runs += 1;
        self.runs
    }

    /// Shows the toast in place of the one shown, for its time.
    fn show(&mut self, toast: Toast) -> Task<AppMessage> {
        let run = self.next_run();
        self.toast = Some((run, toast));
        // In a block, so that the timer is made where the task runs, on Iced's runtime.
        let wait = async { tokio::time::sleep(TOAST_FOR).await };
        Task::perform(wait, move |()| {
            AppMessage::Integrations(Message::ToastGone(run))
        })
    }

    fn plan(&mut self, part: Part) -> Task<AppMessage> {
        if self.section(part).is_applying() {
            return Task::none();
        }
        let host = match &self.host {
            Ok(host) => host.clone(),
            Err(err) => {
                self.section_mut(part).setup = Setup::Failed(err.clone());
                return Task::none();
            }
        };
        let run = self.next_run();
        self.section_mut(part).setup = Setup::Planning(run);
        let args = part.install_args(&["--dry-run", "--json"], self.replace_status_line);
        Task::perform(host::run(host, args, READ_LIMIT), move |outcome| {
            let planned = read(outcome, |json| serde_json::from_slice(json));
            AppMessage::Integrations(Message::Planned(part, run, planned))
        })
    }

    /// Makes the changes. The install works them out again, so a change made elsewhere
    /// since they were shown is taken into account rather than undone.
    fn apply(&mut self, part: Part) -> Task<AppMessage> {
        let (Setup::Planned(_), Ok(host)) = (&self.section(part).setup, self.host.clone()) else {
            return Task::none();
        };
        if self.is_applying() {
            return Task::none();
        }
        self.section_mut(part).setup = Setup::Applying;
        let args = part.install_args(&["--yes"], self.replace_status_line);
        Task::perform(host::run(host, args, APPLY_LIMIT), move |outcome| {
            AppMessage::Integrations(Message::Applied(part, said(outcome)))
        })
    }

    /// Restarts the service's server of another version, which is all that is left to set
    /// up then, once and without asking: the user set the service up, and the app may not
    /// work with a server older than itself. Held back while the user works on a part or
    /// on the removal.
    fn restart_outdated(&mut self) -> Task<AppMessage> {
        let Ok(host) = self.host.clone() else {
            return Task::none();
        };
        if !self.service.is_outdated()
            || self.restarted_outdated
            || self.is_applying()
            || !matches!(self.service.setup, Setup::Closed)
            || !matches!(self.removal, Setup::Closed)
        {
            return Task::none();
        }
        self.restarted_outdated = true;
        self.service.setup = Setup::Applying;
        let args = Part::Service.install_args(&["--yes"], false);
        Task::perform(host::run(host, args, APPLY_LIMIT), |outcome| {
            AppMessage::Integrations(Message::Applied(Part::Service, said(outcome)))
        })
    }

    /// A pairing code is shown that has not expired yet.
    pub(crate) fn code_live(&self) -> bool {
        matches!(&self.pairing, Pairing::Code(code, issued, _)
            if issued.elapsed() < Duration::from_secs(code.expires_in))
    }

    /// Shown above the other screens while a part is not set up: a band for each part the
    /// user did not close, with a line between two, so that each reads with its own button.
    pub(crate) fn banner(&self, t: T) -> Option<Element<'_, AppMessage>> {
        let mut banner = Column::new();
        let mut any = false;
        for part in PARTS {
            let section = self.section(part);
            if !section.wants_setup() || section.is_applying() || self.hidden.contains(&part) {
                continue;
            }
            let Some(says) = part.banner_text(section.is_outdated()) else {
                continue;
            };
            let told = match &section.check {
                Some(Ok(Status {
                    service: Some(service),
                    ..
                })) => service.banner(),
                _ => (says, Some(section.set_up_label())),
            };
            let (says, press) = match told {
                (says, Some(label)) => (
                    says,
                    action(t, label, Weight::Small, Some(Message::SetUp(part))),
                ),
                // Nothing to press here: the view says why.
                (says, None) => (
                    says,
                    button(ui::small_label(t, "Details"))
                        .padding(ui::button_padding(t, true))
                        .style(t.quiet())
                        .on_press(AppMessage::Show(Screen::Integrations))
                        .into(),
                ),
            };
            if std::mem::replace(&mut any, true) {
                banner = banner.push(
                    container(space())
                        .height(1)
                        .width(Length::Fill)
                        .style(move |_| theme::fill(t.ask_line, 0.0)),
                );
            }
            let hide = button(ui::icon(Icon::Close, 15.0))
                .padding([4.0, 7.0])
                .style(t.ghost())
                .on_press(AppMessage::Integrations(Message::Hide(part)));
            banner = banner.push(
                container(
                    row![ui::alert(t, says, t.ask), space::horizontal(), press, hide]
                        .spacing(SPACING)
                        .align_y(Alignment::Center),
                )
                .padding([6.0, ui::gutter(t)])
                .width(Length::Fill)
                .style(move |_| theme::fill(t.ask_tint, 0.0)),
            );
        }
        any.then(|| banner.into())
    }

    /// Said for a moment after a band of the banner was closed or the code was copied.
    /// Roll call names this view Setup.
    pub(crate) fn toast(&self, t: T) -> Option<Element<'_, AppMessage>> {
        let (_, toast) = self.toast?;
        Some(ui::toast(
            t,
            match (toast, t.layout) {
                (Toast::Hidden, Layout::Lanes) => "Hidden. You can still find it in Integrations.",
                (Toast::Hidden, Layout::RollCall) => "Hidden. You can still find it in Setup.",
                (Toast::Copied, _) => "Code copied to the clipboard.",
            },
        ))
    }

    /// All parts in a word, for where the view is only named.
    pub(crate) fn standing(&self) -> Standing {
        let sections = PARTS.map(|part| self.section(part));
        if sections.iter().any(|section| section.wants_setup()) {
            Standing::Wanted
        } else if sections.iter().any(|section| section.check.is_none()) {
            Standing::Checking
        } else if sections
            .iter()
            .any(|section| matches!(section.check, Some(Err(_))))
        {
            Standing::Unknown
        } else {
            Standing::SetUp
        }
    }

    pub(crate) fn view(&self, t: T) -> Element<'_, AppMessage> {
        let checking = PARTS
            .iter()
            .any(|&part| self.section(part).checking.is_some());
        let mut page = Column::new().spacing(SPACING * 1.5).push(
            row![
                ui::body(t, "What Tasket is connected to on this computer.").color(t.muted),
                space::horizontal(),
                action(
                    t,
                    "Check again",
                    Weight::Small,
                    (!checking).then_some(Message::Check)
                ),
            ]
            .align_y(Alignment::Center),
        );
        // Tasket's own two come first, on a tint: the server everything talks to, and the
        // pairing that lets an extension talk to it. What Tasket works with follows.
        // Pairing is there also with no browser set up: an extension loaded unpacked, in
        // any browser, pairs the same way.
        page = page
            .push(boxed(t, Ground::Own, self.section_view(t, Part::Service)))
            .push(boxed(t, Ground::Own, self.pairing_view(t)));
        let (lacking, here): (Vec<Part>, Vec<Part>) = PARTS
            .into_iter()
            .filter(|&part| part != Part::Service)
            .partition(|&part| self.section(part).is_lacking());
        for part in here {
            page = page.push(boxed(t, Ground::Plain, self.section_view(t, part)));
        }
        page = page
            .push(boxed(t, Ground::Plain, self.lacking_view(t, &lacking)))
            .push(boxed(t, Ground::Danger, self.removal_view(t)));
        scrollable(
            container(container(page).max_width(780))
                .padding(Padding::from([4.0, ui::gutter(t)]).bottom(24))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .into()
    }

    fn removal_view(&self, t: T) -> Element<'_, AppMessage> {
        // Nothing starts beside an install or the removal itself.
        let idle = !self.is_applying();
        let close = |label| action(t, label, Weight::Quiet, Some(Message::CloseRemoval));
        let mut column = Column::new()
            .spacing(SPACING)
            .push(heading(t, "Remove Tasket from this computer"))
            .push(ui::body(
                t,
                if in_flatpak() {
                    "Takes Tasket out of Chrome, Brave, Claude Code and Codex, stops the \
                     server and its start at login, and removes the tasket this app put on the \
                     computer. The app itself goes after that."
                } else {
                    "Takes Tasket out of Chrome, Brave, Claude Code and Codex, and stops the \
                     server and its start at login."
                },
            ));
        match &self.removal {
            // Once done, removed_view takes the window's place. A removal warns of nothing.
            Setup::Done(_) | Setup::Warned { .. } => {}
            Setup::Closed => {
                column = column.push(action(
                    t,
                    "Remove...",
                    Weight::Danger,
                    idle.then_some(Message::Remove),
                ));
            }
            Setup::Planning(_) => column = column.push(muted(t, "Working out the changes...")),
            Setup::Planned(plan) => {
                let remove = action(
                    t,
                    "Remove",
                    Weight::Danger,
                    (idle && !plan.changes.is_empty()).then_some(Message::ApplyRemoval),
                );
                column =
                    column
                        .push(plan_view(t, plan))
                        .push(
                            checkbox(self.delete_data)
                                .icon(ui::tick())
                                .label("Also delete every task, comment and attachment")
                                .text_size(t.size.body)
                                .on_toggle_maybe(idle.then_some(|on| {
                                    AppMessage::Integrations(Message::DeleteData(on))
                                })),
                        )
                        .push(row![remove, close("Cancel")].spacing(SPACING));
            }
            Setup::Applying => column = column.push(muted(t, "Removing...")),
            Setup::Failed(err) => {
                let again = action(
                    t,
                    "Try again",
                    Weight::Quiet,
                    idle.then_some(Message::Remove),
                );
                column = column
                    .push(ui::alert(t, sentence(err), t.danger))
                    .push(row![again, close("Close")].spacing(SPACING));
            }
        }
        column.into()
    }

    /// What the app shows once Tasket is removed, in place of everything else.
    pub(crate) fn removed_view(&self, t: T) -> Option<Element<'_, AppMessage>> {
        let Setup::Done(said) = &self.removal else {
            return None;
        };
        let mut page = Column::new()
            .spacing(SPACING)
            .push(heading(t, "Tasket is removed from this computer"))
            .push(ui::body(t, said.as_str()));
        if in_flatpak() {
            page = page
                .push(ui::body(
                    t,
                    "Remove the app itself in the Software app, or with:",
                ))
                .push(
                    text(format!("flatpak uninstall {APP_ID}"))
                        .size(t.size.small)
                        .font(MONO)
                        .color(t.ink),
                );
        }
        page = page.push(
            button(ui::label(t, "Quit"))
                .padding(ui::button_padding(t, false))
                .style(t.primary())
                .on_press(AppMessage::Quit),
        );
        Some(container(page).padding(ui::gutter(t)).into())
    }

    fn section_view(&self, t: T, part: Part) -> Element<'_, AppMessage> {
        let section = self.section(part);
        let mut title = row![heading(t, part.title())]
            .spacing(SPACING)
            .align_y(Alignment::Center);
        let mut column = Column::new().spacing(SPACING);
        match &section.check {
            None => column = column.push(title).push(muted(t, "Checking...")),
            Some(Err(err)) => {
                title = title.push(ui::chip(t, "check failed", Chip::Flag));
                column = column.push(title).push(ui::alert(
                    t,
                    format!("The check failed: {}", sentence(err)),
                    t.danger,
                ));
            }
            Some(Ok(status)) => {
                let told = status.told(part);
                for (label, kind) in told.pills {
                    title = title.push(ui::chip(t, label, kind));
                }
                if !status.lines.is_empty() {
                    let label = if section.details {
                        "Hide details"
                    } else {
                        "Details"
                    };
                    title = title.push(space::horizontal()).push(
                        button(ui::small_label(t, label))
                            .padding(ui::button_padding(t, true))
                            .style(t.ghost())
                            .on_press(AppMessage::Integrations(Message::Details(part))),
                    );
                }
                column = column.push(title).push(ui::body(t, told.says));
                if section.details {
                    column = column.push(details(t, &status.lines));
                }
                let blocked = status
                    .service
                    .as_ref()
                    .and_then(|service| service.blocked.as_deref());
                match (told.offer, blocked) {
                    (Some(label), None) if matches!(section.setup, Setup::Closed) => {
                        if let Some(warns) = told.warns {
                            column = column.push(
                                container(ui::alert(t, warns, t.ask))
                                    .padding([8.0, 12.0])
                                    .width(Length::Fill)
                                    .style(move |_| theme::fill(t.ask_tint, t.panel_radius)),
                            );
                        }
                        column =
                            column.push(action(t, label, Weight::Main, Some(Message::SetUp(part))));
                    }
                    (Some(_), Some(why)) => {
                        column = column.push(muted(
                            t,
                            format!("This Tasket cannot set it up: {}", sentence(why)),
                        ));
                    }
                    _ => {}
                }
            }
        }
        if !matches!(section.setup, Setup::Closed) {
            column = column.push(self.setup_view(t, part));
        }
        column.into()
    }

    /// What Tasket could work with and did not find here, each with a way to look again:
    /// a check is a moment's work, and the user may have just installed one.
    fn lacking_view(&self, t: T, lacking: &[Part]) -> Element<'_, AppMessage> {
        let mut column = Column::new()
            .spacing(SPACING * 1.5)
            .push(heading(t, "Not on this computer"));
        for &part in lacking {
            let looking = self.section(part).checking.is_some();
            let look = action(
                t,
                if looking { "Looking..." } else { "Look again" },
                Weight::Small,
                (!looking).then_some(Message::Look(part)),
            );
            column = column.push(lacking_row(
                t,
                part.title(),
                "not found",
                format!("{} was not found on this computer.", part.target()),
                Some(look),
            ));
        }
        // No part yet: a release Firefox installs only an extension Mozilla signed.
        column
            .push(lacking_row(
                t,
                "Firefox extension",
                "not available yet",
                "Tasket's extension is built for Firefox too, but not released for it yet."
                    .to_owned(),
                None,
            ))
            .into()
    }

    fn setup_view(&self, t: T, part: Part) -> Element<'_, AppMessage> {
        let close = |label| action(t, label, Weight::Quiet, Some(Message::Close(part)));
        let mut panel = Column::new().spacing(SPACING);
        match &self.section(part).setup {
            Setup::Closed => {}
            Setup::Planning(_) => panel = panel.push(muted(t, "Working out the changes...")),
            Setup::Planned(plan) => {
                panel = panel.push(plan_view(t, plan));
                // Also once ticked, when the plan lists the status line as a change.
                if part == Part::ClaudeCode
                    && (self.replace_status_line
                        || plan.skipped.iter().any(|skip| skip.status_line_taken))
                {
                    panel = panel.push(
                        checkbox(self.replace_status_line)
                            .icon(ui::tick())
                            .label("Replace the other tool's status line with Tasket's")
                            .text_size(t.size.body)
                            .on_toggle(|on| {
                                AppMessage::Integrations(Message::ReplaceStatusLine(on))
                            }),
                    );
                }
                // One change at a time, the removal included.
                let apply = action(
                    t,
                    "Apply",
                    Weight::Main,
                    (!self.is_applying() && !plan.changes.is_empty())
                        .then_some(Message::Apply(part)),
                );
                panel = panel.push(row![apply, close("Cancel")].spacing(SPACING));
            }
            Setup::Applying => panel = panel.push(muted(t, "Setting up...")),
            Setup::Done(said) => {
                panel = panel
                    .push(ui::alert(t, said.as_str(), t.done))
                    .push(close("Close"));
            }
            // The next plan holds what was not done again.
            Setup::Warned { said, warnings } => {
                let again = action(t, "Try again", Weight::Quiet, Some(Message::SetUp(part)));
                panel = panel.push(ui::body(t, said.as_str()));
                for warning in warnings {
                    panel = panel.push(ui::alert(t, sentence(warning), t.ask));
                }
                panel = panel.push(row![again, close("Close")].spacing(SPACING));
            }
            Setup::Failed(err) => {
                let again = action(t, "Try again", Weight::Quiet, Some(Message::SetUp(part)));
                panel = panel
                    .push(ui::alert(t, sentence(err), t.danger))
                    .push(row![again, close("Close")].spacing(SPACING));
            }
        }
        panel.into()
    }
}

impl State {
    /// A code for the extension's options page, which opens by itself when the browser
    /// installs the extension. Also for a development build loaded unpacked.
    fn pairing_view(&self, t: T) -> Element<'_, AppMessage> {
        let asking = matches!(self.pairing, Pairing::Asking(_));
        let pair = action(t, "Pair", Weight::Small, (!asking).then_some(Message::Pair));
        let mut column = Column::new()
            .spacing(SPACING)
            .push(heading(t, "Pair browser extension"));
        let mut offer = "Pair the extension with this computer's Tasket:";
        match &self.paired {
            None => {}
            Some(Err(err)) => {
                column = column.push(muted(
                    t,
                    format!(
                        "Which extensions are paired is not known: {}",
                        sentence(err)
                    ),
                ));
            }
            Some(Ok(paired)) if paired.is_empty() => {
                column = column.push(muted(t, "No extension is paired yet."));
            }
            Some(Ok(paired)) => {
                offer = "Pair another profile or browser:";
                for extension in paired {
                    column = column.push(ui::body(t, paired_line(extension)));
                }
            }
        }
        column = column.push(
            row![ui::body(t, offer), pair]
                .spacing(SPACING)
                .align_y(Alignment::Center),
        );
        match &self.pairing {
            Pairing::None | Pairing::Asking(_) => {}
            // Drawn again each second while the code is live: see `code_live`.
            Pairing::Code(code, issued, _)
                if issued.elapsed() >= Duration::from_secs(code.expires_in) =>
            {
                column = column.push(muted(t, "The code has expired: Pair gives a new one."));
            }
            Pairing::Code(code, ..) => {
                let copy = button(text(&code.code).size(t.size.lead).font(MONO).color(t.ink))
                    .padding([2.0, 8.0])
                    .style(t.quiet())
                    .on_press(AppMessage::Integrations(Message::CopyCode));
                let told = text(format!(
                    "In the Tasket extension's options, enter port {} and this code:",
                    code.port
                ))
                .size(t.size.lead)
                .font(MEDIUM)
                .color(t.ink);
                column = column
                    .push(
                        container(Column::new().push(told).push(copy).spacing(6))
                            .padding([9.0, 12.0])
                            .style(move |_| theme::fill(t.paper, t.panel_radius)),
                    )
                    .push(muted(
                        t,
                        format!(
                            "Click the code to copy it. The options open when the extension is \
                             installed; later, right-click Tasket's icon and choose Options. Each \
                             profile pairs with its own code: Pair gives a new one, which works \
                             once, within {} minutes.",
                            code.expires_in.div_ceil(60)
                        ),
                    ));
            }
            Pairing::Failed(err) => {
                column = column.push(ui::alert(
                    t,
                    format!("No code: {}", sentence(err)),
                    t.danger,
                ));
            }
        }
        column.into()
    }
}

/// How much a button of this view weighs.
#[derive(Clone, Copy)]
enum Weight {
    Main,
    Quiet,
    /// Quiet, and small: beside a line of text.
    Small,
    Danger,
}

fn action<'a>(
    t: T,
    label: &'a str,
    weight: Weight,
    press: Option<Message>,
) -> Element<'a, AppMessage> {
    let small = matches!(weight, Weight::Small);
    let button = button(if small {
        ui::small_label(t, label)
    } else {
        ui::label(t, label)
    })
    .padding(ui::button_padding(t, small))
    .on_press_maybe(press.map(AppMessage::Integrations));
    match weight {
        Weight::Main => button.style(t.primary()),
        Weight::Quiet | Weight::Small => button.style(t.quiet()),
        Weight::Danger => button.style(t.dangerous()),
    }
    .into()
}

/// What the check printed, for when the words above it do not say enough.
fn details<'a>(t: T, lines: &'a [String]) -> Element<'a, AppMessage> {
    let mut column = Column::new().spacing(2);
    for line in lines {
        column = column.push(
            text(line.as_str())
                .size(t.size.small)
                .font(MONO)
                .color(t.muted),
        );
    }
    column.into()
}

/// What a box of the page stands on.
#[derive(Clone, Copy)]
enum Ground {
    /// Tasket's own parts, told apart from what it works with.
    Own,
    Plain,
    /// The removal, which is not one to press in passing.
    Danger,
}

fn boxed<'a>(t: T, ground: Ground, content: Element<'a, AppMessage>) -> Element<'a, AppMessage> {
    let (fill, line) = match ground {
        Ground::Own => (t.accent_tint, t.accent_line),
        Ground::Plain => (t.paper, t.line),
        Ground::Danger => (
            theme::mix(t.danger, t.paper, 0.92),
            theme::mix(t.danger, t.paper, 0.7),
        ),
    };
    container(content)
        .padding(16)
        .width(Length::Fill)
        .style(move |_| theme::outline(fill, line, 1.0, t.panel_radius))
        .into()
}

/// One of what was not found: quieter than a section, as there is nothing to do with it
/// but look again.
fn lacking_row<'a>(
    t: T,
    title: &'a str,
    pill: &'a str,
    says: String,
    look: Option<Element<'a, AppMessage>>,
) -> Element<'a, AppMessage> {
    let mut line = row![
        ui::body(t, title).font(MEDIUM),
        ui::chip(t, pill, Chip::Plain),
        space::horizontal(),
    ]
    .spacing(SPACING)
    .align_y(Alignment::Center);
    if let Some(look) = look {
        line = line.push(look);
    }
    Column::new()
        .spacing(2)
        .push(line)
        .push(muted(t, says))
        .into()
}

/// One paired extension. Every profile of every browser that installs the released
/// extension pairs under the same origin; a build loaded unpacked has an id of its own.
fn paired_line(extension: &PairedExtension) -> String {
    let when = ago(extension.paired_at);
    if extension.origin.strip_prefix("chrome-extension://") == Some(EXTENSION_ID) {
        format!("Paired {when}: the extension the browsers install")
    } else {
        format!("Paired {when}: another build, {}", extension.origin)
    }
}

/// The changes of a dry run, what it leaves alone, and why that falls short.
fn plan_view(t: T, plan: &PlanSummary) -> Column<'_, AppMessage> {
    let mut panel = Column::new().spacing(SPACING);
    if plan.changes.is_empty() {
        panel = panel.push(ui::body(t, "Nothing to change."));
    } else {
        panel = panel.push(ui::body(t, "Changes:").font(MEDIUM));
        for (at, change) in plan.changes.iter().enumerate() {
            panel = panel.push(ui::body(t, format!("{}. {change}", at + 1)));
        }
    }
    if !plan.skipped.is_empty() {
        panel = panel.push(ui::body(t, "Left alone:").font(MEDIUM));
        for skip in &plan.skipped {
            let line = ui::body(t, format!("- {}", skip.text));
            panel = panel.push(if skip.blocking {
                line.color(t.ask)
            } else {
                line
            });
        }
    }
    if let Some(why) = &plan.shortfall {
        panel = panel.push(ui::alert(t, sentence(why), t.ask));
    }
    panel
}

/// The last line an install or removal printed, or why it failed.
fn last_word(outcome: Result<Output, String>) -> Result<String, String> {
    outcome.and_then(|output| {
        if output.status.success() {
            let said = String::from_utf8_lossy(&output.stdout);
            Ok(said.lines().last().unwrap_or("Done.").to_owned())
        } else {
            Err(host::complaint(&output))
        }
    })
}

fn said(outcome: Result<Output, String>) -> Result<Said, String> {
    let warnings = outcome.as_ref().map(host::warnings).unwrap_or_default();
    last_word(outcome).map(|last| Said { last, warnings })
}

/// A clause of the CLI's, which starts in lower case after its `tasket: `, as a sentence.
fn sentence(clause: &str) -> String {
    if clause.is_empty() {
        return String::new();
    }
    let mut chars = clause.chars();
    let mut sentence: String = chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect();
    sentence.push_str(chars.as_str());
    if !sentence.ends_with(['.', '!', '?']) {
        sentence.push('.');
    }
    sentence
}

/// The JSON a `tasket` printed, or why there is none. A check that finds something not set
/// up exits with 1 and prints its JSON all the same.
fn read<T>(
    outcome: Result<Output, String>,
    parse: impl FnOnce(&[u8]) -> serde_json::Result<T>,
) -> Result<T, String> {
    let output = outcome?;
    match parse(&output.stdout) {
        Ok(parsed) => Ok(parsed),
        Err(_) if !output.status.success() => Err(host::complaint(&output)),
        Err(err) => Err(format!(
            "tasket printed something this app cannot read ({err}); is it of another version?"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::sentence;

    #[test]
    fn a_clause_of_the_cli_reads_as_a_sentence() {
        assert_eq!(
            sentence("the service is installed but does not run the server"),
            "The service is installed but does not run the server."
        );
        assert_eq!(sentence("Tasket is not set up."), "Tasket is not set up.");
        assert_eq!(sentence(""), "");
    }
}

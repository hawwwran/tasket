//! The integrations view (plan section 10, Integrations): whether the server starts at
//! login, whether Tasket is set up for Claude Code and for Codex, and whether Chrome and
//! Brave install the extension, and setting each up. The host's `tasket` checks and installs,
//! so the app does exactly what `tasket service install`, `tasket install` and `tasket
//! extension install` do in a terminal; the app shows the JSON they print. The extension
//! is then paired with a code from the server, as `tasket pair` shows it, and the view
//! lists the extensions the server holds as paired: the check reads files, and a browser
//! run with a user data dir of its own keeps the extension where no check looks. Below
//! them, *Remove Tasket from this computer* runs `tasket uninstall everything` the same
//! way.
//!
//! After an update of the app the host's `tasket` is the new one while the service's
//! server still runs the old: the app restarts it once by itself (plan, Phase 3b,
//! Updates). A Claude Code plugin of the old version, or Codex entries not as this app
//! writes them, wait for the user, in the banner.

use std::process::Output;
use std::time::{Duration, Instant};

use iced::widget::{Column, button, checkbox, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length, Padding, Task};
use tasket_install::{CheckSummary, ClientSummary, ExtensionSummary, PlanSummary, ServiceSummary};
use tasket_types::paths::{DataDir, in_flatpak};
use tasket_types::{APP_ID, EXTENSION_ID, Millis, PairCode, Pairing as PairedExtension};

use crate::app::{Message as AppMessage, Screen};
use crate::host::{self, Host};
use crate::link;
use crate::theme::{self, MEDIUM, MONO, T};
use crate::ui::{self, Chip, SPACING, ago, heading, muted, now};

#[derive(Debug)]
pub(crate) struct State {
    /// The host's `tasket`, or why there is none.
    host: Result<Host, String>,
    /// Where the server that gives pairing codes is found.
    data: DataDir,
    service: Section,
    claude_code: Section,
    codex: Section,
    extension: Section,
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
    runs: Run,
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
    Extension,
}

const PARTS: [Part; 4] = [
    Part::Service,
    Part::ClaudeCode,
    Part::Codex,
    Part::Extension,
];
/// The parts one `tasket install --check` reports on, so one run checks them all.
const CLIENTS: [Part; 2] = [Part::ClaudeCode, Part::Codex];

#[derive(Debug)]
struct Section {
    check: Option<Result<Status, String>>,
    /// The latest check under way. A result of an earlier one is dropped.
    checking: Option<Run>,
    setup: Setup,
}

/// A check's outcome, whichever part it is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Status {
    /// On this machine at all: Claude Code may not be.
    present: bool,
    set_up: bool,
    /// Set up but for the version, as an update of the app leaves it.
    outdated: bool,
    /// What the check prints in a terminal.
    lines: Vec<String>,
}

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
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    /// Checks every part.
    Check,
    Checked(Part, Run, Result<Status, String>),
    /// Works out the changes and shows them, which Apply then makes.
    SetUp(Part),
    Planned(Part, Run, Result<PlanSummary, String>),
    ReplaceStatusLine(bool),
    Apply(Part),
    Applied(Part, Result<String, String>),
    Close(Part),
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
    /// The extensions the server holds as paired.
    Pairings(Result<Vec<PairedExtension>, String>),
}

/// For a check and a dry run, which read a few files and ask systemd or `claude`.
const READ_LIMIT: Duration = Duration::from_secs(60);
/// For an install, which may run `claude plugin install` in each config dir.
const APPLY_LIMIT: Duration = Duration::from_secs(300);

const REMOVAL: [&str; 2] = ["uninstall", "everything"];

impl Part {
    fn title(self) -> &'static str {
        match self {
            Self::Service => "Server at login",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Extension => "Browser extension",
        }
    }

    /// What the banner says while the part is not set up. The banner asks for what Tasket
    /// needs. The extension is for those who file tasks from a page, so the Integrations
    /// view offers it and the banner does not.
    fn banner_text(self, outdated: bool) -> Option<&'static str> {
        Some(match (self, outdated) {
            (Self::Service, false) => "The server at login is not set up yet.",
            (Self::Service, true) => "The server runs another version of Tasket than this app.",
            (Self::ClaudeCode, false) => "Tasket is not set up for Claude Code yet.",
            (Self::ClaudeCode, true) => {
                "Claude Code has Tasket's plugin of another version than this app."
            }
            (Self::Codex, false) => "Tasket is not set up for Codex yet.",
            (Self::Codex, true) => "Codex has Tasket's entries, but not as this app writes them.",
            (Self::Extension, _) => return None,
        })
    }

    fn check_args(self) -> Vec<&'static str> {
        match self {
            Self::Service => vec!["service", "status", "--json"],
            Self::ClaudeCode | Self::Codex => vec!["install", "--check", "--json"],
            Self::Extension => vec!["extension", "status", "--json"],
        }
    }

    fn install_args(self, extra: &[&'static str], replace_status_line: bool) -> Vec<&'static str> {
        let mut args = match self {
            Self::Service => vec!["service", "install"],
            Self::ClaudeCode => vec!["install", "claude-code"],
            Self::Codex => vec!["install", "codex"],
            Self::Extension => vec!["extension", "install"],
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
            Self::Extension => serde_json::from_slice::<ExtensionSummary>(json)?.into(),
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
        }
    }
}

impl From<ExtensionSummary> for Status {
    fn from(extension: ExtensionSummary) -> Self {
        Self {
            present: extension.present,
            set_up: extension.set_up,
            outdated: false,
            lines: extension.lines,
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
        }
    }
}

impl Section {
    fn new() -> Self {
        Self {
            check: None,
            checking: None,
            setup: Setup::Closed,
        }
    }

    fn is_applying(&self) -> bool {
        matches!(self.setup, Setup::Applying)
    }

    /// On this machine and not set up, as far as the last check could tell.
    fn wants_setup(&self) -> bool {
        matches!(&self.check, Some(Ok(status)) if status.present && !status.set_up)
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
        Self {
            host,
            data,
            service: Section::new(),
            claude_code: Section::new(),
            codex: Section::new(),
            extension: Section::new(),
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
            Part::Extension => &self.extension,
        }
    }

    fn section_mut(&mut self, part: Part) -> &mut Section {
        match part {
            Part::Service => &mut self.service,
            Part::ClaudeCode => &mut self.claude_code,
            Part::Codex => &mut self.codex,
            Part::Extension => &mut self.extension,
        }
    }

    /// Checks every part, the clients in one run, and asks which extensions are paired.
    pub(crate) fn check(&mut self) -> Task<AppMessage> {
        let parts = PARTS.into_iter().filter(|part| *part != Part::Codex);
        let mut checks: Vec<_> = parts.map(|part| self.check_part(part)).collect();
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

    /// Starts a check: of a client, of both, which one run of `tasket install --check`
    /// reports on. One started earlier still runs, and its result is dropped. None starts
    /// during an install, which would show it half done; the install checks after.
    fn check_part(&mut self, part: Part) -> Task<AppMessage> {
        let parts: &[Part] = if CLIENTS.contains(&part) {
            &CLIENTS
        } else {
            &[part]
        };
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
                    section.check = Some(checked);
                    if part == Part::Service {
                        return self.restart_outdated();
                    }
                }
            }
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
                    Ok(said) => Setup::Done(said),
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
            AppMessage::Integrations(Message::Applied(part, last_word(outcome)))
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
            AppMessage::Integrations(Message::Applied(Part::Service, last_word(outcome)))
        })
    }

    /// A pairing code is shown that has not expired yet.
    pub(crate) fn code_live(&self) -> bool {
        matches!(&self.pairing, Pairing::Code(code, issued, _)
            if issued.elapsed() < Duration::from_secs(code.expires_in))
    }

    /// Shown above the other screens while a part is not set up.
    pub(crate) fn banner(&self, t: T) -> Option<Element<'_, AppMessage>> {
        let mut banner = Column::new().spacing(6);
        let mut any = false;
        for part in PARTS {
            let section = self.section(part);
            if !section.wants_setup() || section.is_applying() {
                continue;
            }
            let Some(says) = part.banner_text(section.is_outdated()) else {
                continue;
            };
            any = true;
            banner = banner.push(
                row![
                    ui::alert(t, says, t.ask),
                    space::horizontal(),
                    action(
                        t,
                        section.set_up_label(),
                        Weight::Small,
                        Some(Message::SetUp(part))
                    ),
                ]
                .spacing(SPACING)
                .align_y(Alignment::Center),
            );
        }
        any.then(|| {
            container(banner)
                .padding([8.0, ui::gutter(t)])
                .width(Length::Fill)
                .style(move |_| theme::fill(t.ask_tint, 0.0))
                .into()
        })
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
        let mut page = Column::new().spacing(SPACING * 2.5).push(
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
        for part in PARTS {
            page = page.push(self.section_view(t, part)).push(ui::hrule(t));
        }
        page = page.push(self.removal_view(t));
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
            // Once done, removed_view takes the window's place.
            Setup::Done(_) => {}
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
                column = column.push(title).push(ui::alert(
                    t,
                    format!("The check failed: {err}"),
                    t.danger,
                ));
            }
            Some(Ok(status)) => {
                title = title.push(match (status.present, status.set_up) {
                    (_, true) => ui::chip(t, "Set up", Chip::Done),
                    // Codex's entries carry no version: only how they are written differs.
                    (true, false) if status.outdated && part == Part::Codex => {
                        ui::chip(t, "Set up differently", Chip::Ask)
                    }
                    (true, false) if status.outdated => {
                        ui::chip(t, "Set up by another version", Chip::Ask)
                    }
                    (true, false) => ui::chip(t, "Not set up", Chip::Ask),
                    (false, false) => ui::chip(t, "Not on this machine", Chip::Plain),
                });
                column = column.push(title);
                if !status.lines.is_empty() {
                    column = column.push(printed(t, status.lines.iter().map(String::as_str)));
                }
                if section.wants_setup() && matches!(section.setup, Setup::Closed) {
                    column = column.push(action(
                        t,
                        section.set_up_label(),
                        Weight::Main,
                        Some(Message::SetUp(part)),
                    ));
                }
            }
        }
        if part == Part::Extension {
            column = column.push(muted(
                t,
                "Chrome and Brave install it in every profile at their next start, and keep it \
                 up to date.",
            ));
        }
        if !matches!(section.setup, Setup::Closed) {
            column = column.push(self.setup_view(t, part));
        }
        // Pairing needs only the server: also for a development build loaded unpacked, in
        // any browser, and when the check failed.
        if part == Part::Extension {
            column = column.push(self.pairing_view(t));
        }
        column.into()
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
        let mut column = Column::new().spacing(SPACING);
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
                column = column.push(printed(t, paired.iter().map(paired_line)));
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
                column = column
                    .push(
                        container(
                            text(format!(
                                "In the Tasket extension's options, enter port {} and code {}.",
                                code.port, code.code
                            ))
                            .size(t.size.lead)
                            .font(MEDIUM)
                            .color(t.ink),
                        )
                        .padding([9.0, 12.0])
                        .style(move |_| theme::fill(t.accent_tint, t.panel_radius)),
                    )
                    .push(muted(
                        t,
                        format!(
                            "The options open when the extension is installed; later, right-click \
                             Tasket's icon and choose Options. Each profile pairs with its own \
                             code: Pair gives a new one, which works once, within {} minutes.",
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

/// Lines as a terminal prints them.
fn printed<'a>(
    t: T,
    lines: impl IntoIterator<Item = impl text::IntoFragment<'a>>,
) -> Element<'a, AppMessage> {
    let mut column = Column::new().spacing(2);
    for line in lines {
        column = column.push(text(line).size(t.size.small).font(MONO).color(t.ink));
    }
    container(column)
        .padding([8.0, 12.0])
        .width(Length::Fill)
        .style(move |_| theme::fill(t.soft, t.panel_radius))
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

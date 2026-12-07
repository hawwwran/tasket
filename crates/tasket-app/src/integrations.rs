//! The integrations view (plan section 10, Integrations): whether Tasket is set up for
//! Claude Code, and setting it up. The host's `tasket` checks and installs, so the app does
//! exactly what `tasket install` does; the app shows the JSON it prints.

use std::path::PathBuf;
use std::process::Output;
use std::time::Duration;

use iced::widget::{Column, button, checkbox, container, row, scrollable, space, text};
use iced::{Alignment, Element, Font, Length, Task};
use tasket_install::{CheckSummary, PlanSummary};

use crate::app::{Message as AppMessage, Screen};
use crate::host;
use crate::ui::{PADDING, SPACING, heading, muted};

#[derive(Debug)]
pub(crate) struct State {
    tasket: Option<PathBuf>,
    check: Option<Result<CheckSummary, String>>,
    /// The latest check under way. A result of an earlier one is dropped.
    checking: Option<Run>,
    setup: Setup,
    replace_status_line: bool,
    runs: Run,
}

pub(crate) type Run = u64;

#[derive(Debug)]
enum Setup {
    Closed,
    Planning(Run),
    Planned(PlanSummary),
    Applying,
    /// What `tasket install` said last.
    Done(String),
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Check,
    Checked(Run, Result<CheckSummary, String>),
    /// Works out the changes and shows them, which Apply then makes.
    SetUp,
    Planned(Run, Result<PlanSummary, String>),
    ReplaceStatusLine(bool),
    Apply,
    Applied(Result<String, String>),
    Close,
}

const NO_TASKET: &str = "no tasket was found beside this app or on PATH";
/// For the check and the dry run, which read a few files and run `claude plugin list`.
const READ_LIMIT: Duration = Duration::from_secs(60);
/// For an install, which also runs `claude plugin install` in each config dir.
const APPLY_LIMIT: Duration = Duration::from_secs(300);

impl State {
    pub(crate) fn new(tasket: Option<PathBuf>) -> Self {
        Self {
            tasket,
            check: None,
            checking: None,
            setup: Setup::Closed,
            replace_status_line: false,
            runs: 0,
        }
    }

    /// Starts a check. One started earlier still runs, and its result is dropped. None
    /// starts during an install, which would show it half done; the install checks after.
    pub(crate) fn check(&mut self) -> Task<AppMessage> {
        if self.is_applying() {
            return Task::none();
        }
        let Some(tasket) = self.tasket.clone() else {
            self.check = Some(Err(NO_TASKET.into()));
            return Task::none();
        };
        let run = self.next_run();
        self.checking = Some(run);
        let args = vec!["install", "--check", "--json"];
        Task::perform(host::run(tasket, args, READ_LIMIT), move |outcome| {
            let checked = read(outcome, |json| serde_json::from_slice(json));
            AppMessage::Integrations(Message::Checked(run, checked))
        })
    }

    /// An install under way, which closing the window waits for: the app's end would
    /// leave it half done.
    pub(crate) fn is_applying(&self) -> bool {
        matches!(self.setup, Setup::Applying)
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<AppMessage> {
        match message {
            Message::Check => return self.check(),
            Message::Checked(run, checked) => {
                if self.checking == Some(run) {
                    self.checking = None;
                    self.check = Some(checked);
                }
            }
            Message::SetUp => {
                return Task::batch([
                    Task::done(AppMessage::Show(Screen::Integrations)),
                    self.plan(),
                ]);
            }
            Message::Planned(run, planned) => {
                if matches!(self.setup, Setup::Planning(planning) if planning == run) {
                    self.setup = match planned {
                        Ok(plan) => Setup::Planned(plan),
                        Err(err) => Setup::Failed(err),
                    };
                }
            }
            Message::ReplaceStatusLine(replace) => {
                self.replace_status_line = replace;
                if matches!(self.setup, Setup::Planning(_) | Setup::Planned(_)) {
                    return self.plan();
                }
            }
            Message::Apply => return self.apply(),
            Message::Applied(outcome) => {
                self.setup = match outcome {
                    Ok(said) => Setup::Done(said),
                    Err(err) => Setup::Failed(err),
                };
                return self.check();
            }
            Message::Close => {
                if !self.is_applying() {
                    self.setup = Setup::Closed;
                }
            }
        }
        Task::none()
    }

    fn next_run(&mut self) -> Run {
        self.runs += 1;
        self.runs
    }

    fn plan(&mut self) -> Task<AppMessage> {
        if self.is_applying() {
            return Task::none();
        }
        let Some(tasket) = self.tasket.clone() else {
            self.setup = Setup::Failed(NO_TASKET.into());
            return Task::none();
        };
        let run = self.next_run();
        self.setup = Setup::Planning(run);
        let args = self.install_args(&["--dry-run", "--json"]);
        Task::perform(host::run(tasket, args, READ_LIMIT), move |outcome| {
            let planned = read(outcome, |json| serde_json::from_slice(json));
            AppMessage::Integrations(Message::Planned(run, planned))
        })
    }

    /// Makes the changes. `tasket install` works them out again, so a change made
    /// elsewhere since they were shown is taken into account rather than undone.
    fn apply(&mut self) -> Task<AppMessage> {
        let (Setup::Planned(_), Some(tasket)) = (&self.setup, self.tasket.clone()) else {
            return Task::none();
        };
        self.setup = Setup::Applying;
        let args = self.install_args(&["--yes"]);
        Task::perform(host::run(tasket, args, APPLY_LIMIT), |outcome| {
            let applied = outcome.and_then(|output| {
                if output.status.success() {
                    let said = String::from_utf8_lossy(&output.stdout);
                    Ok(said.lines().last().unwrap_or("Done.").to_owned())
                } else {
                    Err(host::complaint(&output))
                }
            });
            AppMessage::Integrations(Message::Applied(applied))
        })
    }

    fn install_args(&self, extra: &[&'static str]) -> Vec<&'static str> {
        let mut args = vec!["install", "claude-code"];
        args.extend_from_slice(extra);
        if self.replace_status_line {
            args.push("--replace-status-line");
        }
        args
    }

    /// Shown above the other screens while Claude Code is on this machine and Tasket is
    /// not set up for it.
    pub(crate) fn banner(&self) -> Option<Element<'_, AppMessage>> {
        let Some(Ok(check)) = &self.check else {
            return None;
        };
        if !check.claude_code.present || check.claude_code.set_up {
            return None;
        }
        let banner = row![
            text("Tasket is not set up for Claude Code yet.")
                .size(14)
                .style(text::warning),
            space::horizontal(),
            button(text("Set up").size(14))
                .style(button::secondary)
                .on_press(AppMessage::Integrations(Message::SetUp)),
        ]
        .spacing(SPACING)
        .align_y(Alignment::Center);
        Some(container(banner).padding([6.0, PADDING]).into())
    }

    pub(crate) fn view(&self) -> Element<'_, AppMessage> {
        let send = AppMessage::Integrations;
        let check_again = button(text("Check again").size(14))
            .style(button::secondary)
            .on_press_maybe(
                (self.checking.is_none() && !self.is_applying()).then_some(send(Message::Check)),
            );
        let mut page = Column::new().spacing(SPACING).push(
            row![heading("Claude Code"), space::horizontal(), check_again]
                .spacing(SPACING)
                .align_y(Alignment::Center),
        );
        page = match &self.check {
            None => page.push(muted("Checking...")),
            Some(Err(err)) => {
                page.push(text(format!("The check failed: {err}")).style(text::danger))
            }
            Some(Ok(check)) => {
                let client = &check.claude_code;
                let state = match (client.present, client.set_up) {
                    (_, true) => text("Set up").style(text::success),
                    (true, false) => text("Not set up").style(text::warning),
                    (false, false) => text("Not on this machine").style(text::secondary),
                };
                let mut lines = Column::new().spacing(2);
                for line in &client.lines {
                    lines = lines.push(text(line).size(13).font(Font::MONOSPACE));
                }
                page = page.push(state).push(lines);
                if client.present && !client.set_up && matches!(self.setup, Setup::Closed) {
                    page = page.push(
                        button(text("Set up Claude Code").size(14))
                            .style(button::primary)
                            .on_press(send(Message::SetUp)),
                    );
                }
                page
            }
        };
        if !matches!(self.setup, Setup::Closed) {
            page = page.push(space().height(SPACING)).push(self.setup_view());
        }
        scrollable(container(page).padding(PADDING).width(Length::Fill))
            .height(Length::Fill)
            .into()
    }

    fn setup_view(&self) -> Element<'_, AppMessage> {
        let send = AppMessage::Integrations;
        let close = |label| {
            button(text(label).size(14))
                .style(button::secondary)
                .on_press(send(Message::Close))
        };
        let mut panel = Column::new()
            .spacing(SPACING)
            .push(heading("Set up Claude Code"));
        match &self.setup {
            Setup::Closed => {}
            Setup::Planning(_) => panel = panel.push(muted("Working out the changes...")),
            Setup::Planned(plan) => {
                if plan.changes.is_empty() {
                    panel = panel.push(text("Nothing to change.").size(14));
                } else {
                    panel = panel.push(text("Changes:").size(14));
                    for (at, change) in plan.changes.iter().enumerate() {
                        panel = panel.push(text(format!("{}. {change}", at + 1)).size(13));
                    }
                }
                if !plan.skipped.is_empty() {
                    panel = panel.push(text("Left alone:").size(14));
                    for skip in &plan.skipped {
                        let line = text(format!("- {}", skip.text)).size(13);
                        panel = panel.push(if skip.blocking {
                            line.style(text::warning)
                        } else {
                            line
                        });
                    }
                }
                if let Some(why) = &plan.shortfall {
                    panel = panel.push(text(format!("{why}.")).size(14).style(text::warning));
                }
                // Also once ticked, when the plan lists the status line as a change.
                if self.replace_status_line || plan.skipped.iter().any(|s| s.status_line_taken) {
                    panel = panel.push(
                        checkbox(self.replace_status_line)
                            .label("Replace the other tool's status line with Tasket's")
                            .text_size(14)
                            .on_toggle(|on| {
                                AppMessage::Integrations(Message::ReplaceStatusLine(on))
                            }),
                    );
                }
                let apply = button(text("Apply").size(14))
                    .style(button::primary)
                    .on_press_maybe((!plan.changes.is_empty()).then_some(send(Message::Apply)));
                panel = panel.push(row![apply, close("Cancel")].spacing(SPACING));
            }
            Setup::Applying => panel = panel.push(muted("Setting up...")),
            Setup::Done(said) => {
                panel = panel
                    .push(text(said).size(14).style(text::success))
                    .push(close("Close"));
            }
            Setup::Failed(err) => {
                let again = button(text("Try again").size(14))
                    .style(button::secondary)
                    .on_press(send(Message::SetUp));
                panel = panel
                    .push(text(err).size(14).style(text::danger))
                    .push(row![again, close("Close")].spacing(SPACING));
            }
        }
        panel.into()
    }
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

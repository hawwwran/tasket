//! The settings, a page of their own: how the app looks, which the app keeps (`prefs`),
//! and what the server keeps of closed tasks, which the server holds and the page reads
//! when the user comes to it. Each setting is a line with what it is called, a sentence on
//! what it does, and its control.

use iced::widget::{Column, button, column, container, row, scrollable, space, text_input};
use iced::{Alignment, Element, Length, Padding, Task};
use tasket_types::paths::DataDir;
use tasket_types::{MAX_AUTODELETE_DAYS, Millis, Settings, SettingsPatch};

use crate::app::Message as AppMessage;
use crate::lanes::layout_switch;
use crate::link;
use crate::model::Model;
use crate::theme::{self, Appearance, MEDIUM, T};
use crate::ui::{self, SPACING};

const DAY: Millis = 24 * 60 * 60 * 1000;

/// The line at the foot of the page, with `dev` after the version in a build that holds
/// the picker: the user tells an install from hwnhub-dev apart by it.
const VERSION: &str = if cfg!(feature = "tasket") {
    concat!("Tasket ", env!("CARGO_PKG_VERSION"), " dev")
} else {
    concat!("Tasket ", env!("CARGO_PKG_VERSION"))
};

#[derive(Default)]
pub(crate) struct State {
    /// The server's settings, once they are read.
    server: Option<Settings>,
    /// The days closed tasks are kept, as the user types them: empty keeps them for good.
    days: String,
    /// Why the settings could not be read or saved.
    error: Option<String>,
    saving: bool,
    /// Counts the reads and the saves: a read is taken only when nothing was asked of
    /// the server since, as its answer is older than a save's.
    asked: u64,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    /// Each read names itself, by `State::asked` at its start.
    Read(u64, Result<Settings, String>),
    /// Read once more, after a read that failed.
    Retry,
    Days(String),
    Save,
    Saved(Result<Settings, String>),
}

impl State {
    /// Reads the server's settings: the user came to the page.
    pub(crate) fn read(&mut self, data: &DataDir) -> Task<AppMessage> {
        // The save's answer says what the server has, and a read might overtake it.
        if self.saving {
            return Task::none();
        }
        self.asked += 1;
        let asked = self.asked;
        let data = data.clone();
        Task::perform(
            async move {
                let client = link::connect(&data).await?;
                client.settings().await.map_err(link::text)
            },
            move |read| AppMessage::Settings(Message::Read(asked, read)),
        )
    }

    pub(crate) fn update(&mut self, message: Message, data: &DataDir) -> Task<AppMessage> {
        match message {
            Message::Read(asked, _) if asked != self.asked => {}
            Message::Read(_, Ok(settings)) => {
                // What the user is typing stays.
                let untouched = self
                    .server
                    .is_none_or(|was| self.days_typed() == Some(was.autodelete_days));
                if untouched {
                    self.days = field(settings);
                }
                self.server = Some(settings);
                self.error = None;
            }
            Message::Read(_, Err(err)) => {
                self.error = Some(format!("The server's settings could not be read: {err}"));
            }
            Message::Retry => return self.read(data),
            Message::Saved(Ok(settings)) => {
                // The field takes no typing while a save is under way.
                self.days = field(settings);
                self.server = Some(settings);
                self.error = None;
                self.saving = false;
            }
            Message::Saved(Err(err)) => {
                self.error = Some(format!("Not saved: {err}"));
                self.saving = false;
            }
            Message::Days(days) => {
                if days.len() <= 4 && days.bytes().all(|digit| digit.is_ascii_digit()) {
                    self.days = days;
                    // Said of the number before, or of a read the next save makes up for.
                    self.error = None;
                }
            }
            Message::Save => {
                let Some(days) = self.days_to_save() else {
                    return Task::none();
                };
                self.saving = true;
                self.error = None;
                self.asked += 1;
                let data = data.clone();
                let patch = SettingsPatch {
                    autodelete_days: Some(days),
                };
                return Task::perform(
                    async move {
                        let client = link::connect(&data).await?;
                        client.update_settings(&patch).await.map_err(link::text)
                    },
                    |saved| AppMessage::Settings(Message::Saved(saved)),
                );
            }
        }
        Task::none()
    }

    /// A save is under way: the app does not end before it is through.
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    /// The days in the field, where empty is 0: none when they are more than the server
    /// takes.
    fn days_typed(&self) -> Option<u32> {
        let days = match self.days.as_str() {
            "" => 0,
            typed => typed.parse().ok()?,
        };
        (days <= MAX_AUTODELETE_DAYS).then_some(days)
    }

    /// The days to save: what the field holds, when it differs from what the server has.
    fn days_to_save(&self) -> Option<u32> {
        let days = self.days_typed()?;
        let server = self.server?;
        (!self.saving && days != server.autodelete_days).then_some(days)
    }

    pub(crate) fn view<'a>(
        &'a self,
        t: T,
        appearance: Appearance,
        model: &Model,
    ) -> Element<'a, AppMessage> {
        let theme = ui::segmented(
            t,
            Appearance::ALL.map(|choice| {
                (
                    choice.name(),
                    choice == appearance,
                    AppMessage::Appearance(choice),
                )
            }),
        );
        let looks = group(
            t,
            "Appearance",
            vec![
                setting(
                    t,
                    "Theme",
                    "Light or dark. System follows the desktop.",
                    theme,
                ),
                setting(
                    t,
                    "Layout",
                    "Lanes lists the queue beside a rail of agents. Roll call has a sentence \
                     for each agent. The L key switches too.",
                    layout_switch(t),
                ),
            ],
        );
        let page = column![
            ui::body(t, "How Tasket looks, and what it keeps.").color(t.muted),
            looks,
            group(t, "Closed tasks", self.closed_tasks(t, model)),
            ui::muted(t, VERSION),
        ]
        .spacing(SPACING * 1.5);
        scrollable(
            container(container(page).max_width(780))
                .padding(Padding::from([4.0, ui::gutter(t)]).bottom(24))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .into()
    }

    fn closed_tasks<'a>(&'a self, t: T, model: &Model) -> Vec<Element<'a, AppMessage>> {
        let save = button(ui::small_label(t, "Save"))
            .padding(ui::button_padding(t, true))
            .style(t.primary())
            .on_press_maybe(
                self.days_to_save()
                    .map(|_| AppMessage::Settings(Message::Save)),
            );
        let control: Element<'a, AppMessage> = if self.server.is_some() {
            row![
                text_input("never", &self.days)
                    .on_input_maybe(
                        (!self.saving).then_some(|days| AppMessage::Settings(Message::Days(days)))
                    )
                    .on_submit(AppMessage::Settings(Message::Save))
                    .size(t.size.body)
                    .padding([5.0, 9.0])
                    .width(70)
                    .style(t.field()),
                ui::body(t, "days"),
                save,
            ]
            .spacing(SPACING)
            .align_y(Alignment::Center)
            .into()
        } else if self.error.is_some() {
            button(ui::small_label(t, "Try again"))
                .padding(ui::button_padding(t, true))
                .style(t.quiet())
                .on_press(AppMessage::Settings(Message::Retry))
                .into()
        } else {
            ui::muted(t, "Loading...").into()
        };
        let mut lines = vec![setting(
            t,
            "Delete closed tasks after",
            "A task is deleted for good, with its comments and files, that many days after \
             it was done or cancelled. Left empty, every task is kept. The server looks \
             once an hour.",
            control,
        )];
        // Each on a line of its own: a save that failed must not hide what the next one
        // deletes.
        let said = [self.error.clone(), self.deletes(model)];
        for says in said.into_iter().flatten() {
            lines.push(ui::alert(t, says, t.danger).into());
        }
        lines
    }

    /// What the user should read before saving: that the number is too large, or what
    /// saving it deletes.
    fn deletes(&self, model: &Model) -> Option<String> {
        let Some(days) = self.days_typed() else {
            return Some(format!("At most {MAX_AUTODELETE_DAYS} days."));
        };
        self.days_to_save()?;
        let expired = match days {
            0 => 0,
            days => model.closed_before(ui::now() - Millis::from(days) * DAY),
        };
        let age = match days {
            1 => "a day".to_owned(),
            days => format!("{days} days"),
        };
        match expired {
            0 => None,
            1 => Some(format!(
                "Saving deletes 1 task, closed more than {age} ago, within the hour."
            )),
            many => Some(format!(
                "Saving deletes {many} tasks, closed more than {age} ago, within the hour."
            )),
        }
    }
}

/// The days as the field shows them: none for tasks kept for good.
fn field(settings: Settings) -> String {
    match settings.autodelete_days {
        0 => String::new(),
        days => days.to_string(),
    }
}

/// Settings that belong together, under a name, with a line between them.
fn group<'a>(
    t: T,
    name: &'a str,
    settings: Vec<Element<'a, AppMessage>>,
) -> Element<'a, AppMessage> {
    let mut lines = Column::new().spacing(14).push(ui::heading(t, name));
    for (at, setting) in settings.into_iter().enumerate() {
        if at > 0 {
            lines = lines.push(ui::hrule(t));
        }
        lines = lines.push(setting);
    }
    container(lines)
        .padding(16)
        .width(Length::Fill)
        .style(move |_| theme::outline(t.paper, t.line, 1.0, t.panel_radius))
        .into()
}

fn setting<'a>(
    t: T,
    name: &'a str,
    does: &'a str,
    control: Element<'a, AppMessage>,
) -> Element<'a, AppMessage> {
    row![
        column![ui::body(t, name).font(MEDIUM), ui::muted(t, does)]
            .spacing(3)
            .width(Length::Fill),
        space().width(SPACING),
        control,
    ]
    .align_y(Alignment::Center)
    .into()
}

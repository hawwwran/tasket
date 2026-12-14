//! The apps with tasket-probe built in that Tasket can ask to pick (plan, Phase 8), as the
//! server lists them on the desktop app's event stream. While there are any, the box of a
//! new task offers *Pick element*: the app comes forward, the user picks a widget there,
//! and what they picked comes back on the stream to fill the box.

use iced::Element;
use iced::widget::{button, container, pick_list, tooltip};
use tasket_types::{AppId, ConnectedApp};

use crate::app::{Action, Message as AppMessage};
use crate::theme::{self, T};
use crate::ui::{self, Icon};

/// The control's id, for the view tests.
pub(crate) const PICK: &str = "pick-element";

#[derive(Debug, Default)]
pub(crate) struct State {
    connected: Vec<ConnectedApp>,
}

/// An app as the list of several names it.
#[derive(Debug, Clone, PartialEq)]
struct Choice {
    id: AppId,
    label: String,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

impl State {
    pub(crate) fn set(&mut self, connected: Vec<ConnectedApp>) {
        self.connected = connected;
    }

    /// No server answers, so no app waits for one either.
    pub(crate) fn clear(&mut self) {
        self.connected.clear();
    }

    /// Beside the paperclip of the new task's box, while an app waits: a button for one
    /// app, a list to choose from for several.
    pub(crate) fn control<'a>(&self, t: T) -> Option<Element<'a, AppMessage>> {
        let pick = |id| AppMessage::Act(Action::PickIn(id));
        let control: Element<'a, AppMessage> = match self.connected.as_slice() {
            [] => return None,
            [only] => {
                let crosshairs = button(ui::icon(Icon::Pick, 18.0).color(t.muted))
                    .padding([2.0, 5.0])
                    .style(t.ghost())
                    .on_press(pick(only.id));
                let name = format!("Pick an element in {}", only.app.name);
                tooltip(
                    crosshairs,
                    container(ui::small_label(t, name)).padding([3.0, 7.0]),
                    tooltip::Position::Top,
                )
                .style(move |_| theme::outline(t.soft, t.line, 1.0, t.panel_radius))
                .into()
            }
            several => pick_list(choices(several), None::<Choice>, move |choice| {
                pick(choice.id)
            })
            .placeholder("Pick in an app")
            .text_size(t.size.body)
            .padding([4.0, 8.0])
            .style(t.select())
            .menu_style(t.menu())
            .handle(ui::handle(t))
            .into(),
        };
        Some(container(control).id(PICK).into())
    }
}

/// Each app by its name, and by its process where two share one.
fn choices(connected: &[ConnectedApp]) -> Vec<Choice> {
    connected
        .iter()
        .map(|this| {
            let name = &this.app.name;
            let shared = connected.iter().filter(|other| &other.app.name == name);
            let label = if shared.count() > 1 {
                format!("{name} ({})", this.app.pid)
            } else {
                name.clone()
            };
            Choice { id: this.id, label }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use tasket_types::AppInfo;

    use super::*;

    fn app(id: AppId, name: &str, pid: u32) -> ConnectedApp {
        ConnectedApp {
            id,
            app: AppInfo {
                name: name.into(),
                pid,
                toolkit: "iced 0.14".into(),
                title: None,
            },
        }
    }

    #[test]
    fn two_starts_of_an_app_are_told_apart_by_their_process() {
        let labels: Vec<String> = choices(&[
            app(1, "bakkit", 7),
            app(2, "tasket-app", 8),
            app(3, "bakkit", 9),
        ])
        .into_iter()
        .map(|choice| choice.label)
        .collect();
        assert_eq!(labels, ["bakkit (7)", "tasket-app", "bakkit (9)"]);
    }
}

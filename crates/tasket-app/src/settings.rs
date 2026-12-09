//! The app's settings, a page of their own: how the app looks. Each setting is a line with
//! what it is called, a sentence on what it does, and its control.

use iced::widget::{Column, column, container, row, scrollable, space};
use iced::{Alignment, Element, Length, Padding};

use crate::app::Message;
use crate::lanes::layout_switch;
use crate::theme::{self, Appearance, MEDIUM, T};
use crate::ui::{self, SPACING};

pub(crate) fn view<'a>(t: T, appearance: Appearance) -> Element<'a, Message> {
    let theme = ui::segmented(
        t,
        Appearance::ALL.map(|choice| {
            (
                choice.name(),
                choice == appearance,
                Message::Appearance(choice),
            )
        }),
    );
    let looks = group(
        t,
        "Appearance",
        [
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
        ui::body(t, "How Tasket looks on this computer.").color(t.muted),
        looks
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

/// Settings that belong together, under a name, with a line between them.
fn group<'a, const N: usize>(
    t: T,
    name: &'a str,
    settings: [Element<'a, Message>; N],
) -> Element<'a, Message> {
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
    control: Element<'a, Message>,
) -> Element<'a, Message> {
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

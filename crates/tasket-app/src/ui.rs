//! The components the views share, drawn from the design's tokens (theme module).

use std::time::{SystemTime, UNIX_EPOCH};

use iced::widget::text::Wrapping;
use iced::widget::{
    Row, Text, button, checkbox, column, container, pick_list, row, rule, space, text,
};
use iced::{Border, Color, Element, Length, Padding};
use tasket_types::{AgentId, Millis, Task, TaskStatus};

use crate::theme::{self, ICONS, Layout, MEDIUM, T};

/// Marks a widget with where the code that builds it is written, which a pick in a dev
/// build tells the agent. A helper that builds widgets for others passes the mark to where
/// it is called with `#[cfg_attr(feature = "tasket", track_caller)]`.
#[cfg(feature = "tasket")]
pub(crate) use tasket_probe::here;

/// Without the probe, the widget as it is.
#[cfg(not(feature = "tasket"))]
pub(crate) fn here<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    content.into()
}

pub(crate) const SPACING: f32 = 8.0;

/// The padding of a view's edge: Roll call gives its sentences more room.
pub(crate) fn gutter(t: T) -> f32 {
    match t.layout {
        Layout::Lanes => 20.0,
        Layout::RollCall => 28.0,
    }
}

pub(crate) fn body<'a>(t: T, content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content).size(t.size.body).color(t.ink)
}

pub(crate) fn muted<'a>(t: T, content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content).size(t.size.small).color(t.muted)
}

/// A section's name.
pub(crate) fn heading<'a>(t: T, content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content)
        .size(t.size.heading)
        .font(t.display)
        .color(t.ink)
}

/// A caption over a group, as "Discussion" over a task's comments.
pub(crate) fn caption<'a>(t: T, content: impl text::IntoFragment<'a>) -> Text<'a> {
    match t.layout {
        Layout::Lanes => text(content).size(t.size.small).font(MEDIUM).color(t.muted),
        Layout::RollCall => heading(t, content),
    }
}

/// Text that is cut at its box's edge instead of wrapping: titles in rows.
pub(crate) fn one_line<'a, Message: 'a>(content: Text<'a>) -> Element<'a, Message> {
    container(content.wrapping(Wrapping::None))
        .width(Length::Fill)
        .clip(true)
        .into()
}

/// The icons of `fonts/Tasket-Icons.ttf`, by their code points there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Icon {
    Back = 0xE001,
    Up = 0xE002,
    Down = 0xE003,
    Check = 0xE004,
    Close = 0xE005,
    Chevron = 0xE006,
    Folder = 0xE007,
    Bin = 0xE008,
    Clip = 0xE009,
    Pick = 0xE00A,
}

impl Icon {
    fn glyph(self) -> char {
        char::from_u32(self as u32).unwrap_or(' ')
    }
}

pub(crate) fn icon<'a>(icon: Icon, size: f32) -> Text<'a> {
    text(icon.glyph()).font(ICONS).size(size)
}

/// The mark at the end of a pick list.
pub(crate) fn handle(t: T) -> pick_list::Handle<iced::Font> {
    pick_list::Handle::Static(pick_list::Icon {
        font: ICONS,
        code_point: Icon::Chevron.glyph(),
        size: Some((t.size.body - 1.0).into()),
        line_height: text::LineHeight::default(),
        shaping: text::Shaping::Basic,
    })
}

/// The mark in a ticked check box.
pub(crate) fn tick() -> checkbox::Icon<iced::Font> {
    checkbox::Icon {
        font: ICONS,
        code_point: Icon::Check.glyph(),
        size: None,
        line_height: text::LineHeight::default(),
        shaping: text::Shaping::Basic,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chip {
    Plain,
    Work,
    Ask,
    Done,
    /// Outlined: something to act on that is not a question.
    Flag,
}

#[cfg_attr(feature = "tasket", track_caller)]
pub(crate) fn chip<'a, Message: 'a>(
    t: T,
    label: impl text::IntoFragment<'a>,
    kind: Chip,
) -> Element<'a, Message> {
    let (ground, ink, edge) = match kind {
        Chip::Plain => (t.soft, t.muted, Color::TRANSPARENT),
        Chip::Work => (t.accent_tint, t.accent_ink, Color::TRANSPARENT),
        Chip::Ask => (t.ask_tint, t.ask, Color::TRANSPARENT),
        Chip::Done => (t.done_tint, t.done, Color::TRANSPARENT),
        Chip::Flag => (Color::TRANSPARENT, t.ask, t.ask_line),
    };
    let label = text(label).size(t.size.small).color(ink);
    here(
        container(if kind == Chip::Plain {
            label
        } else {
            label.font(MEDIUM)
        })
        .padding([2.0, 8.0])
        .style(move |_| container::Style {
            background: Some(ground.into()),
            border: Border {
                color: edge,
                width: 1.0,
                radius: 6.0.into(),
            },
            ..container::Style::default()
        }),
    )
}

/// Marks a task with comments the user has not seen.
pub(crate) fn unseen<'a, Message: 'a>(t: T, task: &Task) -> Option<Element<'a, Message>> {
    (task.new_comments > 0).then(|| chip(t, format!("{} new", task.new_comments), Chip::Work))
}

/// A task's state in a word: one the user's comment reopened says so until it is claimed.
pub(crate) fn status_label(task: &Task) -> &'static str {
    match task.status {
        TaskStatus::Queued if task.reopened() => "reopened",
        TaskStatus::Queued => "queued",
        TaskStatus::InProgress => "in progress",
        TaskStatus::Blocked => "question",
        TaskStatus::Done => "done",
        TaskStatus::Cancelled => "cancelled",
    }
}

#[cfg_attr(feature = "tasket", track_caller)]
pub(crate) fn status_chip<'a, Message: 'a>(t: T, task: &Task) -> Element<'a, Message> {
    let kind = match task.status {
        TaskStatus::Blocked => Chip::Ask,
        TaskStatus::InProgress => Chip::Work,
        TaskStatus::Done => Chip::Done,
        TaskStatus::Queued | TaskStatus::Cancelled => Chip::Plain,
    };
    chip(t, status_label(task), kind)
}

/// What an agent does, told apart by shape as well as colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lamp {
    Busy,
    Asks,
    Idle,
    Paused,
    Ended,
}

pub(crate) fn lamp<'a, Message: 'a>(t: T, lamp: Lamp) -> Element<'a, Message> {
    const SIZE: f32 = 10.0;
    let dot = |ground: Color, edge: Color, radius: f32| {
        container(space().width(SIZE).height(SIZE)).style(move |_| container::Style {
            background: Some(ground.into()),
            border: Border {
                color: edge,
                width: 2.0,
                radius: radius.into(),
            },
            ..container::Style::default()
        })
    };
    let shape: Element<'a, Message> = match lamp {
        Lamp::Busy => dot(t.accent, t.accent, SIZE / 2.0).into(),
        Lamp::Asks => dot(t.ask, t.ask, 2.0).into(),
        Lamp::Idle => dot(Color::TRANSPARENT, t.idle, SIZE / 2.0).into(),
        Lamp::Ended => dot(
            Color::TRANSPARENT,
            theme::mix(t.idle, t.soft, 0.55),
            SIZE / 2.0,
        )
        .into(),
        Lamp::Paused => {
            let bar = || {
                container(space().width(3).height(SIZE)).style(move |_| theme::fill(t.idle, 0.0))
            };
            row![bar(), bar()].spacing(4).into()
        }
    };
    container(shape)
        .width(SIZE + 8.0)
        .padding(Padding::ZERO.top(4).left(3))
        .into()
}

/// Tasket's mark: three lines of a queue on a rounded square.
pub(crate) fn logo<'a, Message: 'a>(t: T) -> Element<'a, Message> {
    let bar = |width: f32, alpha: f32| {
        container(space().width(width).height(3)).style(move |_| {
            theme::fill(
                Color {
                    a: alpha,
                    ..t.on_accent
                },
                1.5,
            )
        })
    };
    container(column![bar(13.0, 1.0), bar(13.0, 0.82), bar(9.0, 0.58)].spacing(1.5))
        .width(22)
        .height(22)
        .padding(Padding::ZERO.top(5).left(4.5))
        .style(move |_| theme::fill(t.accent, 5.0))
        .into()
}

/// A choice between a few, all in view: Open or Closed, one layout or the other.
pub(crate) fn segmented<'a, Message: Clone + 'a>(
    t: T,
    choices: impl IntoIterator<Item = (&'a str, bool, Message)>,
) -> Element<'a, Message> {
    let mut track = Row::new();
    for (label, on, message) in choices {
        let label = text(label).size(t.size.small);
        track = track.push(
            button(if on { label.font(MEDIUM) } else { label })
                .padding([3.0, 11.0])
                .style(t.segment(on))
                .on_press(message),
        );
    }
    container(track)
        .padding(2)
        .style(move |_| theme::fill(t.soft, t.radius))
        .into()
}

/// An agent's tile in Roll call: its initial on its colour. An agent whose session
/// ended keeps the outline only.
pub(crate) fn tile<'a, Message: 'a>(
    t: T,
    agent: Option<AgentId>,
    name: &str,
    size: f32,
    left: bool,
) -> Element<'a, Message> {
    let solid = t.hue(agent).solid;
    let initial: String = name
        .chars()
        .next()
        .map_or_else(|| "?".into(), |first| first.to_uppercase().collect());
    let letter = text(initial).size(size / 2.0).font(t.display);
    container(letter.color(if left { t.idle } else { Color::WHITE }))
        .center_x(size)
        .center_y(size)
        .style(move |_| {
            if left {
                theme::outline(Color::TRANSPARENT, t.line, 2.0, size * 0.3)
            } else {
                theme::fill(solid, size * 0.3)
            }
        })
        .into()
}

pub(crate) fn hrule<'a, Message: 'a>(t: T) -> Element<'a, Message> {
    rule::horizontal(1).style(t.rule()).into()
}

pub(crate) fn vrule<'a, Message: 'a>(t: T) -> Element<'a, Message> {
    rule::vertical(1).style(t.rule()).into()
}

/// A button's label, in the weight the layout's buttons carry.
pub(crate) fn label<'a>(t: T, content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content).size(t.size.body).font(MEDIUM)
}

pub(crate) fn small_label<'a>(t: T, content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content)
        .size(t.size.small)
        .font(MEDIUM)
        .wrapping(Wrapping::None)
}

/// The padding of a button of the usual height, and of a small one.
pub(crate) fn button_padding(t: T, small: bool) -> Padding {
    match (t.layout, small) {
        (Layout::Lanes, false) => [8.0, 14.0],
        (Layout::Lanes, true) => [5.0, 10.0],
        (Layout::RollCall, false) => [8.0, 16.0],
        (Layout::RollCall, true) => [5.0, 12.0],
    }
    .into()
}

/// A line that says something went wrong, or needs the user.
pub(crate) fn alert<'a>(t: T, content: impl text::IntoFragment<'a>, color: Color) -> Text<'a> {
    text(content).size(t.size.body).color(color)
}

/// A short note that floats over the window and goes by itself.
pub(crate) fn toast<'a, Message: 'a>(
    t: T,
    content: impl text::IntoFragment<'a>,
) -> Element<'a, Message> {
    container(text(content).size(t.size.body).color(t.paper))
        .padding([10.0, 16.0])
        .style(move |_| container::Style {
            shadow: t.shadow(),
            ..theme::fill(t.ink, t.panel_radius)
        })
        .into()
}

/// The clock's time, as the server stamps what it stores.
pub(crate) fn now() -> Millis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as Millis)
}

/// "just now", "5 min ago", "3 h ago", "2 days ago".
pub(crate) fn ago(at: Millis) -> String {
    let minutes = (now() - at).max(0) / 60_000;
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..2880 => format!("{} h ago", minutes / 60),
        _ => format!("{} days ago", minutes / 1440),
    }
}

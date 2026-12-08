//! Small pieces the views share.

use std::time::{SystemTime, UNIX_EPOCH};

use iced::widget::{Text, button, text};
use iced::{Border, Theme};
use tasket_types::{Millis, TaskStatus};

pub(crate) const SPACING: f32 = 8.0;
pub(crate) const PADDING: f32 = 12.0;

/// A selected row: a light shade, on which the muted labels still read, and an outline.
pub(crate) fn selected(theme: &Theme) -> button::Style {
    let palette = theme.extended_palette();
    button::Style {
        background: Some(palette.background.weak.color.into()),
        text_color: palette.background.weak.text,
        border: Border {
            color: palette.primary.base.color,
            width: 1.0,
            radius: 4.0.into(),
        },
        ..button::Style::default()
    }
}

pub(crate) fn heading<'a>(content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content).size(15).font(bold())
}

pub(crate) fn muted<'a>(content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content).size(13).style(text::secondary)
}

pub(crate) fn bold() -> iced::Font {
    iced::Font {
        weight: iced::font::Weight::Bold,
        ..iced::Font::DEFAULT
    }
}

pub(crate) fn status_label(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Queued => "queued",
        TaskStatus::InProgress => "in progress",
        TaskStatus::Blocked => "question",
        TaskStatus::Done => "done",
        TaskStatus::Cancelled => "cancelled",
    }
}

pub(crate) fn status_text<'a>(status: TaskStatus) -> Text<'a> {
    let label = text(status_label(status)).size(13);
    match status {
        TaskStatus::Blocked => label.style(text::warning),
        TaskStatus::InProgress => label.style(text::primary),
        TaskStatus::Done => label.style(text::success),
        TaskStatus::Queued | TaskStatus::Cancelled => label.style(text::secondary),
    }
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

//! A task's discussion as a chat (plan section 12, Phase 7b): an agent speaks from the
//! left beside its tile, in its colour, the user from the right in an outline. Messages
//! in a row from one speaker go under one name. Each time the task was completed, the
//! summary stands as its author's message, and a line where the user's comment reopened it.

use iced::alignment::Horizontal;
use iced::widget::{Column, button, column, container, image, mouse_area, row, space, text};
use iced::{Alignment, Element, Length, border, mouse};
use tasket_types::{
    AgentId, Attachment, AttachmentId, Author, Comment, CommentId, CommentKind, Task, TaskKind,
};

use crate::app::Message as AppMessage;
use crate::attach;
use crate::choices;
use crate::theme::{self, BOLD, MEDIUM, MONO, T};
use crate::ui::{self, ago, muted};

const TILE: f32 = 26.0;
/// A message is as wide as its words, up to this share of the pane beside the rest.
const SHARE: (u16, u16) = (4, 1);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Speaker<'a> {
    User,
    Agent(Option<AgentId>, &'a str),
}

impl<'a> Speaker<'a> {
    fn of(author: &'a Author) -> Self {
        match author {
            Author::User => Self::User,
            Author::Agent { id, name } => Self::Agent(*id, name),
        }
    }
}

enum Entry<'a> {
    Said {
        speaker: Speaker<'a>,
        asks: bool,
        words: Element<'a, AppMessage>,
    },
    /// The summary of a task completed before summaries were comments.
    Result(&'static str, &'a str),
    /// A line across the chat.
    Mark(&'static str),
}

/// What the chat asks for: a reply to a comment, and an attachment opened or saved
/// somewhere else.
#[derive(Clone, Copy)]
pub(crate) struct Asks {
    pub(crate) reply: fn(CommentId) -> AppMessage,
    pub(crate) open: fn(AttachmentId) -> AppMessage,
    pub(crate) save: fn(AttachmentId) -> AppMessage,
}

/// The pictures the task's view holds, by their attachment: `None` while one loads.
pub(crate) type Pictures = [(AttachmentId, Option<image::Handle>)];
/// A comment's picture is no taller, so that a screenshot does not push the talk away.
const PICTURE_HEIGHT: f32 = 220.0;

/// The chat of `task`. `opening` is the task itself, shown as its filer's first message
/// where no page beside the chat shows it. `fresh` comments are marked as new. The
/// question `picking` has its points in a form under the chat, so it does not list them.
#[allow(clippy::too_many_arguments)] // what the chat shows, each from the task's view
pub(crate) fn view<'a>(
    t: T,
    task: &'a Task,
    comments: &'a [Comment],
    fresh: &[CommentId],
    opening: Option<Element<'a, AppMessage>>,
    pictures: &'a Pictures,
    picking: Option<CommentId>,
    asks: Asks,
) -> Element<'a, AppMessage> {
    let mut entries = Vec::new();
    if let Some(words) = opening {
        entries.push(Entry::Said {
            speaker: Speaker::of(&task.created_by),
            asks: task.kind == TaskKind::Question,
            words,
        });
    }
    let label = if task.reopened() {
        "Earlier result"
    } else {
        "Result"
    };
    // A summary filed as a comment stands in the chat already, as its author's message.
    let mut summary = task
        .result
        .as_deref()
        .filter(|_| !comments.iter().any(|comment| comment.done))
        .map(|said| Entry::Result(label, said));
    let mut reopened = task.reopened();
    for comment in comments {
        if task.finished_at.is_some_and(|at| comment.created_at > at) {
            entries.extend(summary.take());
            if reopened && comment.author.is_user() {
                entries.push(Entry::Mark("Reopened by your comment"));
                reopened = false;
            }
        }
        entries.push(Entry::Said {
            speaker: Speaker::of(&comment.author),
            asks: comment.kind == CommentKind::Question,
            words: said(
                t,
                comment,
                fresh.contains(&comment.id),
                pictures,
                picking != Some(comment.id),
                asks,
            ),
        });
    }
    entries.extend(summary);
    if entries.is_empty() {
        return muted(t, "Nothing said yet.").into();
    }

    let mut list = Column::new().spacing(4);
    let mut last = None;
    for (at, entry) in entries.into_iter().enumerate() {
        match entry {
            Entry::Result(label, said) => {
                last = None;
                list = list.push(result(t, label, said));
            }
            Entry::Mark(label) => {
                last = None;
                list = list.push(mark(t, label));
            }
            Entry::Said {
                speaker,
                asks,
                words,
            } => {
                let first = last != Some(speaker);
                if first && at > 0 {
                    list = list.push(space().height(6));
                }
                list = list.push(message(t, speaker, asks, first, words));
                last = Some(speaker);
            }
        }
    }
    list.into()
}

/// The summary of a task completed before `complete` filed it as a comment. The task holds
/// only that one, and not who wrote it or when, so it stands in the chat as the task's
/// result, under nobody's name.
fn result<'a>(t: T, label: &'static str, said: &'a str) -> Element<'a, AppMessage> {
    container(
        column![
            text(label).size(t.size.small).font(MEDIUM).color(t.muted),
            text(said).size(t.size.lead).color(t.ink),
        ]
        .spacing(2),
    )
    .padding([8.0, 12.0])
    .width(Length::Fill)
    .style(move |_| theme::fill(t.soft, t.panel_radius))
    .into()
}

/// A comment's words over its id, what it is, its age and the way to reply to it. A
/// question's points are `listed` under its words.
fn said<'a>(
    t: T,
    comment: &'a Comment,
    fresh: bool,
    pictures: &'a Pictures,
    listed: bool,
    asks: Asks,
) -> Element<'a, AppMessage> {
    let mut about = row![
        text(format!("c{}", comment.id))
            .size(t.size.small)
            .font(MONO)
            .color(t.muted)
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    let to = comment
        .reply_to
        .map_or_else(String::new, |to| format!(" to c{to}"));
    match comment.kind {
        CommentKind::Question => {
            about = about.push(
                text(format!("question{to}"))
                    .size(t.size.small)
                    .font(BOLD)
                    .color(t.ask),
            );
        }
        CommentKind::Answer => about = about.push(muted(t, format!("answer{to}"))),
        CommentKind::Note if comment.done => about = about.push(muted(t, "done")),
        CommentKind::Note if !to.is_empty() => {
            about = about.push(muted(t, to.trim_start().to_owned()));
        }
        CommentKind::Note => {}
    }
    about = about.push(muted(t, ago(comment.created_at)));
    if fresh {
        about = about.push(ui::chip(t, "new", ui::Chip::Work));
    }
    about = about.push(
        button(ui::small_label(t, "Reply").color(t.muted))
            .padding([0.0, 4.0])
            .style(t.ghost())
            .on_press((asks.reply)(comment.id)),
    );
    let mut words = Column::new().spacing(2);
    if comment.done {
        words = words.push(text("Done").size(t.size.small).font(MEDIUM).color(t.muted));
    }
    // A comment may be its attachments alone.
    if !comment.body.is_empty() {
        words = words.push(text(&comment.body).size(t.size.lead).color(t.ink));
    }
    if listed && !comment.points.is_empty() {
        words = words.push(choices::listed(t, &comment.points));
    }
    // The ones the view holds as pictures are drawn, the others are lines.
    let drawn = |file: &&Attachment| pictures.iter().any(|(id, _)| *id == file.id);
    for file in comment.attachments.iter().filter(drawn) {
        let handle = pictures.iter().find(|(id, _)| *id == file.id);
        let handle = handle.and_then(|(_, handle)| handle.as_ref());
        words = words
            .push(container(picture(t, handle, (asks.open)(file.id))).max_height(PICTURE_HEIGHT));
    }
    let others = comment.attachments.iter().filter(|file| !drawn(file));
    if let Some(files) = attached(t, others, asks) {
        words = words.push(files);
    }
    // In a narrow pane the line breaks before it is squeezed.
    words.push(about.wrap()).into()
}

/// A picture of the task or of a comment, which a click opens in the desktop's app.
pub(crate) fn picture<'a>(
    t: T,
    handle: Option<&image::Handle>,
    on_open: AppMessage,
) -> Element<'a, AppMessage> {
    let Some(handle) = handle else {
        return muted(t, "Loading the picture...").into();
    };
    mouse_area(
        container(
            image(handle.clone())
                .width(Length::Shrink)
                .border_radius(t.panel_radius - 1.0),
        )
        .padding(1)
        .style(move |_| theme::outline(t.soft, t.line, 1.0, t.panel_radius)),
    )
    .on_press(on_open)
    .interaction(mouse::Interaction::Pointer)
    .into()
}

/// What is attached and no picture, a line each with its name and size: a click opens
/// the file, and Save as copies it where the user says.
pub(crate) fn attached<'a, 'b>(
    t: T,
    attachments: impl IntoIterator<Item = &'b Attachment>,
    asks: Asks,
) -> Option<Element<'a, AppMessage>> {
    let mut attachments = attachments.into_iter().peekable();
    attachments.peek()?;
    let mut lines = Column::new().spacing(2);
    for attachment in attachments {
        let size = attach::size_text(u64::try_from(attachment.size).unwrap_or_default());
        let line = text(format!("{} · {size}", attachment.label()))
            .size(t.size.small)
            .font(MONO);
        lines = lines.push(
            row![
                button(line)
                    .padding([1.0, 4.0])
                    .style(t.link())
                    .on_press((asks.open)(attachment.id)),
                button(ui::small_label(t, "Save as").color(t.muted))
                    .padding([0.0, 4.0])
                    .style(t.ghost())
                    .on_press((asks.save)(attachment.id)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    }
    Some(lines.into())
}

/// One message on its speaker's side. The `first` of a run carries the name, and an
/// agent's its tile.
fn message<'a>(
    t: T,
    speaker: Speaker<'a>,
    asks: bool,
    first: bool,
    words: Element<'a, AppMessage>,
) -> Element<'a, AppMessage> {
    let (wide, rest) = (Length::FillPortion(SHARE.0), Length::FillPortion(SHARE.1));
    let corners = border::radius(t.panel_radius);
    let name = |name: &'a str, ink| text(name).size(t.size.small).font(BOLD).color(ink);
    let bubble = container(words).padding([8.0, 12.0]);
    match speaker {
        Speaker::Agent(id, called) => {
            let hue = t.hue(id);
            let ground = if asks { t.ask_tint } else { hue.tint };
            let lead: Element<'a, AppMessage> = if first {
                ui::tile(t, id, called, TILE, id.is_none())
            } else {
                space().width(TILE).into()
            };
            let mut theirs = Column::new().spacing(2);
            if first {
                theirs = theirs.push(name(called, hue.ink));
            }
            theirs = theirs.push(bubble.style(move |_| theme::fill(ground, corners.top_left(4))));
            row![lead, container(theirs).width(wide), space().width(rest)]
                .spacing(8)
                .into()
        }
        Speaker::User => {
            let mut mine = Column::new().spacing(2).align_x(Alignment::End);
            if first {
                mine = mine.push(name("You", t.muted));
            }
            let corners = corners.bottom_right(4);
            mine = mine.push(bubble.style(move |_| {
                if asks {
                    theme::fill(t.ask_tint, corners)
                } else {
                    theme::outline(t.paper, t.line, 1.5, corners)
                }
            }));
            row![
                space().width(rest),
                container(mine).width(wide).align_x(Horizontal::Right)
            ]
            .into()
        }
    }
}

fn mark<'a>(t: T, label: &'static str) -> Element<'a, AppMessage> {
    container(
        row![ui::hrule(t), muted(t, label), ui::hrule(t)]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .padding([6.0, 0.0])
    .into()
}

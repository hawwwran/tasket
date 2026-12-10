//! A question's points as a form (plan section 12, Phase 7c): a card a point, with its
//! options to pick from and a line for a note, so that the user decides by a click and
//! still says what the options leave out. The picks go to the server as they are; it
//! writes them out as the words of the answer.

use iced::widget::{Column, Row, button, column, container, row, space, text, text_input};
use iced::{Alignment, Element, Length};
use tasket_types::points::{MAX_NOTE, letter};
use tasket_types::{CommentId, Pick, Point};

use crate::theme::{self, MEDIUM, T};
use crate::ui::{self, Icon, muted};

const MARK: f32 = 16.0;

/// What the user has picked and noted so far on the points of one question.
#[derive(Debug, Clone, Default)]
pub(crate) struct Form {
    /// The comment that asks; none for a question of its own.
    asked: Option<CommentId>,
    decided: Vec<Decided>,
    /// The picks went to the server as they are now. They stay to look at until the
    /// answer shows, and are neither changed nor sent twice.
    sent: bool,
}

#[derive(Debug, Clone, Default)]
struct Decided {
    options: Vec<u32>,
    note: String,
}

impl Decided {
    fn is_empty(&self) -> bool {
        self.options.is_empty() && self.note.trim().is_empty()
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    /// Pick this option of this point, or take the pick back.
    Pick(usize, u32),
    Note(usize, String),
    /// Pick what the agent recommends, wherever it recommends something.
    Recommended,
}

impl Form {
    /// Makes the form one for the question `asked` with these points. What was picked
    /// for another question is dropped.
    pub(crate) fn fit(&mut self, asked: Option<CommentId>, points: &[Point]) {
        if self.asked != asked || self.decided.len() != points.len() {
            self.asked = asked;
            self.decided = vec![Decided::default(); points.len()];
            self.sent = false;
        }
    }

    pub(crate) fn update(&mut self, message: Message, points: &[Point]) {
        if self.sent {
            return;
        }
        match message {
            Message::Pick(at, option) => {
                let (Some(point), Some(decided)) = (points.get(at), self.decided.get_mut(at))
                else {
                    return;
                };
                if option as usize >= point.options.len() {
                    return;
                }
                let picked = decided.options.contains(&option);
                if !point.many {
                    decided.options.clear();
                }
                if picked {
                    decided.options.retain(|other| *other != option);
                } else {
                    decided.options.push(option);
                }
            }
            Message::Note(at, note) => {
                if let Some(decided) = self.decided.get_mut(at) {
                    decided.note = note.chars().take(MAX_NOTE).collect();
                }
            }
            Message::Recommended => {
                for (point, decided) in points.iter().zip(&mut self.decided) {
                    if !point.recommended.is_empty() {
                        decided.options.clone_from(&point.recommended);
                    }
                }
            }
        }
    }

    /// The question the picks are on: the comment that asks it.
    pub(crate) fn asked(&self) -> Option<CommentId> {
        self.asked
    }

    /// The points decided, as the server takes them.
    pub(crate) fn picks(&self) -> Vec<Pick> {
        (0u32..)
            .zip(&self.decided)
            .filter(|(_, decided)| !decided.is_empty())
            .map(|(point, decided)| Pick {
                point,
                options: decided.options.clone(),
                note: decided.note.trim().to_owned(),
            })
            .collect()
    }

    /// How many points have neither a pick nor a note yet.
    pub(crate) fn left(&self) -> usize {
        self.decided
            .iter()
            .filter(|decided| decided.is_empty())
            .count()
    }

    /// Nothing is picked or noted: an answer in words alone leaves the form so.
    pub(crate) fn is_untouched(&self) -> bool {
        self.left() == self.decided.len()
    }

    /// Whether the picks are to be sent still: `sent` once they went, and not again
    /// when that failed.
    pub(crate) fn set_sent(&mut self, sent: bool) {
        self.sent = sent;
    }

    pub(crate) fn is_sent(&self) -> bool {
        self.sent
    }

    pub(crate) fn view<'a, M: Clone + 'a>(
        &'a self,
        t: T,
        points: &'a [Point],
        on: fn(Message) -> M,
    ) -> Element<'a, M> {
        let count = match points.len() {
            1 => "1 point to decide".to_owned(),
            count => format!("{count} points to decide"),
        };
        let mut head = row![text(count).size(t.size.small).font(MEDIUM).color(t.ask)]
            .spacing(8)
            .align_y(Alignment::Center);
        head = head.push(space::horizontal());
        if points.iter().any(|point| !point.recommended.is_empty()) {
            head = head.push(
                button(ui::small_label(t, "Take the recommended"))
                    .padding(ui::button_padding(t, true))
                    .style(t.quiet())
                    .on_press(on(Message::Recommended)),
            );
        }
        let mut form = column![head].spacing(8);
        for (at, (point, decided)) in points.iter().zip(&self.decided).enumerate() {
            form = form.push(card(t, at, point, decided, on));
        }
        form.into()
    }
}

fn card<'a, M: Clone + 'a>(
    t: T,
    at: usize,
    point: &'a Point,
    decided: &'a Decided,
    on: fn(Message) -> M,
) -> Element<'a, M> {
    let mut asked = column![text(&point.ask).size(t.size.lead).font(MEDIUM).color(t.ink)];
    if point.many {
        asked = asked.push(muted(t, "Pick any number"));
    }
    let mut card = column![
        row![number(t, at), asked].spacing(8),
        options(t, at, point, &decided.options, Some(on)),
    ]
    .spacing(8);
    card = card.push(
        text_input("A note on this point", &decided.note)
            .on_input(move |note| on(Message::Note(at, note)))
            .size(t.size.body)
            .padding([6.0, 9.0])
            .style(t.field()),
    );
    container(card)
        .padding(12)
        .width(Length::Fill)
        .style(move |_| theme::outline(t.paper, t.line, 1.0, t.panel_radius))
        .into()
}

fn number<'a>(t: T, at: usize) -> iced::widget::Text<'a> {
    text(format!("{}.", at + 1))
        .size(t.size.lead)
        .color(t.muted)
}

/// A point's options, a line each. With `on` they are buttons that pick; without, they
/// are read only.
fn options<'a, M: Clone + 'a>(
    t: T,
    at: usize,
    point: &'a Point,
    picked: &[u32],
    on: Option<fn(Message) -> M>,
) -> Column<'a, M> {
    let mut lines = Column::new().spacing(2);
    for (option, choice) in (0u32..).zip(&point.options) {
        let is_picked = picked.contains(&option);
        let mut said = Row::new().spacing(6).align_y(Alignment::Center);
        said = said.push(text(&choice.text).size(t.size.body).color(t.ink));
        if point.recommended.contains(&option) {
            said = said.push(ui::chip(t, "recommended", ui::Chip::Work));
        }
        let mut words = column![said.wrap()].spacing(1);
        if let Some(why) = choice.why.as_deref().filter(|why| !why.trim().is_empty()) {
            words = words.push(muted(t, why));
        }
        let lead: Element<'a, M> = if on.is_some() {
            mark(t, is_picked, point.many)
        } else {
            text(format!("{})", letter(option as usize)))
                .size(t.size.body)
                .color(t.muted)
                .into()
        };
        let line = row![lead, words.width(Length::Fill)].spacing(8);
        lines = lines.push(match on {
            Some(on) => Element::from(
                button(line)
                    .width(Length::Fill)
                    .padding([6.0, 8.0])
                    .style(t.choice(is_picked))
                    .on_press(on(Message::Pick(at, option))),
            ),
            None => line.into(),
        });
    }
    lines
}

/// A radio's ring where one option is picked, a check's box where any number are.
fn mark<'a, M: 'a>(t: T, picked: bool, many: bool) -> Element<'a, M> {
    let radius = if many { 4.0 } else { MARK / 2.0 };
    let inside: Element<'a, M> = match (picked, many) {
        (true, true) => ui::icon(Icon::Check, 10.0).color(t.on_accent).into(),
        (true, false) => container(space())
            .width(6)
            .height(6)
            .style(move |_| theme::fill(t.on_accent, 3.0))
            .into(),
        (false, _) => space().into(),
    };
    let (ground, edge) = if picked {
        (t.accent, t.accent)
    } else {
        (t.paper, t.muted)
    };
    container(inside)
        .center(MARK)
        .style(move |_| theme::outline(ground, edge, 1.5, radius))
        .into()
}

/// The points of a question that is not open any more, to read.
pub(crate) fn listed<'a, M: Clone + 'a>(t: T, points: &'a [Point]) -> Element<'a, M> {
    let mut list = Column::new().spacing(8);
    for (at, point) in points.iter().enumerate() {
        list = list.push(
            column![
                row![
                    number(t, at),
                    text(&point.ask).size(t.size.lead).font(MEDIUM).color(t.ink)
                ]
                .spacing(8),
                container(options(t, at, point, &[], None)).padding([0.0, 4.0]),
            ]
            .spacing(3),
        );
    }
    list.into()
}

#[cfg(test)]
mod tests {
    use tasket_types::Choice;

    use super::*;

    fn points() -> Vec<Point> {
        let point = |ask: &str, options: &[&str], recommended: &[u32], many| Point {
            ask: ask.into(),
            options: options
                .iter()
                .map(|text| Choice {
                    text: (*text).into(),
                    why: None,
                })
                .collect(),
            recommended: recommended.to_vec(),
            many,
        };
        vec![
            point("Which format", &["CSV", "JSON"], &[1], false),
            point("Which columns", &["Line", "Stop", "Delay"], &[0, 2], true),
            point("Which separator", &["Comma", "Tab"], &[], false),
        ]
    }

    #[test]
    fn one_option_is_picked_or_any_number_where_the_point_says() {
        let points = points();
        let mut form = Form::default();
        form.fit(Some(5), &points);
        assert!(form.is_untouched());
        form.update(Message::Pick(0, 0), &points);
        form.update(Message::Pick(0, 1), &points);
        form.update(Message::Pick(1, 2), &points);
        form.update(Message::Pick(1, 0), &points);
        form.update(Message::Pick(1, 1), &points);
        form.update(Message::Pick(1, 1), &points);
        // An option the point does not have is not picked.
        form.update(Message::Pick(2, 2), &points);
        form.update(Message::Note(2, "  A semicolon.  ".into()), &points);
        assert_eq!(form.left(), 0);
        let picks = form.picks();
        assert_eq!(picks[0].options, [1]);
        assert_eq!(picks[1].options, [2, 0]);
        assert!(picks[2].options.is_empty());
        assert_eq!(picks[2].note, "A semicolon.");
        // A pick taken back leaves the point open.
        form.update(Message::Pick(0, 1), &points);
        assert_eq!(form.left(), 1);
        assert_eq!(form.picks().len(), 2);
    }

    #[test]
    fn the_recommended_are_taken_where_there_are_any() {
        let points = points();
        let mut form = Form::default();
        form.fit(None, &points);
        form.update(Message::Pick(0, 0), &points);
        form.update(Message::Note(0, "If it stays small.".into()), &points);
        form.update(Message::Recommended, &points);
        let picks = form.picks();
        assert_eq!(picks.len(), 2);
        assert_eq!(picks[0].options, [1]);
        assert_eq!(picks[0].note, "If it stays small.");
        assert_eq!(picks[1].options, [0, 2]);
        assert_eq!(form.left(), 1);
    }

    #[test]
    fn another_question_starts_the_form_over() {
        let points = points();
        let mut form = Form::default();
        form.fit(Some(5), &points);
        form.update(Message::Pick(0, 0), &points);
        form.fit(Some(5), &points);
        assert!(!form.is_untouched());
        form.fit(Some(9), &points);
        assert!(form.is_untouched());
    }
}

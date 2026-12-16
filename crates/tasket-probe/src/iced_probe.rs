//! The picker for Iced 0.14. `Probe` lives in the app's state, and `Probe::wrap` puts a
//! widget around the app's root element. While picking, that widget outlines the widget
//! under the pointer and keeps the app's own clicks and keys from it; the pointer still
//! hovers and the wheel still scrolls, so the user can reach what they mean to pick. When
//! the key finds several servers, the same widget first lists them for the user to choose
//! where the pick goes.

use std::any::Any;
use std::sync::Arc;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::text::{self, Renderer as _, Text};
use iced::advanced::widget::operation::{Focusable, Scrollable, TextInput};
use iced::advanced::widget::{self, Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::futures::channel::{mpsc, oneshot};
use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{self, Key};
use iced::window::{self, Screenshot};
use iced::{
    Border, Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Shadow, Size,
    Subscription, Task, Vector, alignment, mouse,
};

use crate::capture::{App, Capture};
use crate::deliver::{Shot, deliver};
use crate::iced_here;
use crate::link::{self, Note, Tell};
use crate::overlay::{self as look, ASK, Choice, HOW, LABEL_SIZE, LIST_TEXT, List};
use crate::picker::{Mode, Picker};
use crate::scene::{Builder, Kind, Rect, Scene};
use crate::servers::Search;

const TOOLKIT: &str = "iced 0.14";
const ACCENT: Color = rgb(look::ACCENT);
const INK: Color = rgb(look::INK);
const MUTED: Color = rgb(look::MUTED);

const fn rgb([red, green, blue]: [u8; 3]) -> Color {
    Color::from_rgb8(red, green, blue)
}

/// The picker's state, kept in the app's state in a dev build.
#[derive(Debug, Default)]
pub struct Probe {
    picker: Picker,
    /// A pick waiting for the frame drawn after it, with where it goes.
    waiting: Option<(Arc<Capture>, Option<u64>)>,
}

/// What the probe's widget and tasks tell the probe, through the app's own message.
#[derive(Debug, Clone)]
pub struct Message(Inner);

#[derive(Debug, Clone)]
enum Inner {
    Toggle,
    Stop,
    /// The server the user chose from the list, by its link's serial.
    Chose(u64),
    Picked(Arc<Capture>),
    /// A frame is about to be drawn, the first since the pick took the outline down.
    Drawn,
    /// With where it goes, taken when the widget was picked.
    Shot(Arc<Capture>, Screenshot, Option<u64>),
    /// No screenshot came: the pick goes nowhere.
    Unshot(&'static str),
    Delivered(Result<String, String>),
    Note(Note),
}

impl Probe {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message.0 {
            Inner::Toggle => self.picker.toggle(),
            Inner::Chose(serial) => self.picker.chose(serial),
            Inner::Stop => self.picker.stop(),
            Inner::Picked(capture) => {
                let to = self.picker.picked();
                self.waiting = Some((capture, to));
            }
            Inner::Drawn => {
                let Some((capture, to)) = self.waiting.take() else {
                    return Task::none();
                };
                // The window opened last: one window is all the crate knows of.
                return window::latest().then(move |window| {
                    let capture = capture.clone();
                    match window {
                        Some(window) => window::screenshot(window)
                            .map(move |shot| Message(Inner::Shot(capture.clone(), shot, to))),
                        None => Task::done(Message(Inner::Unshot(
                            "the app has no window to take a screenshot of",
                        ))),
                    }
                });
            }
            Inner::Shot(capture, screenshot, to) => {
                self.picker.shot();
                let link = self.picker.link(to);
                return Task::perform(
                    off_thread(move || deliver(&capture, &shot(&screenshot), link.as_ref())),
                    |delivered| Message(Inner::Delivered(delivered)),
                );
            }
            Inner::Unshot(why) => {
                self.picker.shot();
                eprintln!("tasket-probe: the pick was not taken: {why}");
            }
            Inner::Delivered(delivered) => match delivered {
                Ok(told) | Err(told) => eprintln!("tasket-probe: {told}"),
            },
            Inner::Note(note) => {
                if self.picker.heard(note) {
                    // The user turns from Tasket to this window to pick in it.
                    return window::latest()
                        .then(|window| window.map_or_else(Task::none, window::gain_focus));
                }
            }
        }
        Task::none()
    }

    /// Looks for Tasket's servers while the app runs, registers the app with each, and
    /// passes on what they ask.
    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run(watch).map(|note| Message(Inner::Note(note)))
    }

    /// Puts the picker around the app's root element.
    pub fn wrap<'a, M, Theme>(
        &self,
        content: impl Into<Element<'a, M, Theme>>,
        on: impl Fn(Message) -> M + 'a,
    ) -> Element<'a, M, Theme>
    where
        M: 'a,
        Theme: 'a,
    {
        Element::new(Wrap {
            content: content.into(),
            on: Box::new(on),
            mode: self.picker.mode(),
            choices: self.picker.choices(),
            shoot: self.waiting.is_some(),
        })
    }
}

/// Which row a digit key chooses, from 0. By the key's place: on a Czech layout the
/// digit row types letters without Shift.
fn number(key: Physical) -> Option<usize> {
    const DIGITS: [(Code, Code); 9] = [
        (Code::Digit1, Code::Numpad1),
        (Code::Digit2, Code::Numpad2),
        (Code::Digit3, Code::Numpad3),
        (Code::Digit4, Code::Numpad4),
        (Code::Digit5, Code::Numpad5),
        (Code::Digit6, Code::Numpad6),
        (Code::Digit7, Code::Numpad7),
        (Code::Digit8, Code::Numpad8),
        (Code::Digit9, Code::Numpad9),
    ];
    let Physical::Code(code) = key else {
        return None;
    };
    DIGITS
        .iter()
        .position(|&(top, pad)| code == top || code == pad)
}

/// Watches on a thread of its own; it ends once the app has dropped the subscription.
fn watch() -> mpsc::UnboundedReceiver<Note> {
    let (sender, receiver) = mpsc::unbounded();
    let spawned = std::thread::Builder::new()
        .name("tasket-probe".into())
        .spawn(move || link::watch(&Search::from_env(), &App::this(TOOLKIT), &Notes(sender)));
    if let Err(err) = spawned {
        eprintln!("tasket-probe: cannot look for Tasket servers: {err}");
    }
    receiver
}

#[derive(Clone)]
struct Notes(mpsc::UnboundedSender<Note>);

impl Tell for Notes {
    fn tell(&self, note: Note) -> bool {
        self.0.unbounded_send(note).is_ok()
    }

    fn deaf(&self) -> bool {
        self.0.is_closed()
    }
}

/// Runs blocking `work`, such as the crate's HTTP, off the app's executor.
async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (done, outcome) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = done.send(work());
    });
    outcome
        .await
        .unwrap_or_else(|_| Err("the thread doing it stopped".into()))
}

struct Wrap<'a, M, Theme> {
    content: Element<'a, M, Theme>,
    on: Box<dyn Fn(Message) -> M + 'a>,
    mode: Mode,
    /// The list of servers, while choosing.
    choices: Vec<Choice>,
    /// A pick waits for the next frame to be drawn.
    shoot: bool,
}

/// The widget's own state, which outlives the view it is built in.
#[derive(Default)]
struct State {
    /// How many times Alt+Up moved from the widget under the pointer to its parent.
    level: usize,
    target: Option<Target>,
    /// A press held back while picking, whose release is held back too: it comes once
    /// picking has ended, and a widget that acts on release would take it as a click.
    held: bool,
    /// The row of the list of servers under the pointer.
    hovered: Option<usize>,
}

#[derive(PartialEq)]
struct Target {
    bounds: Rectangle,
    label: String,
}

impl<M, Theme> Wrap<'_, M, Theme> {
    /// The widget under the pointer, or as many parents up from it as Alt+Up asked.
    fn pick(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        cursor: mouse::Cursor,
        level: &mut usize,
    ) -> Option<Capture> {
        let point = cursor.position()?;
        let scene = scene(&mut self.content, tree, layout, renderer);
        let path = scene.hit(point.x, point.y);
        // No further up than the window's outermost widget.
        let (kept, moved) = scene.raise(&path, *level);
        *level = moved;
        let window = layout.bounds();
        Capture::new(
            &scene,
            &path[..kept],
            (window.width, window.height),
            TOOLKIT,
        )
    }
}

impl<M, Theme> Widget<M, Theme, Renderer> for Wrap<'_, M, Theme> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        if self.shoot && matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
            // iced runs the update this asks for before it draws the frame, and holds the
            // screenshot that update asks for until the frame is drawn: the screenshot then
            // copies a frame without the outline, not the last one drawn while picking.
            shell.publish((self.on)(Message(Inner::Drawn)));
        }
        if is_toggle(event) {
            shell.publish((self.on)(Message(Inner::Toggle)));
            shell.capture_event();
            return;
        }
        let state = tree.state.downcast_mut::<State>();
        if state.held
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            )
        {
            state.held = false;
            shell.capture_event();
            return;
        }
        let passes = !matches!(self.mode, Mode::Choosing | Mode::Picking)
            || matches!(
                event,
                Event::Window(_)
                    | Event::Mouse(
                        mouse::Event::CursorMoved { .. } | mouse::Event::WheelScrolled { .. }
                    )
            );
        if passes {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
        let state = tree.state.downcast_mut::<State>();
        if self.mode == Mode::Choosing {
            self.choose(state, event, layout.bounds(), cursor, shell);
            if !passes {
                shell.capture_event();
            }
            return;
        }
        if self.mode != Mode::Picking {
            *state = State {
                held: state.held,
                ..State::default()
            };
            return;
        }
        let mut clicked = false;
        match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(named),
                modifiers,
                ..
            }) => match named {
                Named::Escape => shell.publish((self.on)(Message(Inner::Stop))),
                Named::ArrowUp if modifiers.alt() => state.level += 1,
                Named::ArrowDown if modifiers.alt() => {
                    state.level = state.level.saturating_sub(1);
                }
                _ => {}
            },
            Event::Mouse(mouse::Event::CursorMoved { .. }) => state.level = 0,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                clicked = true;
                state.held = true;
            }
            // Every frame brings one, and a target found asks for a frame: only one not
            // found yet is looked for then, such as right after picking starts.
            Event::Window(window::Event::RedrawRequested(_)) if state.target.is_none() => {}
            Event::Window(_) => return,
            _ => {}
        }
        let mut level = state.level;
        let capture = self.pick(&mut tree.children[0], layout, renderer, cursor, &mut level);
        let state = tree.state.downcast_mut::<State>();
        state.level = level;
        if clicked && let Some(capture) = &capture {
            shell.publish((self.on)(Message(Inner::Picked(Arc::new(capture.clone())))));
        }
        let target = capture.map(|capture| Target {
            bounds: rectangle(capture.bounds()),
            label: capture.label(),
        });
        if target != state.target {
            state.target = target;
            shell.request_redraw();
        }
        if !passes {
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        match self.mode {
            Mode::Picking => return mouse::Interaction::Crosshair,
            Mode::Choosing => {
                let list = List::new(&self.choices, rect(layout.bounds()));
                return match cursor.position().and_then(|at| list.row_at(at.x, at.y)) {
                    Some(_) => mouse::Interaction::Pointer,
                    None => mouse::Interaction::Idle,
                };
            }
            Mode::Off | Mode::Shooting => {}
        }
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let state = tree.state.downcast_ref::<State>();
        let (bounds, label) = match (self.mode, &state.target) {
            (Mode::Choosing, _) => {
                let list = List::new(&self.choices, rect(layout.bounds()));
                renderer.with_layer(*viewport, |renderer| {
                    draw_list(
                        renderer,
                        &list,
                        &self.choices,
                        state.hovered,
                        layout.bounds(),
                    );
                });
                return;
            }
            (Mode::Picking, Some(target)) => (target.bounds, target.label.as_str()),
            (Mode::Picking, None) | (Mode::Off | Mode::Shooting, _) => return,
        };
        renderer.with_layer(*viewport, |renderer| {
            renderer.fill_quad(
                Quad {
                    bounds,
                    border: Border {
                        color: ACCENT,
                        width: 2.0,
                        radius: 3.0.into(),
                    },
                    ..Quad::default()
                },
                Color { a: 0.12, ..ACCENT },
            );
            draw_label(renderer, label, bounds, *viewport);
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<M, Theme> Wrap<'_, M, Theme> {
    /// What the user does with the list of servers. A click off the list closes it, as
    /// Esc does.
    fn choose(
        &self,
        state: &mut State,
        event: &Event,
        window: Rectangle,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, M>,
    ) {
        let list = List::new(&self.choices, rect(window));
        let hovered = cursor.position().and_then(|at| list.row_at(at.x, at.y));
        let chosen = match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Escape),
                ..
            }) => Some(None),
            Event::Keyboard(keyboard::Event::KeyPressed { physical_key, .. }) => {
                number(*physical_key)
                    .and_then(|row| self.choices.get(row))
                    .map(Some)
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.held = true;
                Some(hovered.and_then(|row| self.choices.get(row)))
            }
            _ => None,
        };
        match chosen {
            Some(Some(choice)) => shell.publish((self.on)(Message(Inner::Chose(choice.serial)))),
            Some(None) => shell.publish((self.on)(Message(Inner::Stop))),
            None => {}
        }
        if hovered != state.hovered {
            state.hovered = hovered;
            shell.request_redraw();
        }
    }
}

/// Over the window dimmed, as a dialog stands.
fn draw_list(
    renderer: &mut Renderer,
    list: &List,
    choices: &[Choice],
    hovered: Option<usize>,
    window: Rectangle,
) {
    renderer.fill_quad(
        Quad {
            bounds: window,
            ..Quad::default()
        },
        Color::from_rgba8(0, 0, 0, 0.25),
    );
    renderer.fill_quad(
        Quad {
            bounds: rectangle(list.bounds),
            border: Border {
                color: ACCENT,
                width: 1.0,
                radius: 8.0.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba8(0, 0, 0, 0.3),
                offset: Vector::new(0.0, 4.0),
                blur_radius: 16.0,
            },
            ..Quad::default()
        },
        Color::WHITE,
    );
    print(renderer, ASK, Font::DEFAULT, INK, rectangle(list.ask));
    for (index, (choice, &row)) in choices.iter().zip(&list.rows).enumerate() {
        let row = rectangle(row);
        if hovered == Some(index) {
            renderer.fill_quad(
                Quad {
                    bounds: row,
                    border: Border {
                        radius: 4.0.into(),
                        ..Border::default()
                    },
                    ..Quad::default()
                },
                Color { a: 0.12, ..ACCENT },
            );
        }
        let text = Rectangle {
            x: row.x + 6.0,
            width: (row.width - 6.0).max(0.0),
            ..row
        };
        print(renderer, &choice.line, Font::MONOSPACE, INK, text);
    }
    print(renderer, HOW, Font::DEFAULT, MUTED, rectangle(list.how));
}

/// One line of the list, on the left of `bounds` and cut at its edge.
fn print(renderer: &mut Renderer, line: &str, font: Font, color: Color, bounds: Rectangle) {
    renderer.fill_text(
        Text {
            content: line.to_owned(),
            bounds: bounds.size(),
            size: Pixels(LIST_TEXT),
            line_height: text::LineHeight::default(),
            font,
            align_x: text::Alignment::Left,
            align_y: alignment::Vertical::Center,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        },
        Point::new(bounds.x, bounds.y + bounds.height / 2.0),
        color,
        bounds,
    );
}

/// Ctrl+Shift+C, the key that inspects an element in Chrome's developer tools.
fn is_toggle(event: &Event) -> bool {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        repeat: false,
        ..
    }) = event
    else {
        return false;
    };
    modifiers.control()
        && modifiers.shift()
        && !modifiers.alt()
        && !modifiers.logo()
        && key.to_latin(*physical_key) == Some('c')
}

fn draw_label(renderer: &mut Renderer, label: &str, bounds: Rectangle, viewport: Rectangle) {
    let back = rectangle(look::label_box(label, rect(bounds), rect(viewport)));
    renderer.fill_quad(
        Quad {
            bounds: back,
            border: Border {
                radius: 4.0.into(),
                ..Border::default()
            },
            ..Quad::default()
        },
        ACCENT,
    );
    renderer.fill_text(
        Text {
            content: label.to_owned(),
            bounds: back.size(),
            size: Pixels(LABEL_SIZE),
            line_height: text::LineHeight::default(),
            font: Font::MONOSPACE,
            align_x: text::Alignment::Left,
            align_y: alignment::Vertical::Center,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        },
        Point::new(back.x + 5.0, back.center_y()),
        Color::WHITE,
        back,
    );
}

/// What the app's widgets report of themselves now, as Iced's own `operate` tasks see them.
fn scene<M, Theme>(
    content: &mut Element<'_, M, Theme>,
    tree: &mut Tree,
    layout: Layout<'_>,
    renderer: &Renderer,
) -> Scene {
    let mut reports = Reports(Builder::default());
    content
        .as_widget_mut()
        .operate(tree, layout, renderer, &mut reports);
    reports.0.finish()
}

struct Reports(Builder);

impl Operation for Reports {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        let entered = self.0.enter();
        operate(self);
        if entered {
            self.0.leave();
        }
    }

    fn container(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
        self.0.report(Kind::Container, name(id), rect(bounds), None);
    }

    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        self.0
            .report_scrollable(name(id), rect(bounds), (translation.x, translation.y));
    }

    fn focusable(&mut self, id: Option<&widget::Id>, bounds: Rectangle, _: &mut dyn Focusable) {
        self.0.report(Kind::Focusable, name(id), rect(bounds), None);
    }

    fn text_input(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        state: &mut dyn TextInput,
    ) {
        let typed = Some(state.text().to_owned());
        self.0
            .report(Kind::TextInput, name(id), rect(bounds), typed);
    }

    fn text(&mut self, id: Option<&widget::Id>, bounds: Rectangle, text: &str) {
        self.0
            .report(Kind::Text, name(id), rect(bounds), Some(text.to_owned()));
    }

    fn custom(&mut self, id: Option<&widget::Id>, bounds: Rectangle, state: &mut dyn Any) {
        match iced_here::written(state) {
            Some(written) => self.0.mark(rect(bounds), written),
            None => self.0.report(Kind::Custom, name(id), rect(bounds), None),
        }
    }
}

/// The name an app gave a widget, which its code holds and an agent can search for. A
/// unique id tells nothing. Iced's `Id` shows its name through `Debug` only.
fn name(id: Option<&widget::Id>) -> Option<String> {
    let shown = format!("{:?}", id?);
    let quoted = shown.strip_prefix("Id(Custom(")?.strip_suffix("))")?;
    Some(quoted.trim_matches('"').to_owned())
}

fn rect(bounds: Rectangle) -> Rect {
    Rect::new(bounds.x, bounds.y, bounds.width, bounds.height)
}

fn rectangle(rect: Rect) -> Rectangle {
    Rectangle::new(
        Point::new(rect.x, rect.y),
        Size::new(rect.width, rect.height),
    )
}

fn shot(screenshot: &Screenshot) -> Shot {
    Shot {
        width: screenshot.size.width,
        height: screenshot.size.height,
        rgba: screenshot.rgba.to_vec(),
        scale_factor: screenshot.scale_factor,
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::{Space, button, column, container, row, text};

    use super::*;
    use crate::here;

    /// What a pick at the widget reading `words` captures, laid out as Iced lays out a
    /// window of 400×300.
    fn picked(mut page: Element<'_, (), iced::Theme>, words: &str) -> serde_json::Value {
        let renderer = Renderer::new(Font::DEFAULT, Pixels(16.0));
        let mut tree = Tree::new(&page);
        let limits = layout::Limits::new(Size::ZERO, Size::new(400.0, 300.0));
        let node = page.as_widget_mut().layout(&mut tree, &renderer, &limits);
        let scene = scene(&mut page, &mut tree, Layout::new(&node), &renderer);
        let root = scene.hit(1.0, 1.0)[0];
        let target = scene
            .within(root)
            .into_iter()
            .find(|node| {
                node.text.as_deref() == Some(words)
                    || words.is_empty() && node.kinds == [Kind::Widget]
            })
            .expect("the widget")
            .bounds;
        let at = (
            target.x + target.width / 2.0,
            target.y + target.height / 2.0,
        );
        let path = scene.hit(at.0, at.1);
        let capture = Capture::new(&scene, &path, (400.0, 300.0), TOOLKIT).unwrap();
        serde_json::to_value(capture).unwrap()
    }

    /// Builds widgets and marks them, as an app's helper does.
    #[track_caller]
    fn labelled(words: &str) -> Element<'_, (), iced::Theme> {
        here(container(text(words)).padding(4))
    }

    const LOCATED: u32 = line!();
    #[tasket_probe_macros::locate]
    fn located() -> Element<'static, (), iced::Theme> {
        column![
            text("Notes"),
            row![button(text("Clear")), Space::new().width(40).height(40)],
        ]
        .into()
    }

    #[test]
    fn locate_marks_each_item_of_a_layout_where_it_is_written() {
        let json = picked(located(), "Notes");
        assert_eq!(
            json["source"],
            serde_json::json!([{"file": file!(), "line": LOCATED + 4, "column": 13}])
        );
        // The button's mark is the closest; the row's is in the same file.
        let json = picked(located(), "Clear");
        assert_eq!(
            json["source"],
            serde_json::json!([{"file": file!(), "line": LOCATED + 5, "column": 18}])
        );
    }

    #[test]
    fn a_pick_tells_where_the_widget_or_the_one_around_it_is_written() {
        let line = line!();
        let page = || -> Element<'_, (), iced::Theme> {
            column![
                text("Notes"),
                here(button(text("Clear"))),
                labelled("Milk"),
                here(Space::new().width(40).height(40)),
            ]
            .into()
        };
        let file = file!();

        // The words in the button take its mark.
        let json = picked(page(), "Clear");
        assert_eq!(json["widget"]["text"], "Clear");
        assert_eq!(
            json["source"],
            serde_json::json!([{"file": file, "line": line + 4, "column": 17}])
        );
        // Through a helper with `#[track_caller]`, the place is where the helper is called.
        let json = picked(page(), "Milk");
        assert_eq!(json["source"][0]["line"], line + 5);
        // A widget that reports nothing of itself stands as its mark.
        let json = picked(page(), "");
        assert_eq!(json["widget"]["kinds"], serde_json::json!(["widget"]));
        assert_eq!(json["source"][0]["line"], line + 6);
        // Unmarked, it tells no place.
        assert!(picked(page(), "Notes").get("source").is_none());
    }

    #[test]
    fn digits_choose_by_their_place_on_the_keyboard() {
        assert_eq!(number(Physical::Code(Code::Digit1)), Some(0));
        assert_eq!(number(Physical::Code(Code::Numpad9)), Some(8));
        assert_eq!(number(Physical::Code(Code::Digit0)), None);
        assert_eq!(number(Physical::Code(Code::KeyA)), None);
    }

    #[test]
    fn only_a_name_the_app_gave_is_kept() {
        assert_eq!(
            name(Some(&widget::Id::new("set-up"))).as_deref(),
            Some("set-up")
        );
        assert_eq!(name(Some(&widget::Id::unique())), None);
        assert_eq!(name(None), None);
    }
}

//! The picker for Iced 0.14. `Probe` lives in the app's state, and `Probe::wrap` puts a
//! widget around the app's root element. While picking, that widget outlines the widget
//! under the pointer and keeps the app's own clicks and keys from it; the pointer still
//! hovers and the wheel still scrolls, so the user can reach what they mean to pick.

use std::any::Any;
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::text::{self, Renderer as _, Text};
use iced::advanced::widget::operation::{Focusable, Scrollable, TextInput};
use iced::advanced::widget::{self, Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay};
use iced::futures::channel::{mpsc, oneshot};
use iced::keyboard::{self, Key, key::Named};
use iced::window::{self, Screenshot};
use iced::{
    Border, Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size,
    Subscription, Task, Vector, alignment, mouse,
};

use crate::capture::{App, Capture};
use crate::link::{self, Link, Note, Tell};
use crate::scene::{Builder, Kind, Rect, Scene};
use crate::servers::Search;

const TOOLKIT: &str = "iced 0.14";
/// The colour of the extension's picker.
const ACCENT: Color = Color::from_rgb8(0x47, 0x50, 0xd4);
const LABEL_SIZE: f32 = 11.0;
/// Kept around the widget in the cropped screenshot, in logical pixels, as the extension
/// keeps 32 CSS pixels.
const MARGIN: f32 = 32.0;

/// The picker's state, kept in the app's state in a dev build.
#[derive(Debug, Default)]
pub struct Probe {
    mode: Mode,
    /// The servers the app is registered with.
    links: Vec<Link>,
    /// Where the pick goes, by its link's serial: the server that asked for it. None for one
    /// started in the app with several servers, which is written to files until the crate
    /// asks which (Phase 8, step 3).
    to: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Off,
    Picking,
    /// Picked: the widget stays outlined until the screenshot is taken.
    Shooting(Rectangle),
}

/// What the probe's widget and tasks tell the probe, through the app's own message.
#[derive(Debug, Clone)]
pub struct Message(Inner);

#[derive(Debug, Clone)]
enum Inner {
    Toggle,
    Stop,
    Picked(Arc<Capture>),
    /// With where it goes, taken when the widget was picked: another server may ask for a
    /// pick while the screenshot is taken.
    Shot(Arc<Capture>, Screenshot, Option<u64>),
    Written(Result<PathBuf, String>),
    Sent(Result<String, String>),
    Note(Note),
}

impl Probe {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message.0 {
            Inner::Toggle => {
                self.mode = match self.mode {
                    Mode::Picking => Mode::Off,
                    Mode::Off | Mode::Shooting(_) => Mode::Picking,
                };
                self.to = match self.links.as_slice() {
                    [only] if self.mode == Mode::Picking => Some(only.serial),
                    _ => None,
                };
                Task::none()
            }
            Inner::Stop => {
                self.mode = Mode::Off;
                self.to = None;
                Task::none()
            }
            Inner::Picked(capture) => {
                let bounds = capture.bounds();
                self.mode = Mode::Shooting(Rectangle::new(
                    Point::new(bounds.x, bounds.y),
                    Size::new(bounds.width, bounds.height),
                ));
                let to = self.to.take();
                // The window opened last: one window is all the spike knows of.
                window::latest().then(move |window| {
                    let capture = capture.clone();
                    match window {
                        Some(window) => window::screenshot(window)
                            .map(move |shot| Message(Inner::Shot(capture.clone(), shot, to))),
                        None => Task::done(Message(Inner::Written(Err(
                            "the app has no window to take a screenshot of".into(),
                        )))),
                    }
                })
            }
            Inner::Shot(capture, shot, to) => {
                self.shot();
                match self
                    .links
                    .iter()
                    .find(|link| Some(link.serial) == to)
                    .cloned()
                {
                    Some(link) => {
                        Task::perform(off_thread(move || send(&link, &capture, &shot)), |sent| {
                            Message(Inner::Sent(sent))
                        })
                    }
                    None => Task::perform(write(capture, shot), |written| {
                        Message(Inner::Written(written))
                    }),
                }
            }
            Inner::Written(written) => {
                self.shot();
                match written {
                    Ok(folder) => eprintln!("tasket-probe: the pick is in {}", folder.display()),
                    Err(err) => eprintln!("tasket-probe: the pick was not written: {err}"),
                }
                Task::none()
            }
            Inner::Sent(sent) => {
                match sent {
                    Ok(told) => eprintln!("tasket-probe: {told}"),
                    Err(err) => eprintln!("tasket-probe: the pick was not sent: {err}"),
                }
                Task::none()
            }
            Inner::Note(note) => self.heard(note),
        }
    }

    fn heard(&mut self, note: Note) -> Task<Message> {
        match note {
            Note::Found(found) => eprintln!("tasket-probe: {found}"),
            Note::Linked(link) => {
                eprintln!(
                    "tasket-probe: Tasket at {} can ask this app to pick",
                    link.data_dir.display()
                );
                self.links.retain(|linked| linked.serial != link.serial);
                self.links.push(link);
            }
            Note::Unlinked { serial } => self.links.retain(|link| link.serial != serial),
            Note::Pick { serial } => {
                self.mode = Mode::Picking;
                self.to = Some(serial);
                // The user turns from Tasket to this window to pick in it.
                return window::latest()
                    .then(|window| window.map_or_else(Task::none, window::gain_focus));
            }
        }
        Task::none()
    }

    /// Takes the outline down once the screenshot is taken, unless picking started again
    /// in the meantime.
    fn shot(&mut self) {
        if matches!(self.mode, Mode::Shooting(_)) {
            self.mode = Mode::Off;
        }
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
            mode: self.mode,
        })
    }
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
        let passes = self.mode != Mode::Picking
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
        if self.mode == Mode::Picking {
            return mouse::Interaction::Crosshair;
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
            (Mode::Picking, Some(target)) => (target.bounds, Some(target.label.as_str())),
            // The screenshot shows the widget outlined, as the extension's does.
            (Mode::Shooting(bounds), _) => (bounds, None),
            (Mode::Picking, None) | (Mode::Off, _) => return,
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
            if let Some(label) = label {
                draw_label(renderer, label, bounds, *viewport);
            }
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

/// Above the outline, or below it when it reaches the window's top.
fn draw_label(renderer: &mut Renderer, label: &str, bounds: Rectangle, viewport: Rectangle) {
    let height = (LABEL_SIZE * 1.8).round();
    // Monospace glyphs are about 0.6 of their size wide.
    let width = (label.chars().count() as f32 * LABEL_SIZE * 0.62 + 10.0).round();
    let y = if bounds.y - viewport.y >= height + 2.0 {
        bounds.y - height - 2.0
    } else {
        bounds.y + bounds.height + 2.0
    };
    let x = bounds
        .x
        .min(viewport.x + viewport.width - width)
        .max(viewport.x);
    let back = Rectangle::new(Point::new(x, y), Size::new(width, height));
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
        Point::new(x + 5.0, y + height / 2.0),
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

    fn custom(&mut self, id: Option<&widget::Id>, bounds: Rectangle, _: &mut dyn Any) {
        self.0.report(Kind::Custom, name(id), rect(bounds), None);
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

/// The capture with the screenshot's scale factor, and the widget cut out of the
/// screenshot with a margin, as the extension cuts an element.
fn cut(capture: &Capture, shot: &Screenshot) -> Result<(Capture, Screenshot), String> {
    let mut capture = capture.clone();
    capture.set_scale_factor(shot.scale_factor);
    let scale = shot.scale_factor;
    let bounds = capture.bounds();
    let edge = |logical: f32, most: u32| ((logical * scale).round().max(0.0) as u32).min(most);
    let left = edge(bounds.x - MARGIN, shot.size.width);
    let top = edge(bounds.y - MARGIN, shot.size.height);
    let right = edge(bounds.x + bounds.width + MARGIN, shot.size.width);
    let bottom = edge(bounds.y + bounds.height + MARGIN, shot.size.height);
    let region = Rectangle {
        x: left,
        y: top,
        width: right.saturating_sub(left),
        height: bottom.saturating_sub(top),
    };
    let widget = shot
        .crop(region)
        .map_err(|err| format!("cutting the widget out of the screenshot: {err}"))?;
    Ok((capture, widget))
}

fn send(link: &Link, capture: &Capture, shot: &Screenshot) -> Result<String, String> {
    let (capture, widget) = cut(capture, shot)?;
    let png = encode(&widget).map_err(|err| format!("encoding the screenshot: {err}"))?;
    let capture = serde_json::to_value(&capture).map_err(|err| err.to_string())?;
    link.send(&capture, &png)
}

/// The capture as JSON, the window's screenshot and the widget's.
async fn write(capture: Arc<Capture>, shot: Screenshot) -> Result<PathBuf, String> {
    let (capture, widget) = cut(&capture, &shot)?;
    let folder = folder()?;
    save_png(&folder.join("widget.png"), &widget)?;
    save_png(&folder.join("window.png"), &shot)?;
    let json = serde_json::to_vec_pretty(&capture).map_err(|err| err.to_string())?;
    let path = folder.join("capture.json");
    std::fs::write(&path, json).map_err(|err| format!("writing {}: {err}", path.display()))?;
    Ok(folder)
}

/// A folder for each pick, under the runtime dir, which only the user can read.
/// No folder shared with other users, such as `/tmp`, where another could set one up first.
fn folder() -> Result<PathBuf, String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or("XDG_RUNTIME_DIR is not set: there is no folder of the user's own to write to")?;
    let base = PathBuf::from(runtime).join("tasket-probe");
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let folder = base.join(format!("{}-{millis}", std::process::id()));
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(&folder)
        .map_err(|err| format!("making {}: {err}", folder.display()))?;
    Ok(folder)
}

fn save_png(path: &Path, shot: &Screenshot) -> Result<(), String> {
    let failed = |err: &dyn Display| format!("writing {}: {err}", path.display());
    let png = encode(shot).map_err(|err| failed(&err))?;
    std::fs::write(path, png).map_err(|err| failed(&err))
}

fn encode(shot: &Screenshot) -> Result<Vec<u8>, png::EncodingError> {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, shot.size.width, shot.size.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&shot.rgba)?;
    writer.finish()?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;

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

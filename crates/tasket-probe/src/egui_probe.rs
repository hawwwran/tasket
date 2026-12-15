//! The picker for egui 0.33. `Probe` lives in the app's state and takes two calls a frame:
//! `input` from eframe's `App::raw_input_hook`, before egui reads the frame's input, and
//! `show` at the end of `App::update`, once the app's own widgets are laid out. While
//! picking, `input` keeps the app's clicks and keys from it; the pointer still hovers and
//! the wheel still scrolls, so the user can reach what they mean to pick. `show` outlines
//! the widget under the pointer, or lists the servers to choose from, over the window.
//!
//! egui keeps no names of its widgets and, in an ordinary build, no types either: only the
//! rectangle of every `Ui` and widget of the pass, what it senses and what of it is in
//! view. Which holds which comes from those, as egui registers a `Ui` before what is in
//! it, and the words come from the texts the pass painted.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use egui::epaint::{CornerRadius, Shadow, Shape, StrokeKind};
use egui::{
    Align2, Color32, ColorImage, Context, CursorIcon, Event, FontId, Id, Key, LayerId, Modifiers,
    Order, Painter, PointerButton, Pos2, RawInput, Sense, Stroke, UserData, ViewportCommand,
    WidgetRect, pos2, vec2,
};

use crate::capture::{App, Capture};
use crate::deliver::{Shot, deliver};
use crate::link::{self, Link, Note, Tell};
use crate::overlay::{self as look, ASK, Choice, HOW, LABEL_SIZE, LIST_TEXT, List};
use crate::picker::{Mode, Picker};
use crate::scene::{Builder, Kind, Rect, Scene};
use crate::servers::Search;

const TOOLKIT: &str = "egui 0.33";
const ACCENT: Color32 = rgb(look::ACCENT);
const INK: Color32 = rgb(look::INK);
const MUTED: Color32 = rgb(look::MUTED);
/// The outline's fill and a hovered row's: the accent at an eighth.
const TINT: Color32 =
    Color32::from_rgba_unmultiplied_const(look::ACCENT[0], look::ACCENT[1], look::ACCENT[2], 31);
/// A screenshot that has not come by then never will: the backend takes none.
const SHOT_WAIT: Duration = Duration::from_secs(3);

const fn rgb([red, green, blue]: [u8; 3]) -> Color32 {
    Color32::from_rgb(red, green, blue)
}

type Deliver = dyn Fn(&Capture, &Shot, Option<&Link>) -> Result<String, String> + Send + Sync;

/// The picker's state, kept in the app's state in a dev build.
pub struct Probe {
    picker: Picker,
    /// What the watcher and the links tell; none until `show` first runs.
    notes: Option<mpsc::Receiver<Note>>,
    /// Lowered when the probe goes, which ends the watcher and the links.
    alive: Arc<AtomicBool>,
    /// How many times Alt+Up moved from the widget under the pointer to its parent.
    level: usize,
    /// A click kept from the app, for `show` to pick with or choose a server by.
    click: Option<Pos2>,
    /// Buttons pressed while picking, whose release the app does not get either: it comes
    /// once picking has ended, and a widget that acts on release would take it as a click.
    held: Vec<PointerButton>,
    shooting: Option<Shooting>,
    /// How many screenshots the probe asked for.
    shots: u64,
    deliver: Arc<Deliver>,
}

/// A pick whose screenshot is on its way.
struct Shooting {
    /// Tells its screenshot from any other the app asks for.
    serial: u64,
    capture: Capture,
    /// Where it goes, taken when it was picked.
    to: Option<u64>,
    scale_factor: f32,
    since: Instant,
}

/// The user data of the probe's screenshots.
struct Snap(u64);

impl Default for Probe {
    fn default() -> Self {
        Self {
            picker: Picker::default(),
            notes: None,
            alive: Arc::new(AtomicBool::new(true)),
            level: 0,
            click: None,
            held: Vec::new(),
            shooting: None,
            shots: 0,
            deliver: Arc::new(deliver),
        }
    }
}

impl fmt::Debug for Probe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Probe")
            .field("picker", &self.picker)
            .field("level", &self.level)
            .finish_non_exhaustive()
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
    }
}

impl Probe {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes what is the picker's from the frame's input before egui reads it: the key,
    /// and while picking, the app's clicks and keys.
    pub fn input(&mut self, raw_input: &mut RawInput) {
        let modifiers = raw_input.modifiers;
        let events = std::mem::take(&mut raw_input.events);
        raw_input.events = events
            .into_iter()
            .filter(|event| self.passes(event, modifiers))
            .collect();
    }

    /// Outlines the widget under the pointer or lists the servers, picks on a click, and
    /// passes on what Tasket's servers ask. After the app's own widgets, which it reads.
    pub fn show(&mut self, ctx: &Context) {
        self.listen(ctx);
        let window = ctx.content_rect();
        let painter = ctx.layer_painter(LayerId::new(Order::Debug, Id::new("tasket-probe")));
        let click = self.click.take();
        match self.picker.mode() {
            Mode::Off => self.level = 0,
            Mode::Choosing => self.show_list(ctx, &painter, window, click),
            Mode::Picking => self.show_pick(ctx, &painter, window, click),
            Mode::Shooting(bounds) => {
                // The screenshot shows the widget outlined, as the extension's does.
                outline(&painter, egui_rect(bounds), None, window);
                match &self.shooting {
                    // eframe hands the screenshot back in the input of a frame to come.
                    Some(shooting) if shooting.since.elapsed() < SHOT_WAIT => {
                        ctx.request_repaint();
                    }
                    _ => {
                        self.shooting = None;
                        self.picker.shot();
                        eprintln!("tasket-probe: the pick was not taken: no screenshot came");
                    }
                }
            }
        }
    }

    /// Whether the app gets `event`. What is the picker's, it takes.
    fn passes(&mut self, event: &Event, modifiers: Modifiers) -> bool {
        if is_toggle(event, modifiers) {
            self.picker.toggle();
            return false;
        }
        if let Event::Screenshot {
            user_data, image, ..
        } = event
            && let Some(&Snap(serial)) = user_data
                .data
                .as_ref()
                .and_then(|data| data.downcast_ref::<Snap>())
        {
            self.shot(serial, Arc::clone(image));
            return false;
        }
        if let Event::PointerButton {
            button,
            pressed: false,
            ..
        } = event
            && let Some(at) = self.held.iter().position(|held| held == button)
        {
            self.held.remove(at);
            return false;
        }
        match self.picker.mode() {
            Mode::Choosing | Mode::Picking => self.take(event),
            Mode::Off | Mode::Shooting(_) => true,
        }
    }

    /// While the user picks or chooses, keys and clicks are the picker's. Pointer moves
    /// and the wheel pass.
    fn take(&mut self, event: &Event) -> bool {
        match event {
            Event::Key {
                key,
                physical_key,
                pressed: true,
                modifiers,
                ..
            } => match (self.picker.mode(), key) {
                (_, Key::Escape) => self.picker.stop(),
                (Mode::Picking, Key::ArrowUp) if modifiers.alt => self.level += 1,
                (Mode::Picking, Key::ArrowDown) if modifiers.alt => {
                    self.level = self.level.saturating_sub(1);
                }
                // By the key's place: on a Czech layout the digit row types letters.
                (Mode::Choosing, _) => {
                    let row = number(physical_key.unwrap_or(*key));
                    if let Some(choice) =
                        row.and_then(|row| self.picker.choices().get(row).cloned())
                    {
                        self.picker.chose(choice.serial);
                    }
                }
                _ => {}
            },
            Event::PointerButton {
                pos,
                button,
                pressed: true,
                ..
            } => {
                self.held.push(*button);
                if *button == PointerButton::Primary {
                    self.click = Some(*pos);
                }
            }
            Event::PointerMoved(_) => {
                self.level = 0;
                return true;
            }
            Event::Key { .. }
            | Event::Text(_)
            | Event::Copy
            | Event::Cut
            | Event::Paste(_)
            | Event::Ime(_)
            | Event::PointerButton { .. } => {}
            _ => return true,
        }
        false
    }

    /// Passes on what the watcher and the links told since the last frame, starting the
    /// watcher at the first.
    fn listen(&mut self, ctx: &Context) {
        let alive = &self.alive;
        let notes = self.notes.get_or_insert_with(|| watch(ctx, alive));
        while let Ok(note) = notes.try_recv() {
            if self.picker.heard(note) {
                // The user turns from Tasket to this window to pick in it.
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
        }
    }

    fn show_list(
        &mut self,
        ctx: &Context,
        painter: &Painter,
        window: egui::Rect,
        click: Option<Pos2>,
    ) {
        let choices = self.picker.choices();
        let list = List::new(&choices, rect(window));
        if let Some(at) = click {
            // A click off the list closes it, as Esc does.
            match list.row_at(at.x, at.y).and_then(|row| choices.get(row)) {
                Some(choice) => self.picker.chose(choice.serial),
                None => self.picker.stop(),
            }
            ctx.request_repaint();
            return;
        }
        let pointer = ctx.input(|input| input.pointer.hover_pos());
        let hovered = pointer.and_then(|at| list.row_at(at.x, at.y));
        ctx.set_cursor_icon(match hovered {
            Some(_) => CursorIcon::PointingHand,
            None => CursorIcon::Default,
        });
        draw_list(painter, &list, &choices, hovered, window);
    }

    fn show_pick(
        &mut self,
        ctx: &Context,
        painter: &Painter,
        window: egui::Rect,
        click: Option<Pos2>,
    ) {
        ctx.set_cursor_icon(CursorIcon::Crosshair);
        let Some(at) = click.or_else(|| ctx.input(|input| input.pointer.hover_pos())) else {
            return;
        };
        // A window drawn over a panel hides the panel's widgets under it.
        let layer = ctx.layer_id_at(at).unwrap_or_else(LayerId::background);
        let scene = scene(ctx, layer);
        let path = scene.hit(at.x, at.y);
        // No further up than the layer's outermost widget.
        let (kept, moved) = scene.raise(&path, self.level);
        self.level = moved;
        let size = (window.width(), window.height());
        let Some(capture) = Capture::new(&scene, &path[..kept], size, TOOLKIT) else {
            return;
        };
        let bounds = egui_rect(capture.bounds());
        if click.is_none() {
            outline(painter, bounds, Some(&capture.label()), window);
            return;
        }
        let to = self.picker.picked(capture.bounds());
        self.shots += 1;
        self.shooting = Some(Shooting {
            serial: self.shots,
            capture,
            to,
            scale_factor: ctx.pixels_per_point(),
            since: Instant::now(),
        });
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::new(Snap(self.shots))));
        outline(painter, bounds, None, window);
        ctx.request_repaint();
    }

    /// The screenshot `serial` came: the pick goes where it was meant to, off the frame.
    fn shot(&mut self, serial: u64, image: Arc<ColorImage>) {
        let Some(shooting) = self.shooting.take_if(|shooting| shooting.serial == serial) else {
            return;
        };
        self.picker.shot();
        let link = self.picker.link(shooting.to);
        let deliver = Arc::clone(&self.deliver);
        let spawned = std::thread::Builder::new()
            .name("tasket-probe pick".into())
            .spawn(move || {
                let shot = Shot {
                    width: image.size[0] as u32,
                    height: image.size[1] as u32,
                    rgba: image
                        .pixels
                        .iter()
                        .flat_map(Color32::to_srgba_unmultiplied)
                        .collect(),
                    scale_factor: shooting.scale_factor,
                };
                match deliver(&shooting.capture, &shot, link.as_ref()) {
                    Ok(told) | Err(told) => eprintln!("tasket-probe: {told}"),
                }
            });
        if let Err(err) = spawned {
            eprintln!("tasket-probe: the pick was not taken: {err}");
        }
    }
}

/// Watches on a thread of its own; it ends once the probe has gone.
fn watch(ctx: &Context, alive: &Arc<AtomicBool>) -> mpsc::Receiver<Note> {
    let (sender, receiver) = mpsc::channel();
    let notes = Notes {
        sender,
        ctx: ctx.clone(),
        alive: Arc::clone(alive),
    };
    let spawned = std::thread::Builder::new()
        .name("tasket-probe".into())
        .spawn(move || link::watch(&Search::from_env(), &App::this(TOOLKIT), &notes));
    if let Err(err) = spawned {
        eprintln!("tasket-probe: cannot look for Tasket servers: {err}");
    }
    receiver
}

#[derive(Clone)]
struct Notes {
    sender: mpsc::Sender<Note>,
    ctx: Context,
    alive: Arc<AtomicBool>,
}

impl Tell for Notes {
    fn tell(&self, note: Note) -> bool {
        let heard = self.sender.send(note).is_ok();
        // egui runs no frame until something happens, and a server's note is something.
        self.ctx.request_repaint();
        heard
    }

    fn deaf(&self) -> bool {
        !self.alive.load(Ordering::Relaxed)
    }
}

/// Ctrl+Shift+C, the key that inspects an element in Chrome's developer tools. egui-winit
/// turns Ctrl+C into a copy, Shift or not, and sends no key for it.
fn is_toggle(event: &Event, modifiers: Modifiers) -> bool {
    let held = |modifiers: Modifiers| modifiers.ctrl && modifiers.shift && !modifiers.alt;
    match event {
        Event::Copy => held(modifiers),
        Event::Key {
            key: Key::C,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } => held(*modifiers),
        _ => false,
    }
}

/// Which row a digit key chooses, from 0.
fn number(key: Key) -> Option<usize> {
    const DIGITS: [Key; 9] = [
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
        Key::Num8,
        Key::Num9,
    ];
    DIGITS.iter().position(|&digit| digit == key)
}

/// A widget of the pass, or a text it painted, with the ones in it.
struct Item {
    bounds: egui::Rect,
    visible: Option<egui::Rect>,
    kinds: Vec<Kind>,
    text: Option<String>,
    children: Vec<usize>,
}

/// What `layer` holds in this pass: the rectangles egui keeps of its `Ui`s and widgets,
/// nested by which holds which, and the texts painted in them.
fn scene(ctx: &Context, layer: LayerId) -> Scene {
    let to_global = ctx.layer_transform_to_global(layer);
    let place = |rect: egui::Rect| to_global.map_or(rect, |transform| transform * rect);
    let widgets: Vec<WidgetRect> = ctx.viewport(|viewport| {
        viewport
            .this_pass
            .widgets
            .get_layer(layer)
            .copied()
            .collect()
    });
    let mut texts = Vec::new();
    ctx.graphics(|graphics| {
        if let Some(list) = graphics.get(layer) {
            for clipped in list.all_entries() {
                painted(&clipped.shape, clipped.clip_rect, &mut texts);
            }
        }
    });

    let mut items: Vec<Item> = Vec::new();
    let mut roots = Vec::new();
    // egui registers a `Ui` when it is made, before what is put in it, and gives it its
    // rectangle once it is done: the widgets that hold one registered before it are its
    // parents.
    let mut open: Vec<usize> = Vec::new();
    for widget in widgets {
        let bounds = place(widget.rect);
        if !bounds.is_positive() {
            continue;
        }
        while open
            .last()
            .is_some_and(|&last| !items[last].bounds.contains_rect(bounds))
        {
            open.pop();
        }
        let index = items.len();
        items.push(Item {
            bounds,
            visible: positive(place(widget.interact_rect)),
            kinds: kinds(widget.sense),
            text: None,
            children: Vec::new(),
        });
        match open.last() {
            Some(&parent) => items[parent].children.push(index),
            None => roots.push(index),
        }
        open.push(index);
    }
    let widgets = items.len();
    for (bounds, clip, words) in texts {
        let bounds = place(bounds);
        let holder = around(&items[..widgets], &roots, bounds.center()).pop();
        let index = items.len();
        items.push(Item {
            bounds,
            visible: positive(bounds.intersect(place(clip))),
            kinds: vec![Kind::Text],
            text: Some(words),
            children: Vec::new(),
        });
        match holder {
            Some(holder) => items[holder].children.push(index),
            None => roots.push(index),
        }
    }
    // In reading order, which is what an agent reads a section's first words by: egui
    // registers a window's title bar after what is in the window. Of two at one place, the
    // one registered later stays later, drawn over the other.
    let places: Vec<Pos2> = items.iter().map(|item| item.bounds.min).collect();
    let order = |a: &usize, b: &usize| {
        let (a, b) = (places[*a], places[*b]);
        a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
    };
    roots.sort_by(order);
    for item in &mut items {
        item.children.sort_by(order);
    }

    let mut builder = Builder::default();
    for &root in &roots {
        report(&mut builder, &items, root);
    }
    builder.finish()
}

/// The texts in `shape`, each with its rectangle and its clip.
fn painted(shape: &Shape, clip: egui::Rect, into: &mut Vec<(egui::Rect, egui::Rect, String)>) {
    match shape {
        Shape::Text(text) => {
            let words = text.galley.text();
            if !words.trim().is_empty() {
                let bounds = text.galley.rect.translate(text.pos.to_vec2());
                into.push((bounds, clip, words.to_owned()));
            }
        }
        Shape::Vec(shapes) => {
            for shape in shapes {
                painted(shape, clip, into);
            }
        }
        _ => {}
    }
}

/// The widgets around `point`, outermost first, by the rule `Scene::hit` follows: the one
/// that leads deepest, and of two as deep the later. egui registers some widgets as large
/// as the window after all the others.
fn around(widgets: &[Item], candidates: &[usize], point: Pos2) -> Vec<usize> {
    let mut best = Vec::new();
    for &index in candidates {
        if index >= widgets.len() || !widgets[index].bounds.contains(point) {
            continue;
        }
        let mut path = vec![index];
        path.extend(around(widgets, &widgets[index].children, point));
        if path.len() >= best.len() {
            best = path;
        }
    }
    best
}

/// What a widget senses is all egui tells of what it is.
fn kinds(sense: Sense) -> Vec<Kind> {
    let mut kinds = Vec::new();
    if sense.senses_click() {
        kinds.push(Kind::Clickable);
    }
    if sense.senses_drag() {
        kinds.push(Kind::Draggable);
    }
    if sense.is_focusable() {
        kinds.push(Kind::Focusable);
    }
    if kinds.is_empty() {
        kinds.push(Kind::Container);
    }
    kinds
}

fn report(builder: &mut Builder, items: &[Item], index: usize) {
    let item = &items[index];
    // A widget reported again as large is one widget of several kinds.
    for &kind in &item.kinds {
        builder.report_visible(
            kind,
            rect(item.bounds),
            item.visible.map(rect),
            item.text.clone(),
        );
    }
    if !item.children.is_empty() && builder.enter() {
        for &child in &item.children {
            report(builder, items, child);
        }
        builder.leave();
    }
}

fn positive(rect: egui::Rect) -> Option<egui::Rect> {
    rect.is_positive().then_some(rect)
}

fn rect(rect: egui::Rect) -> Rect {
    Rect::new(rect.min.x, rect.min.y, rect.width(), rect.height())
}

fn egui_rect(rect: Rect) -> egui::Rect {
    egui::Rect::from_min_size(pos2(rect.x, rect.y), vec2(rect.width, rect.height))
}

fn outline(painter: &Painter, bounds: egui::Rect, label: Option<&str>, window: egui::Rect) {
    painter.rect(
        bounds,
        CornerRadius::same(3),
        TINT,
        Stroke::new(2.0_f32, ACCENT),
        StrokeKind::Inside,
    );
    if let Some(label) = label {
        let back = egui_rect(look::label_box(label, rect(bounds), rect(window)));
        painter.rect_filled(back, CornerRadius::same(4), ACCENT);
        let at = pos2(back.left() + 5.0, back.center().y);
        let font = FontId::monospace(LABEL_SIZE);
        painter
            .with_clip_rect(back)
            .text(at, Align2::LEFT_CENTER, label, font, Color32::WHITE);
    }
}

/// Over the window dimmed, as a dialog stands.
fn draw_list(
    painter: &Painter,
    list: &List,
    choices: &[Choice],
    hovered: Option<usize>,
    window: egui::Rect,
) {
    painter.rect_filled(window, CornerRadius::ZERO, Color32::from_black_alpha(64));
    let bounds = egui_rect(list.bounds);
    let shadow = Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(77),
    };
    painter.add(shadow.as_shape(bounds, CornerRadius::same(8)));
    let border = Stroke::new(1.0_f32, ACCENT);
    painter.rect(
        bounds,
        CornerRadius::same(8),
        Color32::WHITE,
        border,
        StrokeKind::Inside,
    );
    let words = FontId::proportional(LIST_TEXT);
    print(painter, ASK, words.clone(), INK, egui_rect(list.ask));
    for (index, (choice, &row)) in choices.iter().zip(&list.rows).enumerate() {
        let row = egui_rect(row);
        if hovered == Some(index) {
            painter.rect_filled(row, CornerRadius::same(4), TINT);
        }
        let text = egui::Rect::from_min_max(pos2(row.left() + 6.0, row.top()), row.max);
        print(
            painter,
            &choice.line,
            FontId::monospace(LIST_TEXT),
            INK,
            text,
        );
    }
    print(painter, HOW, words, MUTED, egui_rect(list.how));
}

/// One line of the list, on the left of `bounds` and cut at its edge.
fn print(painter: &Painter, line: &str, font: FontId, color: Color32, bounds: egui::Rect) {
    let at = pos2(bounds.left(), bounds.center().y);
    painter
        .with_clip_rect(bounds)
        .text(at, Align2::LEFT_CENTER, line, font, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Button, ViewportId};
    use serde_json::{Value, json};

    const SIZE: egui::Vec2 = vec2(400.0, 300.0);
    const CTRL_SHIFT: Modifiers = Modifiers {
        ctrl: true,
        shift: true,
        command: true,
        ..Modifiers::NONE
    };

    type Picks = mpsc::Receiver<(Value, Option<u16>)>;

    /// A probe that looks for no servers: the test links it to stand-ins through the
    /// sender, and gets its picks as JSON with the port of the server each went to.
    fn probe() -> (Probe, mpsc::Sender<Note>, Picks) {
        let (notes, heard) = mpsc::channel();
        let (picked, picks) = mpsc::channel();
        let mut probe = Probe::new();
        probe.notes = Some(heard);
        probe.deliver = Arc::new(move |capture, _, link| {
            let json = serde_json::to_value(capture).unwrap();
            picked.send((json, link.map(|link| link.port))).unwrap();
            Ok("taken".into())
        });
        (probe, notes, picks)
    }

    /// A small app of notes, which counts its clicks on Clear and keeps what input reached it.
    struct Page {
        cleared: usize,
        clear: egui::Rect,
        events: Vec<Event>,
    }

    impl Default for Page {
        fn default() -> Self {
            Self {
                cleared: 0,
                clear: egui::Rect::NOTHING,
                events: Vec::new(),
            }
        }
    }

    impl Page {
        fn ui(&mut self, ctx: &Context) {
            self.events.extend(ctx.input(|input| input.events.clone()));
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.heading("Notes");
                ui.horizontal(|ui| {
                    let _ = ui.button("Add note");
                    let clear = ui.button("Clear");
                    if clear.clicked() {
                        self.cleared += 1;
                    }
                    self.clear = clear.rect;
                });
                ui.label("Milk");
            });
        }
    }

    /// One frame of an eframe app: the input through the probe, the app, then the probe.
    fn frame(
        ctx: &Context,
        probe: &mut Probe,
        events: Vec<Event>,
        modifiers: Modifiers,
        mut app: impl FnMut(&Context),
    ) -> egui::FullOutput {
        let mut raw_input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, SIZE)),
            events,
            modifiers,
            ..RawInput::default()
        };
        probe.input(&mut raw_input);
        ctx.run(raw_input, |ctx| {
            app(ctx);
            probe.show(ctx);
        })
    }

    fn click(at: Pos2) -> Vec<Event> {
        [true, false]
            .map(|pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            })
            .into()
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// The screenshot the frame asked for, as eframe hands it back in the next one.
    fn screenshot(output: &egui::FullOutput) -> Event {
        let commands = &output.viewport_output[&ViewportId::ROOT].commands;
        let user_data = commands
            .iter()
            .find_map(|command| match command {
                ViewportCommand::Screenshot(user_data) => Some(user_data.clone()),
                _ => None,
            })
            .expect("the frame asked for no screenshot");
        Event::Screenshot {
            viewport_id: ViewportId::ROOT,
            user_data,
            image: Arc::new(ColorImage::filled([400, 300], Color32::WHITE)),
        }
    }

    /// Picks the widget at `at`, the key started and the pointer there first.
    fn pick(ctx: &Context, probe: &mut Probe, at: Pos2, app: &mut impl FnMut(&Context)) {
        frame(
            ctx,
            probe,
            vec![Event::PointerMoved(at)],
            Modifiers::NONE,
            &mut *app,
        );
        let shooting = frame(ctx, probe, click(at), Modifiers::NONE, &mut *app);
        assert!(matches!(probe.picker.mode(), Mode::Shooting(_)));
        frame(
            ctx,
            probe,
            vec![screenshot(&shooting)],
            Modifiers::NONE,
            &mut *app,
        );
        assert_eq!(probe.picker.mode(), Mode::Off);
    }

    fn picked(picks: &Picks) -> (Value, Option<u16>) {
        picks
            .recv_timeout(Duration::from_secs(5))
            .expect("no pick came")
    }

    #[test]
    fn a_click_picks_the_words_under_it_and_the_app_gets_none_of_it() {
        let (ctx, (mut probe, _notes, picks)) = (Context::default(), probe());
        let mut page = Page::default();
        let mut app = |ctx: &Context| page.ui(ctx);
        frame(&ctx, &mut probe, vec![], Modifiers::NONE, &mut app);
        // egui-winit sends Ctrl+Shift+C as a copy.
        frame(&ctx, &mut probe, vec![Event::Copy], CTRL_SHIFT, &mut app);
        assert_eq!(probe.picker.mode(), Mode::Picking);
        let at = page.clear.center();
        let mut app = |ctx: &Context| page.ui(ctx);
        pick(&ctx, &mut probe, at, &mut app);

        let (json, to) = picked(&picks);
        assert_eq!(to, None, "with no server, into files");
        assert_eq!(json["app"]["toolkit"], "egui 0.33");
        assert_eq!(json["widget"]["kinds"], json!(["text"]));
        assert_eq!(json["widget"]["text"], "Clear");
        let path = json["path"].as_array().unwrap();
        assert_eq!(
            path.last().unwrap()["kinds"],
            json!(["clickable", "focusable"]),
            "the button"
        );
        assert!(path.iter().any(|step| step["gist"] == "Notes"), "{path:?}");
        assert_eq!(page.cleared, 0, "the click was the picker's");
        let kept = |event: &Event| {
            matches!(
                event,
                Event::Copy | Event::PointerButton { .. } | Event::Screenshot { .. }
            )
        };
        assert!(!page.events.iter().any(kept), "{:?}", page.events);

        // Picking over, the app's clicks are its own again.
        let mut app = |ctx: &Context| page.ui(ctx);
        frame(&ctx, &mut probe, click(at), Modifiers::NONE, &mut app);
        assert_eq!(page.cleared, 1);
    }

    #[test]
    fn alt_up_picks_the_button_around_its_words() {
        let (ctx, (mut probe, _notes, picks)) = (Context::default(), probe());
        let mut page = Page::default();
        let mut app = |ctx: &Context| page.ui(ctx);
        frame(&ctx, &mut probe, vec![Event::Copy], CTRL_SHIFT, &mut app);
        let at = page.clear.center();
        let mut app = |ctx: &Context| page.ui(ctx);
        frame(
            &ctx,
            &mut probe,
            vec![Event::PointerMoved(at)],
            Modifiers::NONE,
            &mut app,
        );
        let up = key(Key::ArrowUp, Modifiers::ALT);
        frame(&ctx, &mut probe, vec![up], Modifiers::ALT, &mut app);
        let shooting = frame(&ctx, &mut probe, click(at), Modifiers::NONE, &mut app);
        frame(
            &ctx,
            &mut probe,
            vec![screenshot(&shooting)],
            Modifiers::NONE,
            &mut app,
        );

        let (json, _) = picked(&picks);
        assert_eq!(json["widget"]["kinds"], json!(["clickable", "focusable"]));
        assert_eq!(json["widget"]["texts"], json!(["Clear"]));
    }

    #[test]
    fn the_key_lists_several_servers_and_a_digit_by_its_place_chooses() {
        let (ctx, (mut probe, notes, picks)) = (Context::default(), probe());
        for (serial, port) in [(1, 7788), (2, 7797)] {
            let link = Link::stand_in(serial, port, "/data");
            notes.send(Note::Linked(link)).unwrap();
        }
        let mut page = Page::default();
        let mut app = |ctx: &Context| page.ui(ctx);
        frame(&ctx, &mut probe, vec![], Modifiers::NONE, &mut app);
        frame(&ctx, &mut probe, vec![Event::Copy], CTRL_SHIFT, &mut app);
        assert_eq!(probe.picker.mode(), Mode::Choosing);
        // A click off the list closes it.
        frame(
            &ctx,
            &mut probe,
            click(pos2(2.0, 2.0)),
            Modifiers::NONE,
            &mut app,
        );
        assert_eq!(probe.picker.mode(), Mode::Off);

        frame(&ctx, &mut probe, vec![Event::Copy], CTRL_SHIFT, &mut app);
        // The digit row's second key, which a Czech layout types as a letter.
        let two = vec![key(Key::Num2, Modifiers::NONE), Event::Text("ě".into())];
        frame(&ctx, &mut probe, two, Modifiers::NONE, &mut app);
        assert_eq!(probe.picker.mode(), Mode::Picking);
        let at = page.clear.center();
        let mut app = |ctx: &Context| page.ui(ctx);
        pick(&ctx, &mut probe, at, &mut app);

        let (_, to) = picked(&picks);
        assert_eq!(to, Some(7797), "the second in port order");
        let typed = |event: &Event| matches!(event, Event::Key { .. } | Event::Text(_));
        assert!(!page.events.iter().any(typed), "{:?}", page.events);
    }

    #[test]
    fn a_window_hides_the_panel_under_it() {
        let (ctx, (mut probe, _notes, picks)) = (Context::default(), probe());
        let mut dark = false;
        let checkbox = std::cell::Cell::new(egui::Rect::NOTHING);
        let mut app = |ctx: &Context| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = ui.add_sized([380.0, 280.0], Button::new("Under"));
            });
            egui::Window::new("Settings")
                .fixed_pos([100.0, 100.0])
                .show(ctx, |ui| {
                    checkbox.set(ui.checkbox(&mut dark, "Dark mode").rect);
                });
        };
        for _ in 0..3 {
            frame(&ctx, &mut probe, vec![], Modifiers::NONE, &mut app);
        }
        frame(&ctx, &mut probe, vec![Event::Copy], CTRL_SHIFT, &mut app);
        pick(&ctx, &mut probe, checkbox.get().center(), &mut app);

        let (json, _) = picked(&picks);
        let told = json.to_string();
        assert!(told.contains("Dark mode"), "{told}");
        assert!(told.contains("Settings"), "the window's title: {told}");
        assert!(!told.contains("Under"), "{told}");
    }

    #[test]
    fn digits_count_from_one() {
        assert_eq!(number(Key::Num1), Some(0));
        assert_eq!(number(Key::Num9), Some(8));
        assert_eq!(number(Key::Num0), None);
        assert_eq!(number(Key::A), None);
    }
}

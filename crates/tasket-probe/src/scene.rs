//! A window's widgets as the toolkit reports them, in window coordinates, and the widget
//! under the pointer. Nothing here knows a toolkit, so that egui can fill it as Iced does.

use std::panic::Location;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rect {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Rect {
    const EMPTY: Rect = Rect::new(0.0, 0.0, 0.0, 0.0);

    pub(crate) const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub(crate) fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    #[cfg(any(feature = "iced", test))]
    fn shifted(self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.width, self.height)
    }

    /// The part of it inside `clip`, when there is one.
    #[cfg(any(feature = "iced", test))]
    fn within(self, clip: Rect) -> Option<Self> {
        let x = self.x.max(clip.x);
        let y = self.y.max(clip.y);
        let right = (self.x + self.width).min(clip.x + clip.width);
        let bottom = (self.y + self.height).min(clip.y + clip.height);
        (right > x && bottom > y).then(|| Self::new(x, y, right - x, bottom - y))
    }
}

/// What a widget reports itself as. Toolkits name no widget types: Iced's button reports
/// itself as a container, as its row and column do, and egui tells only what a widget
/// senses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Container,
    #[cfg(any(feature = "iced", test))]
    Scrollable,
    Focusable,
    #[cfg(any(feature = "iced", test))]
    TextInput,
    Text,
    #[cfg(any(feature = "iced", test))]
    Custom,
    /// One the app marked with where its code builds it, which reports nothing else of
    /// itself, as Iced's image and slider do not.
    #[cfg(any(feature = "iced", test))]
    Widget,
    #[cfg(feature = "egui")]
    Clickable,
    #[cfg(feature = "egui")]
    Draggable,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Container => "container",
            #[cfg(any(feature = "iced", test))]
            Kind::Scrollable => "scrollable",
            Kind::Focusable => "focusable",
            #[cfg(any(feature = "iced", test))]
            Kind::TextInput => "text input",
            Kind::Text => "text",
            #[cfg(any(feature = "iced", test))]
            Kind::Custom => "custom",
            #[cfg(any(feature = "iced", test))]
            Kind::Widget => "widget",
            #[cfg(feature = "egui")]
            Kind::Clickable => "clickable",
            #[cfg(feature = "egui")]
            Kind::Draggable => "draggable",
        }
    }
}

#[derive(Debug)]
pub(crate) struct Node {
    /// One widget may report itself twice: Iced's text input is also focusable.
    pub(crate) kinds: Vec<Kind>,
    pub(crate) id: Option<String>,
    /// Where it is drawn, scrolling counted.
    pub(crate) bounds: Rect,
    /// The part of it in view: none when a scrollable around it has it out of view.
    visible: Option<Rect>,
    /// A text's words, a text input's value.
    pub(crate) text: Option<String>,
    /// How far a scrollable has scrolled what is in it.
    scrolled: Option<(f32, f32)>,
    /// Where the app's code builds it, the place closest to the widget first, when the app
    /// marked it.
    pub(crate) written: Vec<&'static Location<'static>>,
    children: Vec<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct Scene {
    nodes: Vec<Node>,
    roots: Vec<usize>,
}

impl Scene {
    pub(crate) fn node(&self, index: usize) -> &Node {
        &self.nodes[index]
    }

    /// The innermost widget under the point, with the widgets around it, outermost first.
    ///
    /// Of the widgets under the point at one level, the one that leads deepest wins, and
    /// of two that lead as deep the later one, which is drawn over the earlier. Bounds are
    /// all a toolkit tells, so a layer that fills the window and lets the pointer through to
    /// the page under it must not hide the page.
    pub(crate) fn hit(&self, x: f32, y: f32) -> Vec<usize> {
        self.deepest(&self.roots, x, y)
    }

    fn deepest(&self, candidates: &[usize], x: f32, y: f32) -> Vec<usize> {
        let mut best = Vec::new();
        for &index in candidates {
            let node = &self.nodes[index];
            if !node.visible.is_some_and(|visible| visible.contains(x, y)) {
                continue;
            }
            let mut path = vec![index];
            path.extend(self.deepest(&node.children, x, y));
            if path.len() >= best.len() {
                best = path;
            }
        }
        best
    }

    /// How much of `path` is left after `levels` moves up from its last widget, and how
    /// many moves that took. Each move goes to the nearest widget around that is drawn
    /// larger: one as large as the widget in it would look the same outlined, and Iced
    /// nests several such containers in a row.
    pub(crate) fn raise(&self, path: &[usize], levels: usize) -> (usize, usize) {
        let mut kept = path.len();
        for moved in 0..levels {
            let Some((&current, around)) = path[..kept].split_last() else {
                return (kept, moved);
            };
            let bounds = self.nodes[current].bounds;
            match around
                .iter()
                .rposition(|&index| self.nodes[index].bounds != bounds)
            {
                Some(larger) => kept = larger + 1,
                None => return (kept, moved),
            }
        }
        (kept, levels)
    }

    /// The widget and the widgets in it, in the order they were reported.
    pub(crate) fn within(&self, index: usize) -> Vec<&Node> {
        let mut nodes = Vec::new();
        self.gather(index, &mut nodes);
        nodes
    }

    fn gather<'a>(&'a self, index: usize, nodes: &mut Vec<&'a Node>) {
        let node = &self.nodes[index];
        nodes.push(node);
        for &child in &node.children {
            self.gather(child, nodes);
        }
    }

    /// The words of the widget and of the widgets in it, in the order they were reported.
    pub(crate) fn texts(&self, index: usize) -> Vec<&str> {
        self.within(index)
            .into_iter()
            .filter_map(|node| node.text.as_deref())
            .filter(|text| !text.trim().is_empty())
            .collect()
    }
}

/// Fills a scene from a toolkit's reports. A widget reports itself, and then may have the
/// widgets in it report between `enter` and `leave`; one that reports nothing of itself
/// leaves the widgets in it to its parent.
#[derive(Debug, Default)]
pub(crate) struct Builder {
    scene: Scene,
    open: Vec<Open>,
    /// The widget reported last at the current level, which `enter` opens.
    last: Option<usize>,
    /// Where the widget about to report itself at the current level is written.
    #[cfg(any(feature = "iced", test))]
    marked: Option<Marked>,
}

/// A mark joins the widget it wraps, which reports itself next with the same bounds. Should
/// that widget report nothing, the mark stands for it.
#[cfg(any(feature = "iced", test))]
#[derive(Debug)]
struct Marked {
    bounds: Rect,
    visible: Option<Rect>,
    written: Vec<&'static Location<'static>>,
}

/// A widget whose widgets are being reported.
#[derive(Debug, Clone, Copy)]
struct Open {
    node: usize,
    /// How far the scrollables around them have scrolled them, together.
    scroll: (f32, f32),
    /// What of them can be in view; the whole window when none.
    clip: Option<Rect>,
}

impl Builder {
    /// `bounds` as the toolkit lays the widget out, before any scrolling.
    #[cfg(any(feature = "iced", test))]
    pub(crate) fn report(
        &mut self,
        kind: Kind,
        id: Option<String>,
        bounds: Rect,
        text: Option<String>,
    ) {
        let (bounds, visible) = self.placed(bounds);
        self.add(kind, id, bounds, visible, text);
    }

    /// Where it is drawn and what of it is in view, from `bounds` before any scrolling.
    #[cfg(any(feature = "iced", test))]
    fn placed(&self, bounds: Rect) -> (Rect, Option<Rect>) {
        let (scroll, clip) = self
            .open
            .last()
            .map_or(((0.0, 0.0), None), |open| (open.scroll, open.clip));
        let bounds = bounds.shifted(-scroll.0, -scroll.1);
        (
            bounds,
            clip.map_or(Some(bounds), |clip| bounds.within(clip)),
        )
    }

    /// The widget to be reported next at this level, as large as `bounds`, is written at
    /// `written`. A mark around a mark comes first and is the one further from the widget.
    #[cfg(any(feature = "iced", test))]
    pub(crate) fn mark(&mut self, bounds: Rect, written: &'static Location<'static>) {
        let (bounds, visible) = self.placed(bounds);
        if let Some(marked) = self
            .marked
            .as_mut()
            .filter(|marked| marked.bounds == bounds)
        {
            marked.written.insert(0, written);
            return;
        }
        self.settle();
        self.marked = Some(Marked {
            bounds,
            visible,
            written: vec![written],
        });
    }

    /// A mark whose widget reported nothing of itself becomes the widget.
    fn settle(&mut self) {
        #[cfg(any(feature = "iced", test))]
        if let Some(marked) = self.marked.take() {
            self.push(Node {
                kinds: vec![Kind::Widget],
                id: None,
                bounds: marked.bounds,
                visible: marked.visible,
                text: None,
                scrolled: None,
                written: marked.written,
                children: Vec::new(),
            });
        }
    }

    /// A widget whose toolkit tells what of it is in view, as egui does: it reports no
    /// scrollables to work that out from.
    #[cfg(feature = "egui")]
    pub(crate) fn report_visible(
        &mut self,
        kind: Kind,
        bounds: Rect,
        visible: Option<Rect>,
        text: Option<String>,
    ) {
        self.add(kind, None, bounds, visible, text);
    }

    fn add(
        &mut self,
        kind: Kind,
        id: Option<String>,
        bounds: Rect,
        visible: Option<Rect>,
        text: Option<String>,
    ) {
        #[cfg(any(feature = "iced", test))]
        let written = match self.marked.take_if(|marked| marked.bounds == bounds) {
            Some(marked) => marked.written,
            None => {
                self.settle();
                Vec::new()
            }
        };
        #[cfg(not(any(feature = "iced", test)))]
        let written = Vec::new();
        if let Some(last) = self.last {
            let node = &mut self.scene.nodes[last];
            let again = node.bounds == bounds && node.id == id && node.children.is_empty();
            if again && !node.kinds.contains(&kind) {
                node.kinds.push(kind);
                node.text = node.text.take().or(text);
                node.written.extend(written);
                return;
            }
        }
        self.push(Node {
            kinds: vec![kind],
            id,
            bounds,
            visible,
            text,
            scrolled: None,
            written,
            children: Vec::new(),
        });
    }

    fn push(&mut self, node: Node) {
        let index = self.scene.nodes.len();
        self.scene.nodes.push(node);
        match self.open.last() {
            Some(open) => self.scene.nodes[open.node].children.push(index),
            None => self.scene.roots.push(index),
        }
        self.last = Some(index);
    }

    /// A scrollable, `translation` being how far it has scrolled what is in it.
    #[cfg(any(feature = "iced", test))]
    pub(crate) fn report_scrollable(
        &mut self,
        id: Option<String>,
        bounds: Rect,
        translation: (f32, f32),
    ) {
        self.report(Kind::Scrollable, id, bounds, None);
        if let Some(last) = self.last {
            self.scene.nodes[last].scrolled = Some(translation);
        }
    }

    /// The widget reported last holds what is reported until `leave`. False when no widget
    /// was reported at this level, and then `leave` is not to be called.
    pub(crate) fn enter(&mut self) -> bool {
        self.settle();
        let Some(index) = self.last.take() else {
            return false;
        };
        let (mut scroll, mut clip) = self
            .open
            .last()
            .map_or(((0.0, 0.0), None), |open| (open.scroll, open.clip));
        let node = &self.scene.nodes[index];
        if let Some((dx, dy)) = node.scrolled {
            scroll = (scroll.0 + dx, scroll.1 + dy);
            clip = Some(node.visible.unwrap_or(Rect::EMPTY));
        }
        self.open.push(Open {
            node: index,
            scroll,
            clip,
        });
        true
    }

    pub(crate) fn leave(&mut self) {
        self.settle();
        self.open.pop();
        self.last = None;
    }

    pub(crate) fn finish(mut self) -> Scene {
        self.settle();
        self.scene
    }
}

/// A place in this file, for the capture's tests of marks from more than one file.
#[cfg(all(test, any(feature = "iced", feature = "egui")))]
pub(crate) fn written_in_scene() -> &'static Location<'static> {
    Location::caller()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(builder: &mut Builder, words: &str, bounds: Rect) {
        builder.report(Kind::Text, None, bounds, Some(words.into()));
    }

    fn container(builder: &mut Builder, bounds: Rect, inside: impl FnOnce(&mut Builder)) {
        builder.report(Kind::Container, None, bounds, None);
        assert!(builder.enter());
        inside(builder);
        builder.leave();
    }

    fn named(scene: &Scene, path: &[usize]) -> Vec<String> {
        path.iter()
            .map(|&index| {
                let node = scene.node(index);
                node.text
                    .clone()
                    .unwrap_or_else(|| node.kinds[0].name().into())
            })
            .collect()
    }

    /// A window with a list that scrolls, a button under it, and a toast layer over all
    /// of it that fills the window, drawn by a widget of the app's own.
    fn window() -> Scene {
        let mut builder = Builder::default();
        container(&mut builder, Rect::new(0.0, 0.0, 400.0, 300.0), |b| {
            container(b, Rect::new(0.0, 0.0, 400.0, 300.0), |b| {
                b.report_scrollable(None, Rect::new(0.0, 0.0, 400.0, 200.0), (0.0, 100.0));
                assert!(b.enter());
                text(b, "First", Rect::new(10.0, 0.0, 100.0, 50.0));
                text(b, "Second", Rect::new(10.0, 150.0, 100.0, 50.0));
                b.leave();
                container(b, Rect::new(10.0, 220.0, 80.0, 30.0), |b| {
                    text(b, "Save", Rect::new(20.0, 225.0, 40.0, 20.0));
                });
            });
            let layer = Rect::new(0.0, 0.0, 400.0, 300.0);
            b.report(Kind::Custom, Some("toast".into()), layer, None);
            assert!(b.enter());
            text(b, "Saved", Rect::new(300.0, 260.0, 90.0, 30.0));
            b.leave();
        });
        builder.finish()
    }

    #[test]
    fn the_innermost_widget_under_the_point_wins_over_a_layer_above_it() {
        let scene = window();
        let path = scene.hit(30.0, 230.0);
        assert_eq!(
            named(&scene, &path),
            ["container", "container", "container", "Save"]
        );
        // On the toast itself the layer leads as deep, and it is drawn over the page.
        let path = scene.hit(310.0, 270.0);
        assert_eq!(named(&scene, &path), ["container", "custom", "Saved"]);
        assert_eq!(scene.node(path[1]).id.as_deref(), Some("toast"));
    }

    #[test]
    fn scrolling_moves_what_is_hit_and_hides_what_is_out_of_view() {
        let scene = window();
        // Scrolled by 100, "Second" is drawn from 50 to 100.
        let path = scene.hit(20.0, 60.0);
        assert_eq!(
            scene.node(*path.last().unwrap()).text.as_deref(),
            Some("Second")
        );
        assert_eq!(scene.node(*path.last().unwrap()).bounds.y, 50.0);
        // "First" is above the scrollable's top: the point finds the scrollable alone.
        let path = scene.hit(20.0, 10.0);
        assert_eq!(
            named(&scene, &path),
            ["container", "container", "scrollable"]
        );
    }

    #[test]
    fn a_widget_that_reports_itself_twice_is_one() {
        let mut builder = Builder::default();
        let field = Rect::new(0.0, 0.0, 200.0, 30.0);
        builder.report(
            Kind::TextInput,
            Some("name".into()),
            field,
            Some("Paul".into()),
        );
        builder.report(Kind::Focusable, Some("name".into()), field, None);
        let scene = builder.finish();
        let path = scene.hit(5.0, 5.0);
        assert_eq!(path.len(), 1);
        let node = scene.node(path[0]);
        assert_eq!(node.kinds, [Kind::TextInput, Kind::Focusable]);
        assert_eq!(node.text.as_deref(), Some("Paul"));
    }

    #[test]
    fn texts_come_in_the_order_they_were_reported() {
        let scene = window();
        let root = scene.hit(1.0, 299.0)[0];
        // "First" is out of view, and still in the list it belongs to.
        assert_eq!(scene.texts(root), ["First", "Second", "Save", "Saved"]);
    }

    #[test]
    fn moving_up_skips_widgets_as_large_as_the_one_in_them() {
        let scene = window();
        let path = scene.hit(30.0, 230.0);
        assert_eq!(
            named(&scene, &path),
            ["container", "container", "container", "Save"]
        );
        assert_eq!(scene.raise(&path, 0), (4, 0));
        assert_eq!(scene.raise(&path, 1), (3, 1));
        // The page fills the window as the outermost container does: no move goes past it.
        assert_eq!(scene.raise(&path, 2), (2, 2));
        assert_eq!(scene.raise(&path, 5), (2, 2));
        assert_eq!(scene.raise(&[], 1), (0, 0));
    }

    #[test]
    fn a_mark_joins_the_widget_it_wraps_or_stands_for_one_that_reports_nothing() {
        let outer = Location::caller();
        let inner = Location::caller();
        let alone = Location::caller();
        let around = Location::caller();
        let mut builder = Builder::default();
        let field = Rect::new(0.0, 0.0, 200.0, 30.0);
        let image = Rect::new(0.0, 40.0, 50.0, 50.0);
        let panel = Rect::new(0.0, 100.0, 200.0, 100.0);
        container(&mut builder, Rect::new(0.0, 0.0, 400.0, 300.0), |b| {
            // A helper's mark around the view's, then a text input that reports twice.
            b.mark(field, outer);
            b.mark(field, inner);
            b.report(Kind::TextInput, None, field, Some("Paul".into()));
            b.report(Kind::Focusable, None, field, None);
            // An image reports nothing; the caption after it is another widget.
            b.mark(image, alone);
            text(b, "Caption", Rect::new(60.0, 40.0, 100.0, 20.0));
            // A widget that reports nothing of itself, with widgets in it that do.
            b.mark(panel, around);
            assert!(b.enter());
            text(b, "Inside", Rect::new(10.0, 110.0, 100.0, 20.0));
            b.leave();
        });
        let scene = builder.finish();

        let path = scene.hit(5.0, 5.0);
        let field = scene.node(path[1]);
        assert_eq!(field.kinds, [Kind::TextInput, Kind::Focusable]);
        assert_eq!(field.written, [inner, outer]);
        let path = scene.hit(5.0, 45.0);
        assert_eq!(named(&scene, &path), ["container", "widget"]);
        assert_eq!(scene.node(path[1]).written, [alone]);
        assert!(scene.node(scene.hit(65.0, 45.0)[1]).written.is_empty());
        let path = scene.hit(15.0, 115.0);
        assert_eq!(named(&scene, &path), ["container", "widget", "Inside"]);
        assert_eq!(scene.node(path[1]).written, [around]);
    }

    #[test]
    fn nothing_is_hit_outside_the_window() {
        assert!(window().hit(500.0, 10.0).is_empty());
        assert!(!Builder::default().enter());
    }
}

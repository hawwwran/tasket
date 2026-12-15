//! What a pick tells an agent: the widget, the widgets around it, the app and its window.
//! The spike writes it as JSON beside the screenshot; the next steps send it to Tasket.

use std::panic::Location;

use serde::Serialize;

use crate::scene::{Rect, Scene};

/// The words of a widget are cut to this many characters, as the extension cuts an
/// element's text.
const TEXT: usize = 300;
/// A widget around the picked one is told by its first words, cut to this many characters.
const GIST: usize = 80;
/// The texts in a picked widget that holds many, such as a list.
const TEXTS: usize = 20;

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Capture {
    app: App,
    window: Window,
    widget: Widget,
    /// Where the app's code builds the widget, then where that is used, one place per
    /// file, from the marks on the widget and on the widgets around it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    source: Vec<Code>,
    /// The widgets around it, from the window's outermost down to its parent.
    path: Vec<Step>,
}

/// The app, as a capture names it and as the crate registers it with a server.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct App {
    /// The name of its executable.
    name: String,
    pid: u32,
    toolkit: &'static str,
}

impl App {
    pub(crate) fn this(toolkit: &'static str) -> Self {
        Self {
            name: executable(),
            pid: std::process::id(),
            toolkit,
        }
    }
}

/// In logical pixels, as all bounds are.
#[derive(Debug, Clone, Serialize)]
struct Window {
    width: f32,
    height: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    scale_factor: Option<f32>,
}

#[derive(Debug, Clone, Serialize)]
struct Widget {
    kinds: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    bounds: Bounds,
    /// Its own words: a text's, or a text input's value.
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// The words of the widgets in it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    texts: Vec<String>,
    /// The names the app gave the widgets in it, which its code holds.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct Step {
    kinds: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    bounds: Bounds,
    /// The first words in it, which often name a section.
    #[serde(skip_serializing_if = "Option::is_none")]
    gist: Option<String>,
}

/// A place in the app's code, its file as the compiler was given it: from the root of the
/// app's workspace.
#[derive(Debug, Clone, Serialize)]
struct Code {
    file: &'static str,
    line: u32,
    column: u32,
}

impl From<&'static Location<'static>> for Code {
    fn from(location: &'static Location<'static>) -> Self {
        Self {
            file: location.file(),
            line: location.line(),
            column: location.column(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
struct Bounds {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl From<Rect> for Bounds {
    fn from(rect: Rect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }
}

impl Capture {
    /// `path` from `Scene::hit`, ending at the widget picked. None when it is empty.
    pub(crate) fn new(
        scene: &Scene,
        path: &[usize],
        window: (f32, f32),
        toolkit: &'static str,
    ) -> Option<Self> {
        let (&picked, around) = path.split_last()?;
        let source = written(scene, path);
        let node = scene.node(picked);
        let own = node.text.as_deref();
        let texts = scene
            .texts(picked)
            .into_iter()
            // A text widget's own words are its text already.
            .skip(usize::from(own.is_some_and(|own| !own.trim().is_empty())))
            .take(TEXTS)
            .map(|text| cut(text, TEXT))
            .collect();
        let ids = scene
            .within(picked)
            .into_iter()
            .skip(1)
            .filter_map(|inside| inside.id.clone())
            .take(TEXTS)
            .collect();
        let mut widget = Widget {
            kinds: node.kinds.iter().map(|kind| kind.name()).collect(),
            id: node.id.clone(),
            bounds: node.bounds.into(),
            text: own.map(|text| cut(text, TEXT)),
            texts,
            ids,
        };
        // Iced nests several containers as large as each other, which one step tells
        // as well: the innermost, with the kinds and the name of those around it.
        let mut path: Vec<Step> = Vec::new();
        for &index in around {
            let node = scene.node(index);
            let mut step = Step {
                kinds: node.kinds.iter().map(|kind| kind.name()).collect(),
                id: node.id.clone(),
                bounds: node.bounds.into(),
                gist: scene.texts(index).first().map(|text| cut(text, GIST)),
            };
            if let Some(outer) = path.pop_if(|outer| outer.bounds == step.bounds) {
                join(&mut step.kinds, &mut step.id, outer.kinds, outer.id);
            }
            path.push(step);
        }
        while let Some(outer) = path.pop_if(|outer| outer.bounds == widget.bounds) {
            join(&mut widget.kinds, &mut widget.id, outer.kinds, outer.id);
        }
        Some(Self {
            app: App::this(toolkit),
            window: Window {
                width: window.0,
                height: window.1,
                scale_factor: None,
            },
            widget,
            source,
            path,
        })
    }

    pub(crate) fn bounds(&self) -> Rect {
        let Bounds {
            x,
            y,
            width,
            height,
        } = self.widget.bounds;
        Rect::new(x, y, width, height)
    }

    /// Known once the screenshot is taken.
    pub(crate) fn set_scale_factor(&mut self, scale_factor: f32) {
        self.window.scale_factor = Some(scale_factor);
    }

    /// A line for the outline's label: what the widget is, its size and its first words.
    pub(crate) fn label(&self) -> String {
        let kind = self.widget.kinds.first().copied().unwrap_or("widget");
        let Bounds { width, height, .. } = self.widget.bounds;
        let size = format!("{kind} {width:.0}×{height:.0}");
        match self.widget.text.as_ref().or(self.widget.texts.first()) {
            Some(words) => format!("{size}  {}", cut(words, 32)),
            None => size,
        }
    }
}

fn executable() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "unknown".into())
}

/// The marks on the widget at the end of `path`, then on those around it, closest first.
fn written(scene: &Scene, path: &[usize]) -> Vec<Code> {
    let mut source: Vec<Code> = Vec::new();
    for &index in path.iter().rev() {
        for &location in &scene.node(index).written {
            if source.iter().all(|code| code.file != location.file()) {
                source.push(location.into());
            }
        }
    }
    source
}

/// What a widget takes over from one around it that is drawn as large.
fn join(
    kinds: &mut Vec<&'static str>,
    id: &mut Option<String>,
    outer_kinds: Vec<&'static str>,
    outer_id: Option<String>,
) {
    for kind in outer_kinds {
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if id.is_none() {
        *id = outer_id;
    }
}

/// The text on one line, cut to `most` characters. A character of an icon font shows as
/// nothing, so it is written as Rust code writes it, `\u{E009}`, for an agent to search.
fn cut(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (kept, more) = match line.char_indices().nth(most) {
        Some((end, _)) => (&line[..end], true),
        None => (line.as_str(), false),
    };
    let mut cut = String::with_capacity(kept.len());
    for char in kept.chars() {
        match char {
            '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}' => {
                cut.push_str(&format!("\\u{{{:X}}}", u32::from(char)));
            }
            _ => cut.push(char),
        }
    }
    if more {
        cut.push_str("...");
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Builder, Kind};

    #[test]
    fn a_pick_names_the_widget_its_words_and_the_sections_around_it() {
        let mut builder = Builder::default();
        builder.report(
            Kind::Container,
            None,
            Rect::new(0.0, 0.0, 400.0, 300.0),
            None,
        );
        assert!(builder.enter());
        builder.report(
            Kind::Text,
            None,
            Rect::new(0.0, 0.0, 200.0, 20.0),
            Some("Claude Code".into()),
        );
        builder.report(
            Kind::Container,
            None,
            Rect::new(0.0, 30.0, 80.0, 30.0),
            None,
        );
        assert!(builder.enter());
        builder.report(
            Kind::Text,
            None,
            Rect::new(5.0, 35.0, 60.0, 20.0),
            Some("Set\n  up".into()),
        );
        builder.leave();
        builder.leave();
        let scene = builder.finish();
        let path = scene.hit(10.0, 40.0);
        // The button rather than its words.
        let capture = Capture::new(&scene, &path[..2], (400.0, 300.0), "iced 0.14").unwrap();
        let json = serde_json::to_value(&capture).unwrap();
        assert_eq!(json["widget"]["kinds"][0], "container");
        assert_eq!(json["widget"]["texts"][0], "Set up");
        assert!(json["widget"].get("text").is_none());
        assert_eq!(json["path"][0]["gist"], "Claude Code");
        assert_eq!(json["window"]["width"], 400.0);
        assert_eq!(capture.label(), "container 80×30  Set up");

        in_sample(&json);

        let mut words = Capture::new(&scene, &path, (400.0, 300.0), "iced 0.14").unwrap();
        words.set_scale_factor(1.5);
        let json = serde_json::to_value(&words).unwrap();
        assert_eq!(json["widget"]["text"], "Set up");
        assert!(json["widget"].get("texts").is_none());
        in_sample(&json);
        assert!(Capture::new(&scene, &[], (400.0, 300.0), "iced 0.14").is_none());
    }

    fn container(
        builder: &mut Builder,
        id: Option<&str>,
        bounds: Rect,
        inside: impl FnOnce(&mut Builder),
    ) {
        builder.report(Kind::Container, id.map(Into::into), bounds, None);
        assert!(builder.enter());
        inside(builder);
        builder.leave();
    }

    #[test]
    fn widgets_as_large_as_each_other_are_one_and_names_inside_are_listed() {
        let mut builder = Builder::default();
        let window = Rect::new(0.0, 0.0, 400.0, 300.0);
        let button = Rect::new(300.0, 10.0, 80.0, 30.0);
        container(&mut builder, None, window, |b| {
            container(b, Some("page"), window, |b| {
                container(b, None, Rect::new(0.0, 0.0, 400.0, 60.0), |b| {
                    let field = Rect::new(0.0, 0.0, 200.0, 60.0);
                    let draft = Some("New task".into());
                    b.report(Kind::TextInput, Some("quick-add".into()), field, draft);
                    b.report(Kind::Focusable, Some("quick-add".into()), field, None);
                    container(b, Some("attach"), button, |b| {
                        container(b, None, button, |b| {
                            let icon = Rect::new(330.0, 15.0, 20.0, 20.0);
                            b.report(Kind::Text, None, icon, Some("\u{E009}".into()));
                        });
                    });
                });
            });
        });
        let scene = builder.finish();
        // On the button, beside its icon: the window, the page, the row, the button's
        // wrapper and the button.
        let path = scene.hit(310.0, 12.0);
        assert_eq!(path.len(), 5);
        let capture = Capture::new(&scene, &path, (400.0, 300.0), "iced 0.14").unwrap();
        let json = serde_json::to_value(&capture).unwrap();
        // The window and the page are one step, named as the page, and the wrapper gives
        // the button its name.
        assert_eq!(json["path"].as_array().unwrap().len(), 2);
        assert_eq!(json["path"][0]["id"], "page");
        assert_eq!(json["widget"]["id"], "attach");
        assert_eq!(json["widget"]["kinds"], serde_json::json!(["container"]));
        assert_eq!(json["widget"]["texts"], serde_json::json!(["\\u{E009}"]));
        in_sample(&json);

        let row = Capture::new(&scene, &path[..3], (400.0, 300.0), "iced 0.14").unwrap();
        let json = serde_json::to_value(&row).unwrap();
        assert!(json["widget"].get("id").is_none());
        assert_eq!(
            json["widget"]["ids"],
            serde_json::json!(["quick-add", "attach"])
        );
        assert_eq!(
            json["widget"]["texts"],
            serde_json::json!(["New task", "\\u{E009}"])
        );
        in_sample(&json);
    }

    /// Every field of `sent` is in the sample, which a test in Tasket's `tasket-types`
    /// reads whole: Tasket reads all the crate sends.
    fn in_sample(sent: &serde_json::Value) {
        fn fields(value: &serde_json::Value, at: &str, into: &mut Vec<String>) {
            match value {
                serde_json::Value::Object(map) => {
                    for (name, inner) in map {
                        let at = format!("{at}.{name}");
                        fields(inner, &at, into);
                        into.push(at);
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        fields(item, &format!("{at}[]"), into);
                    }
                }
                _ => {}
            }
        }
        let sample: serde_json::Value =
            serde_json::from_str(include_str!("capture-sample.json")).unwrap();
        let (mut known, mut sending) = (Vec::new(), Vec::new());
        fields(&sample, "", &mut known);
        fields(sent, "", &mut sending);
        for field in sending {
            assert!(
                known.contains(&field),
                "{field} is not in capture-sample.json"
            );
        }
    }

    #[test]
    fn the_source_is_one_place_per_file_the_closest_first() {
        let page = crate::scene::written_in_scene();
        let button = Location::caller();
        let words = Location::caller();
        let mut builder = Builder::default();
        let window = Rect::new(0.0, 0.0, 400.0, 300.0);
        let save = Rect::new(10.0, 10.0, 80.0, 30.0);
        let label = Rect::new(20.0, 15.0, 40.0, 20.0);
        builder.mark(window, page);
        container(&mut builder, None, window, |b| {
            b.mark(save, button);
            container(b, None, save, |b| {
                b.mark(label, words);
                b.report(Kind::Text, None, label, Some("Save".into()));
            });
        });
        let scene = builder.finish();
        let path = scene.hit(30.0, 20.0);
        let capture = Capture::new(&scene, &path, (400.0, 300.0), "iced 0.14").unwrap();
        let json = serde_json::to_value(&capture).unwrap();
        // The button's mark is in this file as the words' is, and further from the widget.
        assert_eq!(
            json["source"],
            serde_json::json!([
                {"file": words.file(), "line": words.line(), "column": words.column()},
                {"file": page.file(), "line": page.line(), "column": page.column()},
            ])
        );
        in_sample(&json);
        // Picked by Alt+Up, the button tells its own mark first.
        let capture = Capture::new(&scene, &path[..2], (400.0, 300.0), "iced 0.14").unwrap();
        let json = serde_json::to_value(&capture).unwrap();
        assert_eq!(json["source"][0]["line"], button.line());
    }

    #[test]
    fn long_words_are_cut() {
        assert_eq!(cut("a  b\nc", 10), "a b c");
        assert_eq!(cut("abc", 3), "abc");
        assert_eq!(cut("ééééé", 3), "ééé...");
        assert_eq!(cut("\u{E009} Attach", 4), "\\u{E009} At...");
    }
}

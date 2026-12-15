//! What is captured with a task (plan section 9, Captured context): a web page's element
//! by the browser extension, or a desktop app's widget by the tasket-probe crate (plan,
//! Phase 8). The page or the app wrote all of it, so agents get it as data, not as
//! instructions.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The most of [`Capture::components`] that agents and the app are shown, as many as the
/// extension sends; another client may send more.
pub const COMPONENTS_SHOWN: usize = 10;

/// The most of [`Capture::more`] that agents and the app are shown, as many as the
/// extension takes.
pub const MORE_SHOWN: usize = 9;

/// A task's captured context. Untagged, so what the extension sends and what tasks were
/// stored with read as before: an app's has `app` and no `page`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(untagged)]
pub enum Context {
    Page(Box<Capture>),
    App(Box<AppCapture>),
}

impl Context {
    pub fn page(&self) -> Option<&Capture> {
        match self {
            Self::Page(capture) => Some(capture),
            Self::App(_) => None,
        }
    }

    pub fn app(&self) -> Option<&AppCapture> {
        match self {
            Self::App(capture) => Some(capture),
            Self::Page(_) => None,
        }
    }
}

/// What the browser extension captures on a web page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Capture {
    pub page: Page,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<Element>,
    /// Where the element is written, then where that is used, one location per file, from
    /// the `data-tasket-src`, `data-tasket-call`, `data-insp-path` or `data-locatorjs*`
    /// attributes a dev build adds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source: Vec<CodeLocation>,
    /// The React components around the element, from React's owner chain in a dev build:
    /// the one whose JSX wrote it first, then the one that rendered that.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<String>,
    /// The other elements the user picked for the same task, with Shift+click.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<Picked>,
    /// The part of the viewport the user dragged out, to which the screenshot is cropped.
    /// In CSS pixels from the viewport's top left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<Rect>,
}

/// One more element picked for a task, with its own source and components.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Picked {
    pub element: Element,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source: Vec<CodeLocation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Page {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// In CSS pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<Size>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_pixel_ratio: Option<f64>,
}

/// Fractional on a zoomed page.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

/// The element the user picked.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Element {
    /// A CSS selector that finds only this element.
    pub selector: String,
    pub tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Its accessible name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its text, trimmed to about 300 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, String>,
    /// Its outerHTML, trimmed to about 4 KB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    /// In CSS pixels from the viewport's top left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    /// A few computed styles, such as font, color and display.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub styles: BTreeMap<String, String>,
    /// Up to five ancestors, the parent first, each as a short selector.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ancestors: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What tasket-probe captures in a desktop app's dev build: the widget the user picked,
/// the widgets around it, the app and its window. Bounds are in logical pixels from the
/// window's top left. The crate, licensed apart, keeps a copy of these types; both test
/// against `crates/tasket-probe/src/capture-sample.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AppCapture {
    pub app: AppInfo,
    pub window: AppWindow,
    pub widget: Widget,
    /// Where the app's code builds the widget, then where that is used, one location per
    /// file, from the places the app marked with `tasket_probe::here`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source: Vec<CodeLocation>,
    /// The widgets around it, from the window's outermost down to its parent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<WidgetStep>,
}

/// An app with tasket-probe built in, as it tells the server of itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AppInfo {
    /// The name of its executable.
    pub name: String,
    pub pid: u32,
    /// Such as `iced 0.14`.
    pub toolkit: String,
    /// Its window's title, which some toolkits do not tell the crate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AppWindow {
    pub width: f64,
    pub height: f64,
    /// Physical pixels to a logical one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_factor: Option<f64>,
}

/// The widget the user picked in an app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Widget {
    /// What the toolkit reports it as, such as `container` or `text_input`. Iced keeps no
    /// widget types: a button reports as a container.
    pub kinds: Vec<String>,
    /// The name the app gave it, which its code holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub bounds: Rect,
    /// Its own words: a text's, or a text input's value or, empty, its placeholder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The words of the widgets in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<String>,
    /// The names the app gave the widgets in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<String>,
}

/// A widget around the one picked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct WidgetStep {
    pub kinds: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub bounds: Rect,
    /// The first words in it, which often name a section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gist: Option<String>,
}

/// Its first kind and the name the app gave it, quoted as the app's code holds it, such as
/// `container "new-task"`.
impl fmt::Display for Widget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        named(f, &self.kinds, self.id.as_deref())
    }
}

/// As a [`Widget`] reads.
impl fmt::Display for WidgetStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        named(f, &self.kinds, self.id.as_deref())
    }
}

fn named(f: &mut fmt::Formatter<'_>, kinds: &[String], id: Option<&str>) -> fmt::Result {
    f.write_str(kinds.first().map_or("widget", String::as_str))?;
    match id {
        Some(id) => write!(f, " {id:?}"),
        None => Ok(()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CodeLocation {
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
}

/// `file:line:column`, as editors and agents read it.
impl fmt::Display for CodeLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.file)?;
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
            if let Some(column) = self.column {
                write!(f, ":{column}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../tasket-probe/src/capture-sample.json");

    #[test]
    fn the_probe_sends_a_capture_tasket_reads_whole() {
        let sample: serde_json::Value = serde_json::from_str(SAMPLE).unwrap();
        let capture: AppCapture = serde_json::from_value(sample.clone()).unwrap();
        // A field the crate sends and these types left out would be lost here.
        assert_eq!(serde_json::to_value(&capture).unwrap(), sample);
        assert_eq!(capture.widget.ids, ["quick-add"]);
        assert_eq!(capture.widget.to_string(), r#"container "new-task""#);
        assert_eq!(capture.path[0].to_string(), "container");
    }

    #[test]
    fn a_context_is_a_page_or_an_app_by_its_fields() {
        let page: Context =
            serde_json::from_str(r#"{"page":{"url":"https://example.org/"}}"#).unwrap();
        assert_eq!(page.page().unwrap().page.url, "https://example.org/");
        let app: Context = serde_json::from_str(SAMPLE).unwrap();
        assert_eq!(app.app().unwrap().app.toolkit, "iced 0.14");
        assert!(app.page().is_none());
    }
}

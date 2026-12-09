//! What the app remembers between runs: which of its two layouts the user chose, whether
//! it follows the desktop's light or dark mode, and which integrations the banner no
//! longer shows. A small JSON file in the data dir; when it
//! cannot be read the app starts as if it were new.

use serde_json::{Map, Value};
use tasket_types::paths::DataDir;

use crate::theme::{Appearance, Layout};

const LAYOUT: &str = "layout";
const THEME: &str = "theme";
const HIDDEN: &str = "hidden_banners";

fn name(layout: Layout) -> &'static str {
    match layout {
        Layout::Lanes => "lanes",
        Layout::RollCall => "roll-call",
    }
}

fn read(data: &DataDir) -> Map<String, Value> {
    std::fs::read(data.app_prefs())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes one entry and keeps the others. One that cannot be written holds until the app
/// ends.
fn keep(data: &DataDir, key: &str, value: Value, what: &str) {
    let mut prefs = read(data);
    prefs.insert(key.to_owned(), value);
    let written = serde_json::to_vec(&prefs)
        .map_err(|err| err.to_string())
        .and_then(|bytes| std::fs::write(data.app_prefs(), bytes).map_err(|err| err.to_string()));
    if let Err(err) = written {
        eprintln!("tasket-app: {what} is not remembered: {err}");
    }
}

pub(crate) fn layout(data: &DataDir) -> Layout {
    let prefs = read(data);
    let chosen = prefs.get(LAYOUT).and_then(Value::as_str);
    [Layout::Lanes, Layout::RollCall]
        .into_iter()
        .find(|layout| Some(name(*layout)) == chosen)
        .unwrap_or_default()
}

pub(crate) fn keep_layout(data: &DataDir, layout: Layout) {
    keep(data, LAYOUT, name(layout).into(), "the layout");
}

fn theme_name(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::System => "system",
        Appearance::Light => "light",
        Appearance::Dark => "dark",
    }
}

pub(crate) fn theme(data: &DataDir) -> Appearance {
    let prefs = read(data);
    let chosen = prefs.get(THEME).and_then(Value::as_str);
    Appearance::ALL
        .into_iter()
        .find(|appearance| Some(theme_name(*appearance)) == chosen)
        .unwrap_or_default()
}

pub(crate) fn keep_theme(data: &DataDir, appearance: Appearance) {
    keep(data, THEME, theme_name(appearance).into(), "the theme");
}

/// The integrations the user hid from the banner, by the names the integrations module
/// gives them.
pub(crate) fn hidden_banners(data: &DataDir) -> Vec<String> {
    let prefs = read(data);
    let hidden = prefs.get(HIDDEN).and_then(Value::as_array);
    hidden
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str().map(str::to_owned))
        .collect()
}

pub(crate) fn keep_hidden_banners(data: &DataDir, hidden: &[&str]) {
    keep(data, HIDDEN, hidden.into(), "a hidden banner");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_chosen_is_the_one_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::at(dir.path());
        assert_eq!(layout(&data), Layout::Lanes, "a new data dir has no choice");
        keep_layout(&data, Layout::RollCall);
        assert_eq!(layout(&data), Layout::RollCall);
        std::fs::write(data.app_prefs(), "{").unwrap();
        assert_eq!(layout(&data), Layout::Lanes, "a broken file is no choice");
    }

    #[test]
    fn the_theme_chosen_is_the_one_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::at(dir.path());
        assert_eq!(
            theme(&data),
            Appearance::System,
            "the desktop's, unless chosen"
        );
        for chosen in [Appearance::Dark, Appearance::Light, Appearance::System] {
            keep_theme(&data, chosen);
            assert_eq!(theme(&data), chosen);
        }
        std::fs::write(data.app_prefs(), r#"{"theme":"sepia"}"#).unwrap();
        assert_eq!(
            theme(&data),
            Appearance::System,
            "an unknown name is no choice"
        );
    }

    #[test]
    fn each_entry_is_kept_when_another_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::at(dir.path());
        assert!(hidden_banners(&data).is_empty());
        keep_layout(&data, Layout::RollCall);
        keep_hidden_banners(&data, &["codex"]);
        keep_theme(&data, Appearance::Dark);
        keep_layout(&data, Layout::RollCall);
        assert_eq!(hidden_banners(&data), ["codex"]);
        assert_eq!(layout(&data), Layout::RollCall);
        assert_eq!(theme(&data), Appearance::Dark);
    }
}

//! What the app remembers between runs: which of its two layouts the user chose. A small
//! JSON file in the data dir; when it cannot be read the app starts as if it were new.

use tasket_types::paths::DataDir;

use crate::theme::Layout;

const LAYOUT: &str = "layout";

fn name(layout: Layout) -> &'static str {
    match layout {
        Layout::Lanes => "lanes",
        Layout::RollCall => "roll-call",
    }
}

pub(crate) fn layout(data: &DataDir) -> Layout {
    let stored = std::fs::read(data.app_prefs())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let chosen = stored
        .as_ref()
        .and_then(|prefs| prefs.get(LAYOUT))
        .and_then(serde_json::Value::as_str);
    [Layout::Lanes, Layout::RollCall]
        .into_iter()
        .find(|layout| Some(name(*layout)) == chosen)
        .unwrap_or_default()
}

/// A choice that cannot be written holds until the app ends.
pub(crate) fn keep_layout(data: &DataDir, layout: Layout) {
    let prefs = serde_json::json!({ LAYOUT: name(layout) });
    if let Err(err) = std::fs::write(data.app_prefs(), prefs.to_string()) {
        eprintln!("tasket-app: the layout is not remembered: {err}");
    }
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
}

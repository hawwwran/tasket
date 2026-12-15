//! What the picker draws over the window, alike in every toolkit: the label on the outline
//! and the list of servers to choose from, with where each of their parts goes. Each
//! toolkit draws them with its own renderer.

use std::path::{Path, PathBuf};

use crate::scene::Rect;

/// The colour of the extension's picker.
pub(crate) const ACCENT: [u8; 3] = [0x47, 0x50, 0xd4];
pub(crate) const INK: [u8; 3] = [0x1b, 0x1f, 0x2a];
pub(crate) const MUTED: [u8; 3] = [0x6b, 0x70, 0x7d];
pub(crate) const LABEL_SIZE: f32 = 11.0;
/// The list of servers.
pub(crate) const ASK: &str = "Send the pick to which Tasket?";
pub(crate) const HOW: &str = "A number or a click chooses; Esc cancels.";
pub(crate) const LIST_TEXT: f32 = 13.0;
const ROW_HEIGHT: f32 = 28.0;
const LIST_PADDING: f32 = 14.0;

/// The label's box: above the outline, or below it when it reaches the window's top.
pub(crate) fn label_box(label: &str, bounds: Rect, window: Rect) -> Rect {
    let height = (LABEL_SIZE * 1.8).round();
    // Monospace glyphs are about 0.6 of their size wide.
    let width = (label.chars().count() as f32 * LABEL_SIZE * 0.62 + 10.0).round();
    let y = if bounds.y - window.y >= height + 2.0 {
        bounds.y - height - 2.0
    } else {
        bounds.y + bounds.height + 2.0
    };
    let x = bounds.x.min(window.x + window.width - width).max(window.x);
    Rect::new(x, y, width, height)
}

/// A row of the list of servers.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Choice {
    /// Its link's.
    pub(crate) serial: u64,
    pub(crate) line: String,
}

/// The servers in port order, so that each keeps its number while the same servers run,
/// named by their data dirs, from `~` in the home folder. No more than the nine that a
/// digit key chooses.
pub(crate) fn choices<'a>(
    servers: impl IntoIterator<Item = (u64, u16, &'a Path)>,
    home: Option<&Path>,
) -> Vec<Choice> {
    let mut servers: Vec<_> = servers.into_iter().collect();
    servers.sort_by_key(|&(serial, port, _)| (port, serial));
    servers
        .into_iter()
        .take(9)
        .enumerate()
        .map(|(index, (serial, port, data_dir))| {
            let shown = match home.and_then(|home| data_dir.strip_prefix(home).ok()) {
                Some(inside) => Path::new("~").join(inside).display().to_string(),
                None => data_dir.display().to_string(),
            };
            Choice {
                serial,
                line: format!("{}  {shown}  (port {port})", index + 1),
            }
        })
        .collect()
}

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// The list of servers in the middle of the window: where its parts are drawn, and so
/// where a click lands.
pub(crate) struct List {
    pub(crate) bounds: Rect,
    pub(crate) ask: Rect,
    pub(crate) rows: Vec<Rect>,
    pub(crate) how: Rect,
}

impl List {
    pub(crate) fn new(choices: &[Choice], window: Rect) -> Self {
        let longest = choices
            .iter()
            .map(|choice| choice.line.chars().count())
            .chain([ASK.len(), HOW.len()])
            .max()
            .unwrap_or_default();
        // Monospace glyphs are about 0.6 of their size wide; every line is measured so.
        let wide = longest as f32 * LIST_TEXT * 0.62 + 2.0 * LIST_PADDING;
        let width = wide.min(window.width - 16.0).max(0.0);
        let line = (LIST_TEXT * 1.6).round();
        let height = 2.0 * LIST_PADDING + 2.0 * line + 12.0 + ROW_HEIGHT * choices.len() as f32;
        let x = window.x + ((window.width - width) / 2.0).max(0.0);
        let y = window.y + ((window.height - height) / 2.0).max(0.0);
        let inner = width - 2.0 * LIST_PADDING;
        let at = |top: f32, tall: f32| Rect::new(x + LIST_PADDING, top, inner, tall);
        let first = y + LIST_PADDING + line + 6.0;
        Self {
            bounds: Rect::new(x, y, width, height),
            ask: at(y + LIST_PADDING, line),
            rows: (0..choices.len())
                .map(|index| at(first + ROW_HEIGHT * index as f32, ROW_HEIGHT))
                .collect(),
            how: at(first + ROW_HEIGHT * choices.len() as f32 + 6.0, line),
        }
    }

    pub(crate) fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        self.rows.iter().position(|row| row.contains(x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn center(rect: Rect) -> (f32, f32) {
        (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
    }

    #[test]
    fn servers_are_listed_in_port_order_by_their_data_dirs() {
        let servers = [
            (5, 7797, Path::new("/home/me/.tasket-dev/data")),
            (2, 7788, Path::new("/srv/tasket")),
        ];
        assert_eq!(
            choices(servers, Some(Path::new("/home/me"))),
            [
                Choice {
                    serial: 2,
                    line: "1  /srv/tasket  (port 7788)".into()
                },
                Choice {
                    serial: 5,
                    line: "2  ~/.tasket-dev/data  (port 7797)".into()
                },
            ]
        );
        let many = (0..12).map(|port| (port, 7000 + port as u16, Path::new("/d")));
        assert_eq!(choices(many, None).len(), 9, "one for each digit key");
    }

    #[test]
    fn a_click_chooses_the_row_drawn_under_it() {
        let rows: Vec<Choice> = choices(
            [
                (1, 7788, Path::new("/a")),
                (2, 7797, Path::new("/b")),
                (3, 7799, Path::new("/c")),
            ],
            None,
        );
        let list = List::new(&rows, Rect::new(0.0, 0.0, 800.0, 600.0));
        for (index, row) in list.rows.iter().enumerate() {
            let (x, y) = center(*row);
            assert_eq!(list.row_at(x, y), Some(index));
            assert!(list.bounds.contains(x, y));
        }
        let (x, y) = center(list.ask);
        assert_eq!(list.row_at(x, y), None);
        let (x, y) = center(list.how);
        assert_eq!(list.row_at(x, y), None);
        assert_eq!(list.row_at(5.0, 5.0), None);
        assert!(list.how.y >= list.rows[2].y + list.rows[2].height);

        // A window narrower than the list keeps it inside.
        let list = List::new(&rows, Rect::new(0.0, 0.0, 200.0, 150.0));
        assert!(list.bounds.x >= 0.0 && list.bounds.x + list.bounds.width <= 200.0);
    }

    #[test]
    fn the_label_stays_in_the_window() {
        let window = Rect::new(0.0, 0.0, 400.0, 300.0);
        let above = label_box(
            "container 80×30",
            Rect::new(10.0, 100.0, 80.0, 30.0),
            window,
        );
        assert!(above.y + above.height <= 100.0);
        // At the window's top it goes below the outline, and at its right edge it moves in.
        let below = label_box("container 80×30", Rect::new(380.0, 0.0, 20.0, 30.0), window);
        assert!(below.y >= 30.0);
        assert!(below.x + below.width <= 400.0);
    }
}

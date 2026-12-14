//! What a box takes beside its words (plan, Phase 7b): files chosen with the paperclip,
//! dropped on the window or pasted, a pasted picture, and the screenshot of a widget picked
//! in an app (Phase 8). They wait in a line under the box, each with a button that takes
//! it off again, and are uploaded when the box is sent.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::widget::{Row, button, container, row, text};
use iced::{Alignment, Color, Element, Padding, Task};
use tasket_client::Client;
use tasket_types::paths::in_flatpak;
use tasket_types::{Attachment, AttachmentId, MAX_FILE, TaskId};

use crate::app::Message as AppMessage;
use crate::theme::{self, MONO, T};
use crate::ui::{self, Icon};
use crate::{clip, link, portal};

/// The box files wait under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Slot {
    /// The box a new task is typed in.
    New,
    /// A task's reply box, and the box Roll call answers its question in.
    Task(TaskId),
}

/// What waits to be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Waiting {
    from: Source,
    name: String,
    size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// A file, whose bytes are read when it is sent.
    File(PathBuf),
    /// A pasted picture, which is nowhere but here.
    Held(Arc<[u8]>),
    /// On the server already, as the screenshot of a pick: the server drops it after a day
    /// unless a task takes it.
    Uploaded(AttachmentId),
}

#[derive(Debug, Default)]
pub(crate) struct State {
    waiting: HashMap<Slot, Vec<Waiting>>,
    /// The file dialog is open, and the desktop shows one at a time.
    choosing: bool,
    /// The boxes whose paste is being read from the clipboard: a key held down pastes
    /// again and again.
    pasting: HashSet<Slot>,
    /// Files are dragged over the window: the box a drop would put them under, if the
    /// screen has one for them.
    over: Option<Option<Slot>>,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    /// Ask the user for files, for this box.
    Choose(Slot),
    Chosen(Slot, Result<Vec<PathBuf>, String>),
    /// Take the file at this place in the box's line off again.
    Off(Slot, usize),
}

impl State {
    /// An `Err` is for the user to read: why a file was not taken.
    pub(crate) fn update(&mut self, message: Message) -> Result<Task<AppMessage>, String> {
        match message {
            Message::Choose(_) if self.choosing => {}
            Message::Choose(slot) => {
                self.choosing = true;
                return Ok(Task::perform(
                    portal::open_files("Attach files"),
                    move |chosen| AppMessage::Attach(Message::Chosen(slot, chosen)),
                ));
            }
            Message::Chosen(slot, chosen) => {
                self.choosing = false;
                self.add(slot, chosen?)?;
            }
            Message::Off(slot, at) => {
                if let Some(files) = self.waiting.get_mut(&slot)
                    && at < files.len()
                {
                    files.remove(at);
                }
                self.waiting.retain(|_, files| !files.is_empty());
            }
        }
        Ok(Task::none())
    }

    /// A paste into a box starts: the clipboard is to be read for it. False while one
    /// is being read for the box already.
    pub(crate) fn pastes(&mut self, slot: Slot) -> bool {
        self.pasting.insert(slot)
    }

    pub(crate) fn is_pasting(&self, slot: Slot) -> bool {
        self.pasting.contains(&slot)
    }

    /// Takes what the clipboard held beside words for a box: the files copied in a file
    /// manager, or a picture. True when it held words, which the box pastes itself. An
    /// `Err` is why a file or the picture was not taken.
    pub(crate) fn pasted(
        &mut self,
        slot: Slot,
        held: Result<clip::Held, String>,
    ) -> Result<bool, String> {
        self.pasting.remove(&slot);
        match held? {
            clip::Held::Words => return Ok(true),
            clip::Held::Files(files) => self.by_path(slot, files)?,
            clip::Held::Picture(clip::Picture { name, png }) => self.hold(slot, name, png)?,
            clip::Held::Nothing => {}
        }
        Ok(false)
    }

    /// Puts a pasted picture under a box. The same one pasted again waits once.
    fn hold(&mut self, slot: Slot, name: String, bytes: Vec<u8>) -> Result<(), String> {
        if bytes.len() > MAX_FILE {
            return Err(format!("Over 10 MiB, which Tasket does not take: {name}"));
        }
        let size = bytes.len() as u64;
        let from = Source::Held(bytes.into());
        let files = self.waiting.entry(slot).or_default();
        if !files.iter().any(|file| file.from == from) {
            files.push(Waiting { from, name, size });
        }
        Ok(())
    }

    /// Puts the uploads of a pick under a box, in place of those of the pick before.
    pub(crate) fn uploaded(&mut self, slot: Slot, uploads: &[Attachment]) {
        let files = self.waiting.entry(slot).or_default();
        files.retain(|file| !matches!(file.from, Source::Uploaded(_)));
        files.extend(uploads.iter().map(|upload| Waiting {
            from: Source::Uploaded(upload.id),
            name: upload.name.clone().unwrap_or_default(),
            size: u64::try_from(upload.size).unwrap_or(0),
        }));
        self.waiting.retain(|_, files| !files.is_empty());
    }

    /// Puts a file dropped on the window under a box.
    pub(crate) fn dropped(&mut self, slot: Slot, file: PathBuf) -> Result<(), String> {
        self.by_path(slot, vec![file])
    }

    /// Puts files under a box that were dropped or pasted. They come as paths on the
    /// host, of which the Flatpak sees the home folder alone: a path outside it would
    /// name nothing there, or a file of the sandbox's own.
    fn by_path(&mut self, slot: Slot, files: Vec<PathBuf>) -> Result<(), String> {
        let home = in_flatpak().then(std::env::home_dir).flatten();
        let home = home.map(|home| home.canonicalize().unwrap_or(home));
        let (near, far): (Vec<_>, Vec<_>) = files
            .into_iter()
            .partition(|file| in_reach(file, home.as_deref()));
        let taken = self.add(slot, near);
        if far.is_empty() {
            return taken;
        }
        let names: Vec<_> = far
            .iter()
            .map(|file| {
                file.file_name()
                    .unwrap_or(file.as_os_str())
                    .to_string_lossy()
            })
            .collect();
        let out_of_reach = format!(
            "Outside your home folder, where the app reads no dropped or pasted file: {}. \
             Attach it with the paperclip.",
            names.join(", ")
        );
        Err(match taken {
            Ok(()) => out_of_reach,
            Err(refused) => format!("{refused}. {out_of_reach}"),
        })
    }

    /// Puts files under a box. One that Tasket does not take is left out and named in
    /// the error; the others are taken all the same.
    pub(crate) fn add(&mut self, slot: Slot, paths: Vec<PathBuf>) -> Result<(), String> {
        let (mut large, mut unread) = (Vec::new(), Vec::new());
        for path in paths {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            match std::fs::metadata(&path) {
                Ok(about) if about.is_file() && about.len() <= MAX_FILE as u64 => {
                    let files = self.waiting.entry(slot).or_default();
                    let from = Source::File(path);
                    if !files.iter().any(|file| file.from == from) {
                        let size = about.len();
                        files.push(Waiting { from, name, size });
                    }
                }
                Ok(about) if about.is_file() => large.push(name),
                // A folder, or a file that is gone or not the user's to read.
                _ => unread.push(name),
            }
        }
        let refused: Vec<String> = [
            ("Over 10 MiB, which Tasket does not take", large),
            ("Not a file Tasket can read", unread),
        ]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(why, names)| format!("{why}: {}", names.join(", ")))
        .collect();
        if refused.is_empty() {
            Ok(())
        } else {
            Err(refused.join(". "))
        }
    }

    /// Files dragged over the window would go under `landing`. Where they are over it
    /// is not known: winit tells only that they are.
    pub(crate) fn hover(&mut self, landing: Option<Slot>) {
        self.over = Some(landing);
    }

    pub(crate) fn is_hovered(&self) -> bool {
        self.over.is_some()
    }

    /// While files are over the window: where a drop puts them now.
    pub(crate) fn retarget(&mut self, landing: Option<Slot>) {
        if self.over.is_some() {
            self.over = Some(landing);
        }
    }

    /// The files were dropped, or left the window.
    pub(crate) fn hover_ended(&mut self) {
        self.over = None;
    }

    /// The colour of a box's edge: the accent while a drop would put files under it.
    pub(crate) fn edge(&self, t: T, slot: Slot, usual: Color) -> Color {
        if self.over == Some(Some(slot)) {
            t.accent
        } else {
            usual
        }
    }

    /// The colour a box is filled with: tinted while a drop would put files under it,
    /// which shows in Roll call too, where the accent is the ink of every edge.
    pub(crate) fn ground(&self, t: T, slot: Slot) -> Color {
        if self.over == Some(Some(slot)) {
            t.accent_tint
        } else {
            t.paper
        }
    }

    /// Says over the window where a drop goes, while files are dragged over it.
    pub(crate) fn drop_note<'a>(&self, t: T) -> Option<Element<'a, AppMessage>> {
        let note = match self.over? {
            Some(Slot::New) => "Drop to attach to the new task".to_owned(),
            Some(Slot::Task(id)) => format!("Drop to attach to your reply on #{id}"),
            None => "No box on this screen takes files".to_owned(),
        };
        let (ground, ink) = match self.over? {
            Some(_) => (t.accent, t.on_accent),
            None => (t.ink, t.paper),
        };
        let note = text(note).size(t.size.body).font(theme::MEDIUM).color(ink);
        let note = container(note)
            .padding([10.0, 18.0])
            .style(move |_| container::Style {
                shadow: t.shadow(),
                ..theme::fill(ground, t.panel_radius)
            });
        Some(note.into())
    }

    pub(crate) fn has(&self, slot: Slot) -> bool {
        self.waiting.contains_key(&slot)
    }

    /// The files under a box, for sending: the box is left without them.
    pub(crate) fn take(&mut self, slot: Slot) -> Vec<Waiting> {
        self.waiting.remove(&slot).unwrap_or_default()
    }

    /// The files of a send that failed, back under their box and before any added since.
    pub(crate) fn give_back(&mut self, slot: Slot, mut files: Vec<Waiting>) {
        if files.is_empty() {
            return;
        }
        let since = self.waiting.entry(slot).or_default();
        since.retain(|file| !files.contains(file));
        files.append(since);
        *since = files;
    }

    /// The paperclip of a box, which opens the file dialog.
    pub(crate) fn clip<'a>(&self, t: T, slot: Slot) -> Element<'a, AppMessage> {
        let choose = AppMessage::Attach(Message::Choose(slot));
        button(ui::icon(Icon::Clip, 18.0).color(t.muted))
            .padding([2.0, 5.0])
            .style(t.ghost())
            .on_press_maybe((!self.choosing).then_some(choose))
            .into()
    }

    /// The files that wait under a box, when there are any.
    pub(crate) fn line<'a>(&'a self, t: T, slot: Slot) -> Option<Element<'a, AppMessage>> {
        let files = self.waiting.get(&slot)?;
        let mut line = Row::new().spacing(6);
        for (at, file) in files.iter().enumerate() {
            let name = text(format!("{} · {}", file.name, size_text(file.size)))
                .size(t.size.small)
                .font(MONO)
                .color(t.muted);
            let off = button(ui::icon(Icon::Close, t.size.small - 2.0).color(t.muted))
                .padding([1.0, 4.0])
                .style(t.ghost())
                .on_press(AppMessage::Attach(Message::Off(slot, at)));
            line = line.push(
                container(row![name, off].spacing(2).align_y(Alignment::Center))
                    .padding(Padding::from([1.0, 2.0]).left(8))
                    .style(move |_| theme::outline(t.soft, t.line, 1.0, 6.0)),
            );
        }
        Some(line.wrap().vertical_spacing(6).into())
    }
}

/// Uploads the files in their order and answers their ids, for the task or the comment
/// that is sent to take.
pub(crate) async fn upload(
    client: &Client,
    files: Vec<Waiting>,
) -> Result<Vec<AttachmentId>, String> {
    let mut ids = Vec::with_capacity(files.len());
    for Waiting { from, name, .. } in files {
        let bytes = match from {
            Source::Uploaded(id) => {
                ids.push(id);
                continue;
            }
            Source::Held(bytes) => bytes.to_vec(),
            Source::File(path) => {
                match tokio::task::spawn_blocking(move || std::fs::read(path)).await {
                    Ok(Ok(bytes)) => bytes,
                    Ok(Err(err)) => return Err(format!("{name}: {err}")),
                    Err(err) => return Err(format!("{name}: {err}")),
                }
            }
        };
        let uploaded = client.upload_attachment(Some(&name), bytes).await;
        ids.push(uploaded.map_err(link::text)?.id);
    }
    Ok(ids)
}

/// Whether the app can read a dropped file where its path says. `sandbox_home` is the
/// home folder when the app runs in the Flatpak. A link is followed first: one that
/// leads out of the home folder names something else in the sandbox, or nothing.
fn in_reach(file: &Path, sandbox_home: Option<&Path>) -> bool {
    sandbox_home.is_none_or(|home| file.canonicalize().is_ok_and(|real| real.starts_with(home)))
}

/// A size as Tasket writes it: whole KiB up to a MiB, then MiB with one decimal.
pub(crate) fn size_text(bytes: u64) -> String {
    if bytes < 1 << 20 {
        format!("{} KiB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MiB", bytes as f64 / f64::from(1 << 20))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(folder: &std::path::Path, name: &str, size: usize) -> PathBuf {
        let path = folder.join(name);
        std::fs::write(&path, vec![0; size]).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn a_sandbox_reads_a_dropped_file_in_the_home_folder_alone() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        let home = folder.join("home");
        std::fs::create_dir(&home).unwrap();
        let inside = file(&home, "a.png", 1);
        let outside = file(&folder, "b.png", 1);
        std::os::unix::fs::symlink(&folder, home.join("elsewhere")).unwrap();
        assert!(in_reach(&inside, Some(&home)));
        assert!(!in_reach(&outside, Some(&home)));
        assert!(!in_reach(&home.join("elsewhere/b.png"), Some(&home)));
        assert!(!in_reach(&home.join("gone.png"), Some(&home)));
        assert!(in_reach(&outside, None));
    }

    #[test]
    fn a_box_takes_files_up_to_the_limit_and_names_what_it_leaves_out() {
        let folder = tempfile::tempdir().unwrap();
        let log = file(folder.path(), "build.log", 10);
        let huge = file(folder.path(), "huge.bin", MAX_FILE + 1);
        let mut state = State::default();
        let refused = state.add(
            Slot::New,
            vec![log.clone(), huge, folder.path().to_owned(), log.clone()],
        );
        let folder_name = folder.path().file_name().unwrap().to_string_lossy();
        assert_eq!(
            refused,
            Err(format!(
                "Over 10 MiB, which Tasket does not take: huge.bin. \
                 Not a file Tasket can read: {folder_name}"
            ))
        );
        // The same file twice waits once.
        let waiting = state.take(Slot::New);
        assert_eq!(waiting.len(), 1);
        assert_eq!(
            (waiting[0].name.as_str(), waiting[0].size),
            ("build.log", 10)
        );
        assert!(state.take(Slot::New).is_empty());
    }

    #[test]
    fn the_files_of_a_send_that_failed_come_back_before_what_was_added_since() {
        let folder = tempfile::tempdir().unwrap();
        let mut state = State::default();
        let first = file(folder.path(), "first.txt", 1);
        let second = file(folder.path(), "second.txt", 1);
        state.add(Slot::Task(14), vec![first.clone()]).unwrap();
        let sent = state.take(Slot::Task(14));
        state.add(Slot::Task(14), vec![second, first]).unwrap();
        state.give_back(Slot::Task(14), sent);
        let names: Vec<_> = state.take(Slot::Task(14));
        let names: Vec<_> = names.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["first.txt", "second.txt"]);
        // A file taken off leaves the others, and the last one leaves no line.
        state
            .add(Slot::New, vec![folder.path().join("first.txt")])
            .unwrap();
        let _ = state.update(Message::Off(Slot::New, 0));
        assert!(state.waiting.is_empty());
    }

    #[test]
    fn what_a_paste_brings_beside_words_waits_under_its_box() {
        let slot = Slot::Task(14);
        let picture = |png: &[u8]| {
            let name = "pasted.png".to_owned();
            let png = png.to_vec();
            Ok(clip::Held::Picture(clip::Picture { name, png }))
        };
        let mut state = State::default();
        // A key held down pastes again while the first paste is read, and the same
        // picture again after it.
        assert!(state.pastes(slot));
        assert!(!state.pastes(slot));
        assert!(state.pastes(Slot::New));
        for _ in 0..2 {
            assert_eq!(state.pasted(slot, picture(&[1, 2, 3])), Ok(false));
        }
        assert!(state.pastes(slot));
        assert_eq!(state.pasted(slot, picture(&[4, 5])), Ok(false));
        // Words are the box's own to paste, and nothing is nothing.
        assert_eq!(state.pasted(slot, Ok(clip::Held::Words)), Ok(true));
        assert_eq!(state.pasted(slot, Ok(clip::Held::Nothing)), Ok(false));
        let failed = Err("The pasted picture: bad".to_owned());
        assert_eq!(
            state.pasted(slot, failed.clone()),
            failed.map(|_: clip::Held| false)
        );

        let folder = tempfile::tempdir().unwrap();
        let log = file(folder.path(), "build.log", 10);
        assert_eq!(
            state.pasted(slot, Ok(clip::Held::Files(vec![log]))),
            Ok(false)
        );
        let waiting = state.take(slot);
        let sizes: Vec<_> = waiting
            .iter()
            .map(|file| (file.name.as_str(), file.size))
            .collect();
        assert_eq!(
            sizes,
            [("pasted.png", 3), ("pasted.png", 2), ("build.log", 10)]
        );
        let huge = vec![0; MAX_FILE + 1];
        assert_eq!(
            state.pasted(slot, picture(&huge)).err().as_deref(),
            Some("Over 10 MiB, which Tasket does not take: pasted.png")
        );
    }

    #[test]
    fn a_new_pick_brings_its_screenshot_in_place_of_the_last_ones() {
        let folder = tempfile::tempdir().unwrap();
        let shot = |id| Attachment {
            id,
            task: None,
            comment: None,
            name: Some("widget.png".into()),
            mime: "image/png".into(),
            size: 2048,
            width: None,
            height: None,
            created_at: 1,
        };
        let mut state = State::default();
        state.uploaded(Slot::New, &[shot(4)]);
        let log = file(folder.path(), "build.log", 10);
        state.add(Slot::New, vec![log]).unwrap();
        state.uploaded(Slot::New, &[shot(5)]);
        let waiting = state.take(Slot::New);
        let what: Vec<_> = waiting.iter().map(|file| (&file.from, file.size)).collect();
        assert_eq!(what.len(), 2);
        assert!(matches!(what[0], (Source::File(_), 10)), "{what:?}");
        assert_eq!(what[1], (&Source::Uploaded(5), 2048));
        // A pick without uploads leaves no line.
        state.uploaded(Slot::New, &[]);
        assert!(!state.has(Slot::New));
    }

    #[test]
    fn sizes_read_as_in_the_chat() {
        assert_eq!(size_text(1), "1 KiB");
        assert_eq!(size_text(2048), "2 KiB");
        assert_eq!(size_text(3 << 19), "1.5 MiB");
    }
}

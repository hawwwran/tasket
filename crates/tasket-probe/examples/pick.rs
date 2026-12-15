//! A small window to try the picker in:
//!
//! ```sh
//! cargo run -p tasket-probe --features iced --example pick
//! ```
//!
//! Run without `TASKET_DATA_DIR`, it links to every Tasket server of this crate's calls
//! that runs. Ctrl+Shift+C picks, as does Pick element in Tasket desktop. The five places
//! an Iced app adds are marked `tasket-probe`; an app puts each under
//! `#[cfg(feature = "tasket")]`, so that its release build holds nothing of the crate.
//! `here` marks the notes and the Add button with where they are written, which a pick of
//! them tells; an app calls its own `here`, which is the crate's only with the feature on
//! (the crate's README shows it).

use iced::widget::{button, column, container, row, text, text_input};
use iced::{Element, Subscription, Task};

fn main() -> iced::Result {
    iced::application(Notes::default, Notes::update, Notes::view)
        .title("tasket-probe example")
        .subscription(Notes::subscription)
        .window_size((640.0, 420.0))
        .run()
}

#[derive(Default)]
struct Notes {
    draft: String,
    notes: Vec<String>,
    // tasket-probe: its state.
    probe: tasket_probe::Probe,
}

#[derive(Debug, Clone)]
enum Message {
    Draft(String),
    Add,
    Clear,
    // tasket-probe: its message.
    Probe(tasket_probe::Message),
}

impl Notes {
    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Draft(draft) => self.draft = draft,
            Message::Add => {
                let note = self.draft.trim();
                if !note.is_empty() {
                    self.notes.push(note.to_owned());
                }
                self.draft.clear();
            }
            Message::Clear => self.notes.clear(),
            // tasket-probe: its arm in `update`.
            Message::Probe(message) => return self.probe.update(message).map(Message::Probe),
        }
        Task::none()
    }

    // tasket-probe: its subscription.
    fn subscription(&self) -> Subscription<Message> {
        self.probe.subscription().map(Message::Probe)
    }

    fn view(&self) -> Element<'_, Message> {
        let add = row![
            text_input("A note", &self.draft)
                .id("draft")
                .on_input(Message::Draft)
                .on_submit(Message::Add),
            tasket_probe::here(button("Add").on_press(Message::Add)),
        ]
        .spacing(8);
        let notes = column(
            self.notes
                .iter()
                .map(|note| tasket_probe::here(text(note.as_str()))),
        )
        .spacing(4);
        // Names given to widgets are what a pick reports and an agent searches the code
        // for.
        let page = column![
            container(text("Notes").size(22)).id("title"),
            container(add).id("add-note"),
            container(notes).id("notes"),
            container(button("Clear").on_press(Message::Clear)).id("clear"),
        ]
        .spacing(16)
        .padding(24);
        // tasket-probe: around the root element.
        self.probe.wrap(page, Message::Probe)
    }
}

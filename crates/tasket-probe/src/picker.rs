//! The picking state every toolkit shares: what the picker is doing, the servers the app is
//! linked to, and which of them a pick goes to. Each toolkit turns its own keys, clicks and
//! drawing into these calls.

use crate::link::{Link, Note};
use crate::overlay::{self, Choice};
use crate::scene::Rect;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) enum Mode {
    #[default]
    Off,
    /// The key found several servers: the user chooses which one the pick goes to.
    Choosing,
    Picking,
    /// Picked: the widget stays outlined until the screenshot is taken.
    Shooting(Rect),
}

#[derive(Debug, Default)]
pub(crate) struct Picker {
    mode: Mode,
    /// The servers the app is registered with.
    links: Vec<Link>,
    /// Where the pick goes, by its link's serial: the server that asked for it, or the one
    /// the user chose. None while no server is linked: the pick is written to files.
    to: Option<u64>,
}

impl Picker {
    pub(crate) fn mode(&self) -> Mode {
        self.mode
    }

    /// The key: picks for the one server linked, asks which of several, and stops picking
    /// or choosing when pressed again.
    pub(crate) fn toggle(&mut self) {
        (self.mode, self.to) = match (self.mode, self.links.as_slice()) {
            (Mode::Choosing | Mode::Picking, _) => (Mode::Off, None),
            (Mode::Off | Mode::Shooting(_), []) => (Mode::Picking, None),
            (Mode::Off | Mode::Shooting(_), [only]) => (Mode::Picking, Some(only.serial)),
            (Mode::Off | Mode::Shooting(_), _) => (Mode::Choosing, None),
        };
    }

    /// The server the user chose from the list, by its link's serial.
    pub(crate) fn chose(&mut self, serial: u64) {
        // A server's own request may have started picking meanwhile.
        if self.mode == Mode::Choosing {
            self.mode = Mode::Picking;
            self.to = Some(serial);
        }
    }

    pub(crate) fn stop(&mut self) {
        self.mode = Mode::Off;
        self.to = None;
    }

    /// Keeps the widget picked outlined for the screenshot, and gives where the pick goes,
    /// taken now: another server may ask for a pick while the screenshot is taken.
    pub(crate) fn picked(&mut self, bounds: Rect) -> Option<u64> {
        self.mode = Mode::Shooting(bounds);
        self.to.take()
    }

    /// Takes the outline down once the screenshot is taken, unless picking started again
    /// in the meantime.
    pub(crate) fn shot(&mut self) {
        if matches!(self.mode, Mode::Shooting(_)) {
            self.mode = Mode::Off;
        }
    }

    /// The link of the server a pick goes to, while that server is still linked.
    pub(crate) fn link(&self, to: Option<u64>) -> Option<Link> {
        self.links
            .iter()
            .find(|link| Some(link.serial) == to)
            .cloned()
    }

    /// The list of servers while the user chooses; empty otherwise.
    pub(crate) fn choices(&self) -> Vec<Choice> {
        if self.mode != Mode::Choosing {
            return Vec::new();
        }
        let servers = self
            .links
            .iter()
            .map(|link| (link.serial, link.port, &*link.data_dir));
        overlay::choices(servers, overlay::home().as_deref())
    }

    /// What the watcher and the links tell. True when a server asks the app to pick: the
    /// user turns from Tasket to the app's window, which should come forward.
    pub(crate) fn heard(&mut self, note: Note) -> bool {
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
            Note::Unlinked { serial } => {
                self.links.retain(|link| link.serial != serial);
                if self.mode == Mode::Choosing && self.links.is_empty() {
                    self.mode = Mode::Off;
                }
            }
            Note::Pick { serial } => {
                self.mode = Mode::Picking;
                self.to = Some(serial);
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linked(ports: &[u16]) -> Picker {
        let mut picker = Picker::default();
        for (serial, port) in (1..).zip(ports) {
            picker.heard(Note::Linked(Link::stand_in(serial, *port, "/data")));
        }
        picker
    }

    #[test]
    fn the_key_picks_for_the_one_server_and_asks_which_of_several() {
        let mut none = linked(&[]);
        none.toggle();
        assert_eq!((none.mode, none.to), (Mode::Picking, None), "to files");

        let mut one = linked(&[7788]);
        one.toggle();
        assert_eq!((one.mode, one.to), (Mode::Picking, Some(1)));

        let mut two = linked(&[7788, 7797]);
        two.toggle();
        assert_eq!((two.mode, two.to), (Mode::Choosing, None));
        assert_eq!(two.choices().len(), 2);
        two.chose(2);
        assert_eq!((two.mode, two.to), (Mode::Picking, Some(2)));
        assert!(two.choices().is_empty());
        two.toggle();
        assert_eq!((two.mode, two.to), (Mode::Off, None));

        two.toggle();
        two.stop();
        assert_eq!(two.mode, Mode::Off, "Esc");
        two.toggle();
        two.toggle();
        assert_eq!(two.mode, Mode::Off, "the key again");

        // The list goes when no server is left to choose.
        two.toggle();
        two.heard(Note::Unlinked { serial: 1 });
        assert_eq!(two.mode, Mode::Choosing);
        two.heard(Note::Unlinked { serial: 2 });
        assert_eq!(two.mode, Mode::Off);
    }

    #[test]
    fn a_server_that_asks_while_the_list_is_open_gets_the_pick() {
        let mut picker = linked(&[7788, 7797]);
        picker.toggle();
        assert!(picker.heard(Note::Pick { serial: 2 }));
        picker.chose(1);
        assert_eq!((picker.mode, picker.to), (Mode::Picking, Some(2)));
    }

    #[test]
    fn a_pick_goes_where_it_was_meant_for_when_it_was_picked() {
        let mut picker = linked(&[7788, 7797]);
        picker.heard(Note::Pick { serial: 2 });
        let widget = Rect::new(10.0, 10.0, 80.0, 30.0);
        let to = picker.picked(widget);
        assert_eq!(picker.mode, Mode::Shooting(widget));
        // The other server asks before the screenshot comes: the first pick stays its own.
        picker.heard(Note::Pick { serial: 1 });
        assert_eq!(picker.link(to).map(|link| link.port), Some(7797));
        picker.shot();
        assert_eq!(
            picker.mode,
            Mode::Picking,
            "picking for the other server goes on"
        );
        // A server gone by then: the pick goes to files.
        picker.heard(Note::Unlinked { serial: 2 });
        assert!(picker.link(to).is_none());
    }
}

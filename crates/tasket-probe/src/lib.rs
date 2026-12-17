//! Picks a widget in the dev build of a Rust desktop app, as Tasket's browser extension
//! picks an element on a web page (plan, Phase 8). The app builds the crate in behind a
//! feature of its own, so its release build holds nothing of it. `examples/pick.rs` is a
//! small Iced app with the five places an app adds marked. An egui app on eframe adds
//! three: an `egui::Probe` in its state, `Probe::input` in `App::raw_input_hook` and
//! `Probe::show` at the end of `App::update`. In an Iced app, `here` marks a widget with
//! where the code that builds it is written, which a pick tells.
//!
//! On GNOME's Wayland session no program can outline a widget in another program's window
//! or learn where the pointer is over it, so the app picks for itself: Ctrl+Shift+C starts
//! picking, the widget under the pointer is outlined, Alt+Up and Alt+Down move to its
//! parent and back, a click picks it and Esc stops.
//!
//! It finds Tasket's running servers, which list themselves in `$XDG_RUNTIME_DIR/tasket/`
//! (`TASKET_DATA_DIR` narrows them to that data dir's), and registers the app with each,
//! reading the token from its data dir. A server can then ask the app to pick, and the
//! pick goes back to it with a screenshot of the widget. A pick started with the key goes
//! to the one server found. With several, the key first lists them over the window by
//! their data dirs, and a number or a click chooses; with none, the pick is written to
//! files in `$XDG_RUNTIME_DIR/tasket-probe/`.
//!
//! The crate's README.md tells how an app takes it in: the registry, the feature, the
//! additions for each toolkit, a dev release and a Flatpak's permissions.

// Cargo cannot tie a dependency to the dev profile: an app that switched its feature on in
// a release build would ship the picker. A dev release, which an app publishes apart from
// its standard release, holds it on purpose with `dev-release` (plan, Phase 8b).
#[cfg(all(
    any(feature = "iced", feature = "egui"),
    not(debug_assertions),
    not(feature = "dev-release")
))]
compile_error!(
    "tasket-probe is for dev builds only: build the release without the feature that brings it in, \
     or turn on `dev-release` for a dev release published apart from it"
);

// tasket-probe-macros marks widgets with `::tasket_probe::here`, which the crate's own
// tests reach by this name.
#[cfg(test)]
extern crate self as tasket_probe;

#[cfg(any(feature = "iced", feature = "egui", test))]
mod scene;

#[cfg(any(feature = "iced", feature = "egui"))]
mod capture;
#[cfg(any(feature = "iced", feature = "egui"))]
mod deliver;
#[cfg(feature = "egui")]
mod egui_probe;
#[cfg(any(feature = "iced", feature = "egui"))]
mod http;
#[cfg(feature = "iced")]
mod iced_here;
#[cfg(feature = "iced")]
mod iced_probe;
#[cfg(any(feature = "iced", feature = "egui"))]
mod link;
#[cfg(any(feature = "iced", feature = "egui"))]
mod overlay;
#[cfg(any(feature = "iced", feature = "egui"))]
mod picker;
#[cfg(any(feature = "iced", feature = "egui"))]
mod servers;

#[cfg(feature = "iced")]
pub use iced_here::here;
#[cfg(feature = "iced")]
pub use iced_probe::{Message, Probe};

/// The picker for egui, apart from Iced's `Probe`: one build may have both features on.
#[cfg(feature = "egui")]
pub mod egui {
    pub use crate::egui_probe::Probe;
}

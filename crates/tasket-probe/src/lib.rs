//! Picks a widget in the dev build of a Rust desktop app, as Tasket's browser extension
//! picks an element on a web page (plan, Phase 8). The app builds the crate in behind a
//! feature of its own, so its release build holds nothing of it. `examples/pick.rs` is a
//! small Iced app with the five places an app adds marked.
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

// Cargo cannot tie a dependency to the dev profile: an app that switched its feature on in
// a release build would ship the picker.
#[cfg(all(feature = "iced", not(debug_assertions)))]
compile_error!(
    "tasket-probe is for dev builds only: build the release without the feature that brings it in"
);

#[cfg(any(feature = "iced", test))]
mod scene;

#[cfg(feature = "iced")]
mod capture;
#[cfg(feature = "iced")]
mod deliver;
#[cfg(feature = "iced")]
mod http;
#[cfg(feature = "iced")]
mod iced_probe;
#[cfg(feature = "iced")]
mod link;
#[cfg(feature = "iced")]
mod overlay;
#[cfg(feature = "iced")]
mod picker;
#[cfg(feature = "iced")]
mod servers;

#[cfg(feature = "iced")]
pub use iced_probe::{Message, Probe};

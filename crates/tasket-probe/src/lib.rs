//! Picks a widget in the dev build of a Rust desktop app, as Tasket's browser extension
//! picks an element on a web page (plan, Phase 8). The app builds the crate in behind a
//! feature of its own, so its release build holds nothing of it.
//!
//! On GNOME's Wayland session no program can outline a widget in another program's window
//! or learn where the pointer is over it, so the app picks for itself: Ctrl+Shift+C starts
//! picking, the widget under the pointer is outlined, Alt+Up and Alt+Down move to its
//! parent and back, a click picks it and Esc stops.
//!
//! It looks for Tasket's running servers, which list themselves in `$XDG_RUNTIME_DIR/tasket/`,
//! and tells of them on stderr; `TASKET_DATA_DIR` narrows them to that data dir's. Talking
//! to them comes in the next steps of Phase 8: until then, a pick is written to files in
//! `$XDG_RUNTIME_DIR/tasket-probe/` for judging what it tells an agent.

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
mod iced_probe;
#[cfg(feature = "iced")]
mod servers;

#[cfg(feature = "iced")]
pub use iced_probe::{Message, Probe};

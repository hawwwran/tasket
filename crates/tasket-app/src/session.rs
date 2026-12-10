//! Which display server the window goes to on Linux (plan, Phase 7b). winit 0.30 tells
//! of dropped files under X11 only, so in a Wayland session that also runs X11 programs
//! the app is one of them. `TASKET_WAYLAND=1` keeps the window on Wayland, where a box
//! takes files through its paperclip alone.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

const WAYLAND: &str = "WAYLAND_DISPLAY";
const SOCKET: &str = "WAYLAND_SOCKET";
const X11: &str = "DISPLAY";
const KEEP_WAYLAND: &str = "TASKET_WAYLAND";

/// The session's Wayland display, taken out of the app's own environment.
static TAKEN: OnceLock<OsString> = OnceLock::new();

/// Makes winit pick X11, which it does when it finds no Wayland display. For the first
/// line of `main`: the environment is changed, which only a program of one thread may do.
pub(crate) fn prefer_x11() {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let Some(wayland) = set(WAYLAND) else {
        return;
    };
    // With a Wayland socket handed in, winit stays on Wayland whatever is taken out.
    if set(KEEP_WAYLAND).is_some_and(|keep| keep == "1") || set(SOCKET).is_some() {
        return;
    }
    // winit does not fall back to Wayland once it picked X11: a `DISPLAY` left over
    // from elsewhere, with no X server behind it, must not take the window away.
    let x11 = set(X11).and_then(|display| local_socket(display.to_str()?));
    if !x11.is_some_and(|socket| answers(&socket)) {
        return;
    }
    // SAFETY: called before the app starts a thread, so nothing reads the environment
    // meanwhile.
    unsafe { std::env::remove_var(WAYLAND) };
    let _ = TAKEN.set(wayland);
}

/// The socket of an X display on this machine (`:0`, `:1.0`). None for a display of
/// another host, as an SSH session forwards one.
fn local_socket(display: &str) -> Option<PathBuf> {
    let number = display.strip_prefix(':')?;
    let number = number.split_once('.').map_or(number, |(number, _)| number);
    let number: u32 = number.parse().ok()?;
    Some(PathBuf::from(format!("/tmp/.X11-unix/X{number}")))
}

#[cfg(unix)]
fn answers(socket: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(socket).is_ok()
}

#[cfg(not(unix))]
fn answers(_: &Path) -> bool {
    false
}

/// Whether the window is on Wayland: no X11 display was found for it, or the user
/// asked for Wayland.
pub(crate) fn on_wayland() -> bool {
    [WAYLAND, SOCKET]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// What to try when the window did not open, for the error's last words.
pub(crate) fn way_out() -> &'static str {
    match TAKEN.get() {
        Some(_) => "the window was to open under X11; TASKET_WAYLAND=1 keeps it on Wayland",
        None => "no window could be opened",
    }
}

/// Gives a program the app starts the session's Wayland display back: what the desktop
/// opens for the app, or the server it starts, is no X11 program because the app is one.
pub(crate) fn hand_on(command: &mut Command) {
    if let Some(wayland) = TAKEN.get() {
        command.env(WAYLAND, wayland);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_display_of_this_machine_has_a_socket_to_ask() {
        let socket = |display| local_socket(display).map(|socket| socket.display().to_string());
        assert_eq!(socket(":0").as_deref(), Some("/tmp/.X11-unix/X0"));
        assert_eq!(socket(":99.0").as_deref(), Some("/tmp/.X11-unix/X99"));
        assert_eq!(socket("localhost:10.0"), None);
        assert_eq!(socket(":"), None);
    }
}

//! Hands things to the desktop to open: a link to its handler, a folder to the file
//! manager. Nothing comes back: the desktop shows what it opened, or its own error.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

use tasket_types::paths;

#[cfg(target_os = "macos")]
const OPENER: &str = "open";
#[cfg(windows)]
const OPENER: &str = "explorer";
#[cfg(not(any(target_os = "macos", windows)))]
const OPENER: &str = "xdg-open";

/// Opens a web or mail link. Inside the Flatpak the sandbox's opener asks the portal.
pub(crate) fn open_link(uri: &str) {
    // `explorer` takes some links for a folder: Windows gets its own way when it is built
    // for.
    if cfg!(windows) {
        return;
    }
    let mut opener = Command::new(OPENER);
    opener.arg(uri);
    run(opener);
}

/// Shows a folder of the data dir in the file manager. From inside the Flatpak the host's
/// opener is asked, as the host sees the data dir at the same path; the portal would ask
/// the user to pick an app for a folder first.
pub(crate) fn show_folder(folder: &Path) {
    let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_owned());
    let mut opener = if paths::in_flatpak() {
        // Run in the folder itself: `flatpak-spawn` names the app's own directory to the
        // host, which may not have it.
        let mut directory = OsString::from("--directory=");
        directory.push(&folder);
        // `setsid -f` hands the opener over and ends at once: on a desktop where it stays
        // until the file manager closes, no `flatpak-spawn` keeps the sandbox running
        // after the app.
        let mut on_host = Command::new("flatpak-spawn");
        on_host
            .arg("--host")
            .arg(directory)
            .args(["setsid", "-f", OPENER]);
        on_host
    } else {
        Command::new(OPENER)
    };
    opener.arg(folder);
    run(opener);
}

fn run(mut opener: Command) {
    let opened = opener
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match opened {
        // Waited for, so it does not linger as a zombie while the app runs.
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(err) => eprintln!("tasket-app: running {:?}: {err}", opener.get_program()),
    }
}

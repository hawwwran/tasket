//! Hands things to the desktop to open: a link to its handler, a folder to the file
//! manager, a file to the app for its kind. Nothing comes back: the desktop shows what it
//! opened, or its own error.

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

/// Shows a folder of the data dir in the file manager.
pub(crate) fn show_folder(folder: &Path) {
    open(folder, folder);
}

/// The kinds of file that only show something when opened: pictures, documents, text and
/// archives. An agent or a page may have attached the file, so nothing the desktop might
/// run is handed to its opener: a launcher, a script, a program, a page with scripts
/// (which XML and SVG can be, in a browser).
const SHOWN: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "pdf", "txt", "log", "md", "json", "csv", "tsv",
    "yaml", "yml", "toml", "diff", "patch", "har", "zip", "gz", "tar",
];

/// Opens a file of the data dir in the app the desktop has for its kind. A file of any
/// other kind than `SHOWN` is shown in its folder instead, where the file manager's own
/// rules for running things hold.
pub(crate) fn open_file(file: &Path) {
    let folder = file.parent().unwrap_or(file);
    open(if shows(file) { file } else { folder }, folder);
}

fn shows(file: &Path) -> bool {
    let kind = file.extension().and_then(|kind| kind.to_str());
    kind.is_some_and(|kind| SHOWN.contains(&kind.to_ascii_lowercase().as_str()))
}

/// Hands a path of the data dir to the opener. From inside the Flatpak the host's opener is
/// asked, run in `folder`: the host sees the data dir at the same path, and the portal
/// would ask the user to pick an app first.
fn open(path: &Path, folder: &Path) {
    let absolute = |path: &Path| std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut opener = if paths::in_flatpak() {
        // Not the app's own directory, which `flatpak-spawn` would name to the host: the
        // host may not have it.
        let mut directory = OsString::from("--directory=");
        directory.push(absolute(folder));
        // `setsid -f` hands the opener over and ends at once: on a desktop where it stays
        // until the window it opened closes, no `flatpak-spawn` keeps the sandbox running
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
    opener.arg(absolute(path));
    run(opener);
}

fn run(mut opener: Command) {
    crate::session::hand_on(&mut opener);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_that_shows_something_is_opened() {
        for shown in ["14/17-spec.PDF", "14/18.png", "14/19-build.log"] {
            assert!(shows(Path::new(shown)), "{shown}");
        }
        for other in [
            "14/20-report.desktop",
            "14/21-setup.sh",
            "14/22-page.html",
            "14/26-feed.xml",
            "14/27-logo.svg",
            "14/23-README",
            "14/24-tool.pdf.exe",
            "14/25.bin",
        ] {
            assert!(!shows(Path::new(other)), "{other}");
        }
    }
}

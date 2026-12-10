//! The desktop portal's file dialogs (plan, Phase 7b). Iced has no file chooser, and
//! inside the Flatpak the portal is also what lets the app read and write what the user
//! chose: the paths it answers lie where the sandbox reaches them.

use std::path::PathBuf;

/// Asks the user for files to attach. None chosen when they closed the dialog.
pub(crate) async fn open_files(title: &str) -> Result<Vec<PathBuf>, String> {
    dialog::choose(title, Wish::Several).await
}

/// Asks where to save a file, offered under `name`. None when the user closed the dialog.
pub(crate) async fn save_file(title: &str, name: &str) -> Result<Option<PathBuf>, String> {
    let chosen = dialog::choose(title, Wish::SaveAs(name)).await?;
    Ok(chosen.into_iter().next())
}

/// What a dialog is for.
enum Wish<'a> {
    /// Files to open, as many as the user picks.
    Several,
    /// A place to save a file, which is offered under this name.
    SaveAs(&'a str),
}

#[cfg(all(unix, not(target_os = "macos")))]
mod dialog {
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use futures_util::StreamExt;
    use zbus::{Connection, OwnedVariant, Proxy, Variant};

    use super::Wish;

    const DESKTOP: &str = "org.freedesktop.portal.Desktop";
    const PORTAL: &str = "/org/freedesktop/portal/desktop";
    const CHOOSER: &str = "org.freedesktop.portal.FileChooser";
    static CALLS: AtomicU32 = AtomicU32::new(0);

    /// Shows the dialog and answers the paths the user chose in it.
    pub(super) async fn choose(title: &str, wish: Wish<'_>) -> Result<Vec<PathBuf>, String> {
        let (method, option) = match wish {
            Wish::Several => ("OpenFile", ("multiple", Variant::from(true))),
            Wish::SaveAs(name) => ("SaveFile", ("current_name", Variant::from(name))),
        };
        let failed = |err: zbus::Error| format!("The desktop's file dialog: {err}");
        let bus = Connection::session().await.map_err(failed)?;
        // The answer is a signal from an object named after the caller and a token of the
        // caller's choosing: listening there before the call cannot miss it.
        let token = format!(
            "tasket_{}_{}",
            std::process::id(),
            CALLS.fetch_add(1, Ordering::Relaxed)
        );
        let caller = bus
            .unique_name()
            .map(|name| name.trim_start_matches(':').replace('.', "_"))
            .unwrap_or_default();
        let request = Proxy::new(
            &bus,
            DESKTOP,
            format!("{PORTAL}/request/{caller}/{token}"),
            "org.freedesktop.portal.Request",
        )
        .await
        .map_err(failed)?;
        let mut answers = request.receive_signal("Response").await.map_err(failed)?;
        let options = HashMap::from([option, ("handle_token", Variant::from(token))]);
        // No parent window is named, which on Wayland takes a handle Iced does not give:
        // the dialog is a window of its own.
        bus.call_method(
            Some(DESKTOP),
            PORTAL,
            Some(CHOOSER),
            method,
            &("", title, options),
        )
        .await
        .map_err(failed)?;
        let answer = answers
            .next()
            .await
            .ok_or("The desktop's file dialog went away without an answer.")?;
        let body = answer.body();
        let (code, mut chosen): (u32, HashMap<String, OwnedVariant>) =
            body.deserialize().map_err(failed)?;
        match code {
            0 => {}
            // The user closed the dialog.
            1 => return Ok(Vec::new()),
            _ => return Err("The desktop's file dialog ended without an answer.".to_owned()),
        }
        let uris = chosen
            .remove("uris")
            .and_then(|uris| Vec::<String>::try_from(uris).ok())
            .unwrap_or_default();
        let not_here = |uri: &String| format!("Not a file on this computer: {uri}");
        uris.iter()
            .map(|uri| path_of(uri).ok_or_else(|| not_here(uri)))
            .collect()
    }

    /// The path of a `file://` URI, which spells every byte outside its few plain
    /// characters as `%` and two hex digits.
    pub(super) fn path_of(uri: &str) -> Option<PathBuf> {
        let rest = uri.strip_prefix("file://")?;
        // Before the path a host may stand, this computer's.
        let mut spelled = rest[rest.find('/')?..].bytes();
        let mut path = Vec::new();
        while let Some(byte) = spelled.next() {
            if byte == b'%' {
                let digits = [spelled.next()?, spelled.next()?];
                let digits = std::str::from_utf8(&digits).ok()?;
                path.push(u8::from_str_radix(digits, 16).ok()?);
            } else {
                path.push(byte);
            }
        }
        Some(PathBuf::from(OsString::from_vec(path)))
    }
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
mod dialog {
    use std::path::PathBuf;

    use super::Wish;

    pub(super) async fn choose(_: &str, wish: Wish<'_>) -> Result<Vec<PathBuf>, String> {
        let (Wish::Several | Wish::SaveAs(_)) = wish;
        Err("Tasket has no file dialog on this system yet.".to_owned())
    }
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    use std::path::Path;

    use super::dialog::path_of;

    #[test]
    fn a_file_uri_gives_its_path() {
        let path = path_of("file:///home/u/Sn%C3%ADmek%20obrazovky%20%231.png").unwrap();
        assert_eq!(path, Path::new("/home/u/Snímek obrazovky #1.png"));
        // The document portal's paths inside the Flatpak are plain.
        let path = path_of("file:///run/user/1000/doc/3f2a/build.log").unwrap();
        assert_eq!(path, Path::new("/run/user/1000/doc/3f2a/build.log"));
        assert_eq!(path_of("https://example.org/build.log"), None);
        assert_eq!(path_of("file:///tmp/100%"), None);
    }

    /// Opens the desktop's dialog, so it is run by hand, or against a stand-in for the
    /// portal on a bus of its own: `cargo test -p tasket-app -- --ignored the_dialog`.
    #[tokio::test]
    #[ignore = "opens the desktop's file dialog"]
    async fn the_dialog_answers_what_was_chosen() {
        let chosen = super::open_files("Attach files").await.unwrap();
        println!("chosen: {chosen:?}");
        if let Ok(expected) = std::env::var("TASKET_PORTAL_ANSWERS") {
            assert_eq!(chosen, [Path::new(&expected)]);
        }
        let saved = super::save_file("Save the attachment", "build.log")
            .await
            .unwrap();
        println!("saved: {saved:?}");
    }
}

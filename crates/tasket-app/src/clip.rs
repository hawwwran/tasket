//! What the clipboard holds beside words (plan, Phase 7b): the files copied in a file
//! manager and a picture. Iced's clipboard reads text only, so these come through arboard,
//! which reads the X11 clipboard: the app's own under XWayland (session module).
//!
//! Reading asks the clipboard's owner and waits for its answer, and packing a large
//! picture takes a moment: not for the thread that draws.

use std::io::Cursor;
use std::path::PathBuf;

use arboard::{Clipboard, Error};
use image::{DynamicImage, ImageFormat, RgbaImage};

use crate::session;

/// The name a pasted picture is attached under.
const PICTURE: &str = "pasted.png";

/// A picture from the clipboard, as the PNG it is attached as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) name: String,
    pub(crate) png: Vec<u8>,
}

/// What a paste brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Held {
    /// The files copied in a file manager, which also puts their paths there as words.
    Files(Vec<PathBuf>),
    /// Words, which the box pastes itself: Iced reads them. Also when this module cannot
    /// tell what the clipboard holds.
    Words,
    Picture(Picture),
    Nothing,
}

/// Reads what the clipboard holds. An `Err` is a picture that could not be read.
pub(crate) fn read() -> Result<Held, String> {
    // A window on Wayland has the session's clipboard there, and arboard would read
    // whatever an X11 one holds.
    if session::on_wayland() {
        return Ok(Held::Words);
    }
    let Ok(mut clipboard) = Clipboard::new() else {
        return Ok(Held::Words);
    };
    match clipboard.get().file_list() {
        Ok(files) if !files.is_empty() => return Ok(Held::Files(files)),
        _ => {}
    }
    // An owner may answer a request for words with whatever it holds, which arboard then
    // fails to read as words: only when no picture is there either is that left to Iced.
    let unread_words = match clipboard.get_text() {
        Ok(words) if words.is_empty() => false,
        Ok(_) => return Ok(Held::Words),
        Err(Error::ContentNotAvailable) => false,
        Err(_) => true,
    };
    let failed = |err: &dyn std::fmt::Display| format!("The pasted picture: {err}");
    let raw = match clipboard.get_image() {
        Ok(raw) => raw,
        Err(Error::ContentNotAvailable) if unread_words => return Ok(Held::Words),
        Err(Error::ContentNotAvailable) => return Ok(Held::Nothing),
        Err(err) => return Err(failed(&err)),
    };
    let (width, height) = (
        u32::try_from(raw.width).unwrap_or(0),
        u32::try_from(raw.height).unwrap_or(0),
    );
    let pixels = RgbaImage::from_raw(width, height, raw.bytes.into_owned())
        .ok_or_else(|| failed(&"its size and its pixels do not match"))?;
    let mut png = Vec::new();
    DynamicImage::ImageRgba8(pixels)
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|err| failed(&err))?;
    Ok(Held::Picture(Picture {
        name: PICTURE.to_owned(),
        png,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the clipboard of the display it runs on, so it is run by hand against one
    /// whose clipboard is known, as on Xvfb with `xclip`:
    /// `TASKET_CLIP_HOLDS=picture cargo test -p tasket-app -- --ignored the_clipboard`.
    #[test]
    #[ignore = "reads the clipboard of the display it runs on"]
    fn the_clipboard_is_read_for_what_it_holds() {
        let expected = std::env::var("TASKET_CLIP_HOLDS").unwrap();
        let held = match read() {
            Ok(Held::Files(_)) => "files",
            Ok(Held::Words) => "words",
            Ok(Held::Picture(_)) => "picture",
            Ok(Held::Nothing) => "nothing",
            Err(_) => "error",
        };
        assert_eq!(held, expected);
    }
}

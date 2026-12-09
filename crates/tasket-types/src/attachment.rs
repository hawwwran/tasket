//! What an attachment's record says about its file: whether it is an image, what it is
//! called, and the name of its file in the data dir's `attachments` folder. The server
//! writes that file and agents open it, so both name it from here.

use crate::{Attachment, ImageType, MAX_IMAGE, MAX_PICTURE_PIXELS, MAX_SIDE};

/// The type stored for a file whose sender gave none.
pub const UNKNOWN_TYPE: &str = "application/octet-stream";

/// The extensions a stored file may take from its name; any other file is `.bin`. Agents'
/// file tools go by the extension, and no name gives a file one that is not listed here.
/// No image type is listed: only a file whose bytes are an image gets an image's extension.
const EXTENSIONS: &[&str] = &[
    "pdf", "txt", "log", "md", "json", "csv", "tsv", "xml", "yaml", "yml", "toml", "html", "css",
    "js", "ts", "diff", "patch", "har", "svg", "gif", "zip", "gz",
];

const NAME_LIMIT: usize = 120;

impl Attachment {
    /// Its type when its bytes are a PNG, JPEG or WebP image. What a client draws of those
    /// is narrower: see `picture`.
    pub fn image(&self) -> Option<ImageType> {
        self.mime.parse().ok()
    }

    /// An image small enough for Claude's API to take inside a tool's answer. Any other
    /// attachment reaches an agent as a file to open.
    pub fn inline(&self) -> bool {
        let side = self.width.max(self.height).unwrap_or(0);
        self.image().is_some() && self.size <= MAX_IMAGE as i64 && side <= MAX_SIDE
    }

    /// An image a client shows as a picture. One of more pixels than a client should
    /// decode is shown as a file, to open outside.
    pub fn picture(&self) -> bool {
        let pixels = u64::from(self.width.unwrap_or(0)) * u64::from(self.height.unwrap_or(0));
        self.image().is_some() && pixels <= MAX_PICTURE_PIXELS
    }

    /// The name of its file in the attachments folder: `17.png`, `18.pdf`, `19.bin`.
    pub fn file_name(&self) -> String {
        let extension = match self.image() {
            Some(image) => image.extension(),
            None => self
                .name
                .as_deref()
                .and_then(|name| name.rsplit_once('.'))
                .map(|(_, extension)| extension.to_ascii_lowercase())
                .and_then(|extension| EXTENSIONS.iter().find(|known| **known == extension))
                .copied()
                .unwrap_or("bin"),
        };
        format!("{}.{extension}", self.id)
    }

    /// What to call it where it is shown: its name, or its file's when it came without one.
    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.file_name())
    }
}

/// A file's name as its sender gave it, made fit to store and show: the last part of a
/// path, without control characters, and not endless. None when nothing is left.
pub fn clean_name(given: &str) -> Option<String> {
    let last = given.rsplit(['/', '\\']).next().unwrap_or(given);
    let name: String = last
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_owned();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    if name.chars().count() <= NAME_LIMIT {
        return Some(name);
    }
    // The end holds the extension, so the middle goes.
    let chars: Vec<char> = name.chars().collect();
    let tail: String = chars[chars.len() - 20..].iter().collect();
    let head: String = chars[..NAME_LIMIT - 21].iter().collect();
    Some(format!("{head}~{tail}"))
}

/// The type a sender gave for a file that is no image, made fit to store: never one of the
/// image types, which `Attachment::image` would take for the bytes' own.
pub fn file_type(given: Option<&str>) -> String {
    let given = given
        .and_then(|given| given.split(';').next())
        .map(|given| given.trim().to_ascii_lowercase())
        .filter(|given| {
            !given.is_empty()
                && given.len() <= 100
                && given
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/+-._".contains(&b))
        });
    match given {
        Some(given) if given.parse::<ImageType>().is_err() => given,
        _ => UNKNOWN_TYPE.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attachment(mime: &str, name: Option<&str>) -> Attachment {
        Attachment {
            id: 17,
            task: None,
            comment: None,
            name: name.map(str::to_owned),
            mime: mime.to_owned(),
            size: 1,
            width: None,
            height: None,
            created_at: 0,
        }
    }

    #[test]
    fn an_image_within_the_limits_goes_inline() {
        let sized = |width, height, size| Attachment {
            width,
            height,
            size,
            ..attachment("image/png", None)
        };
        assert!(sized(Some(2000), Some(1200), 1).inline());
        assert!(!sized(Some(1200), Some(2001), 1).inline());
        assert!(!sized(Some(100), Some(100), MAX_IMAGE as i64 + 1).inline());
        // Stored before sizes were kept: it passed the limits when it was taken.
        assert!(sized(None, None, 1).inline());
        assert!(!attachment("application/pdf", None).inline());

        // Large for an agent, still a picture for the user; a few MiB of twenty thousand
        // pixels a side is not.
        assert!(sized(Some(3840), Some(2160), 1).picture());
        assert!(!sized(Some(20_000), Some(20_000), 1).picture());
        assert!(sized(None, None, 1).picture());
        assert!(!attachment("application/pdf", None).picture());
    }

    #[test]
    fn a_stored_file_is_named_by_what_it_is() {
        let name = |mime, name| attachment(mime, name).file_name();
        assert_eq!(name("image/png", Some("shot.exe")), "17.png");
        assert_eq!(name("image/jpeg", None), "17.jpg");
        assert_eq!(name("application/pdf", Some("Invoice.PDF")), "17.pdf");
        assert_eq!(name(UNKNOWN_TYPE, Some("build.log")), "17.log");
        assert_eq!(name(UNKNOWN_TYPE, Some("run.sh")), "17.bin");
        // Its bytes were no image, whatever the name says.
        assert_eq!(name(UNKNOWN_TYPE, Some("broken.png")), "17.bin");
        assert_eq!(name(UNKNOWN_TYPE, Some("README")), "17.bin");
        assert_eq!(name(UNKNOWN_TYPE, None), "17.bin");
        assert_eq!(attachment("image/png", None).label(), "17.png");
        assert_eq!(attachment("text/plain", Some("a.txt")).label(), "a.txt");
    }

    #[test]
    fn a_name_is_cleaned() {
        assert_eq!(clean_name("/home/me/out.log").as_deref(), Some("out.log"));
        assert_eq!(clean_name("C:\\Temp\\out.log").as_deref(), Some("out.log"));
        assert_eq!(
            clean_name("a\nb\x1b[31m.txt").as_deref(),
            Some("ab[31m.txt")
        );
        assert_eq!(clean_name("  "), None);
        assert_eq!(clean_name("dir/"), None);
        assert_eq!(clean_name(".."), None);
        let long = format!("{}.pdf", "x".repeat(300));
        let cleaned = clean_name(&long).unwrap();
        assert_eq!(cleaned.chars().count(), NAME_LIMIT);
        assert!(cleaned.ends_with(".pdf"));
    }

    #[test]
    fn a_given_type_never_passes_for_an_image() {
        assert_eq!(file_type(Some("Text/Plain; charset=utf-8")), "text/plain");
        assert_eq!(file_type(Some("image/svg+xml")), "image/svg+xml");
        assert_eq!(file_type(Some("image/png")), UNKNOWN_TYPE);
        assert_eq!(file_type(Some("a b")), UNKNOWN_TYPE);
        assert_eq!(file_type(None), UNKNOWN_TYPE);
    }
}

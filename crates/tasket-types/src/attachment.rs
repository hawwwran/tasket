//! What an attachment's record says about its file: whether it is an image, what it is
//! called, and where its file lies in the data dir's `attachments` folder. The server
//! writes that file and agents open it, so both name it from here.

use std::path::{Path, PathBuf};

use crate::{Attachment, AttachmentId, ImageType, MAX_IMAGE, MAX_PICTURE_PIXELS, MAX_SIDE, TaskId};

/// The type stored for a file whose sender gave none.
pub const UNKNOWN_TYPE: &str = "application/octet-stream";

/// The folder, inside `attachments`, of the uploads no task has taken yet.
pub const NEW_UPLOADS: &str = "new";

const NAME_LIMIT: usize = 120;
/// A file's name has at most 255 bytes on the usual filesystems, and the id and an
/// image's extension go around this.
const NAME_BYTES: usize = 200;
/// What is kept of the end of a name that is cut, where its extension is.
const NAME_END: usize = 20;

const IMAGES: [ImageType; 3] = [ImageType::Png, ImageType::Jpeg, ImageType::Webp];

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

    /// Where its file lies in the attachments folder `dir`: in its task's folder, as
    /// `14/17-build.log`, and in `new/` until a task or a comment takes it. The task's
    /// number names the folder, as a title changes and a number does not.
    pub fn path_in(&self, dir: &Path) -> PathBuf {
        match self.task {
            Some(task) => task_folder(dir, task).join(self.file_name()),
            None => self.waiting_path_in(dir),
        }
    }

    /// Where its file waited until a task took it. A file whose move to the task's folder
    /// failed is still there.
    pub fn waiting_path_in(&self, dir: &Path) -> PathBuf {
        dir.join(NEW_UPLOADS).join(self.file_name())
    }

    /// The name of its file: its own name after its id, as `17-build.log`, so that it opens
    /// with the right app, two of one name lie side by side, and none is a hidden file.
    /// Without a name it is `17.png`, or `17.bin` when it is no image. Only a file whose
    /// bytes are an image ends in an image's extension.
    pub fn file_name(&self) -> String {
        let image = self.image();
        let Some(name) = self.name.as_deref().and_then(file_safe) else {
            let extension = image.map_or("bin", ImageType::extension);
            return format!("{}.{extension}", self.id);
        };
        match image {
            // Image viewers and agents' file tools go by the extension.
            Some(image) if !names(&name, image) => {
                format!("{}-{name}.{}", self.id, image.extension())
            }
            // A broken image, or another file named as one: an agent's file tool would
            // send it to the model as an image.
            None if IMAGES.iter().any(|image| names(&name, *image)) => {
                format!("{}-{name}.bin", self.id)
            }
            _ => format!("{}-{name}", self.id),
        }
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
    Some(shortened(&name))
}

/// The folder of a task's files, its comments' included, in the attachments folder `dir`.
/// It is made when the first of them moves there.
pub fn task_folder(dir: &Path, task: TaskId) -> PathBuf {
    dir.join(task.to_string())
}

/// The attachment a file in the attachments folder is named for, by `Attachment::file_name`.
pub fn file_id(file_name: &str) -> Option<AttachmentId> {
    let digits = file_name.find(|c: char| !c.is_ascii_digit())?;
    match &file_name[digits..] {
        rest if rest.starts_with(['-', '.']) => file_name[..digits].parse().ok(),
        _ => None,
    }
}

/// A record's name as part of a file's name, on any system: without the characters
/// Windows keeps for itself, and without the dots and spaces it drops from a name's end.
/// Without line breaks of any kind too, as agents are shown the path on one line.
/// `clean_name` saw to the rest when the name was taken; this holds for any record all the
/// same, as a path is built from it.
fn file_safe(name: &str) -> Option<String> {
    let safe: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            '\u{2028}' | '\u{2029}' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let safe = shortened(safe.trim().trim_end_matches(['.', ' ']));
    (!safe.is_empty()).then_some(safe)
}

/// Whether the name has the extension of the image its bytes are.
fn names(name: &str, image: ImageType) -> bool {
    let extension = name
        .rsplit_once('.')
        .map(|(_, end)| end.to_ascii_lowercase());
    match (image, extension.as_deref()) {
        (ImageType::Jpeg, Some("jpg" | "jpeg")) => true,
        (_, Some(extension)) => extension == image.extension(),
        (_, None) => false,
    }
}

/// A name within `NAME_LIMIT` characters and `NAME_BYTES` bytes. The end holds the
/// extension, so the middle goes.
fn shortened(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= NAME_LIMIT && name.len() <= NAME_BYTES {
        return name.to_owned();
    }
    let tail: String = chars[chars.len() - NAME_END..].iter().collect();
    let kept = chars.len().min(NAME_LIMIT) - NAME_END - 1;
    let mut head: String = chars[..kept].iter().collect();
    while head.len() + 1 + tail.len() > NAME_BYTES {
        head.pop();
    }
    format!("{head}~{tail}")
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
    fn a_stored_file_keeps_its_name_after_its_id() {
        let name = |mime, name| attachment(mime, name).file_name();
        assert_eq!(name(UNKNOWN_TYPE, Some("build.log")), "17-build.log");
        assert_eq!(name(UNKNOWN_TYPE, Some("run.sh")), "17-run.sh");
        assert_eq!(name(UNKNOWN_TYPE, Some("README")), "17-README");
        // Not a hidden file where it lies.
        assert_eq!(name(UNKNOWN_TYPE, Some(".env")), "17-.env");
        assert_eq!(name(UNKNOWN_TYPE, None), "17.bin");
        assert_eq!(name("image/jpeg", None), "17.jpg");
        assert_eq!(name("image/png", Some("shot.PNG")), "17-shot.PNG");
        assert_eq!(name("image/jpeg", Some("photo.jpeg")), "17-photo.jpeg");
        // Its bytes were no image, whatever the name says.
        assert_eq!(name(UNKNOWN_TYPE, Some("broken.png")), "17-broken.png.bin");
        assert_eq!(
            name("image/svg+xml", Some("photo.JPEG")),
            "17-photo.JPEG.bin"
        );
        assert_eq!(name("image/svg+xml", Some("logo.svg")), "17-logo.svg");
        // An image opens by its extension, so it has the one of its bytes.
        assert_eq!(name("image/png", Some("shot.exe")), "17-shot.exe.png");
        assert_eq!(name("image/webp", Some("Screenshot")), "17-Screenshot.webp");
        // A record is not trusted to hold a clean name: the path is built from it.
        assert_eq!(name(UNKNOWN_TYPE, Some("../a\\b\n.txt")), "17-.._a_b_.txt");
        assert_eq!(name(UNKNOWN_TYPE, Some("  ")), "17.bin");
        // What Windows would refuse, or take for a stream or another name.
        assert_eq!(name(UNKNOWN_TYPE, Some("what?.txt")), "17-what_.txt");
        assert_eq!(name(UNKNOWN_TYPE, Some("a:b <1>.")), "17-a_b _1_");
        assert_eq!(name(UNKNOWN_TYPE, Some("a\u{2028}b.txt")), "17-a_b.txt");
        let wide = name(
            UNKNOWN_TYPE,
            Some(&format!("{}.pdf", "\u{1F600}".repeat(100))),
        );
        assert!(wide.len() <= 255 && wide.ends_with(".pdf"), "{wide}");

        assert_eq!(attachment("image/png", None).label(), "17.png");
        assert_eq!(attachment("text/plain", Some("a.txt")).label(), "a.txt");
    }

    #[test]
    fn a_file_lies_in_its_tasks_folder() {
        let dir = Path::new("/data/attachments");
        let mut log = attachment("text/plain", Some("build.log"));
        assert_eq!(
            log.path_in(dir),
            Path::new("/data/attachments/new/17-build.log")
        );
        log.task = Some(14);
        assert_eq!(
            log.path_in(dir),
            Path::new("/data/attachments/14/17-build.log")
        );
        assert_eq!(
            log.waiting_path_in(dir),
            Path::new("/data/attachments/new/17-build.log")
        );

        assert_eq!(task_folder(dir, 14), Path::new("/data/attachments/14"));

        assert_eq!(file_id("17-build.log"), Some(17));
        assert_eq!(file_id("17.png"), Some(17));
        // The name may start with digits itself.
        assert_eq!(file_id("17-2026-12-09.log"), Some(17));
        for other in ["17", "new", ".17.partial", "17build.log", "-17.png", ""] {
            assert_eq!(file_id(other), None, "{other}");
        }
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
        // Short in characters, long in bytes.
        let wide = format!("{}.pdf", "\u{1F600}".repeat(60));
        let cleaned = clean_name(&wide).unwrap();
        assert!(cleaned.len() <= NAME_BYTES && cleaned.ends_with(".pdf"));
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

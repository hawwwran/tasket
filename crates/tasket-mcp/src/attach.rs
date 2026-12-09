//! The files an agent attaches to a comment by path (plan, Phase 7b). The bridge reads
//! them where the agent runs, so what it reads is checked first: a page the agent read may
//! try to talk it into attaching the user's keys. Hidden files and folders are refused for
//! that. It is no wall: a secret in a plain folder goes through, though only to the user's
//! own server.

use std::fs;
use std::path::{Component, Path, PathBuf};

use tasket_types::{ImageHeader, MAX_FILE, MAX_IMAGE, MAX_SIDE, MAX_TASK_ATTACHMENTS};

/// A file read for upload.
#[derive(Debug)]
pub(crate) struct Picked {
    /// What the agent called it, for showing.
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Reads every path, or says what is wrong with the first that will not do: nothing is
/// uploaded before all of them passed. `cwd` is the session's working directory and
/// `attachments` Tasket's own folder of them: hidden folders are allowed inside the first,
/// where screenshot tools write (`.playwright-mcp/`), and on the way to the second.
pub(crate) fn read(
    paths: &[String],
    cwd: Option<&Path>,
    attachments: &Path,
) -> Result<Vec<Picked>, String> {
    let mut picked = Vec::new();
    let mut bytes = 0;
    for path in paths {
        let file = read_one(path, cwd, attachments).map_err(|why| format!("{path}: {why}"))?;
        // More than a task holds is refused here, before more is read and any is uploaded.
        bytes += file.bytes.len();
        if bytes > MAX_TASK_ATTACHMENTS {
            return Err(format!(
                "{path}: with it the attachments are over the {} MiB a task holds",
                MAX_TASK_ATTACHMENTS >> 20
            ));
        }
        picked.push(file);
    }
    Ok(picked)
}

fn read_one(path: &str, cwd: Option<&Path>, attachments: &Path) -> Result<Picked, String> {
    let given = Path::new(path);
    if !given.is_absolute() {
        return Err("give the file's absolute path".into());
    }
    // The check is on where the path leads, links resolved.
    let resolved = given
        .canonicalize()
        .map_err(|err| format!("cannot be read: {err}"))?;
    not_hidden(&resolved, cwd, attachments)?;
    let size = fs::metadata(&resolved)
        .map_err(|err| format!("cannot be read: {err}"))
        .and_then(|meta| match meta.is_file() {
            true => Ok(meta.len()),
            false => Err("is no file".into()),
        })?;
    // Before reading, so a mistaken video is not loaded whole.
    if size > MAX_FILE as u64 {
        return Err(format!(
            "has {:.1} MiB; an attachment has at most {} MiB",
            size as f64 / f64::from(1 << 20),
            MAX_FILE >> 20
        ));
    }
    let bytes = fs::read(&resolved).map_err(|err| format!("cannot be read: {err}"))?;
    if let Some(image) = ImageHeader::read(&bytes) {
        if image.width > MAX_SIDE || image.height > MAX_SIDE {
            return Err(format!(
                "is {} by {} px; an attached image has at most {MAX_SIDE} px on a side, so \
                 scale it down first",
                image.width, image.height
            ));
        }
        if bytes.len() > MAX_IMAGE {
            return Err(format!(
                "has {:.1} MiB; an attached image has at most {} MiB",
                bytes.len() as f64 / f64::from(1 << 20),
                MAX_IMAGE >> 20
            ));
        }
    }
    let name = given
        .file_name()
        .unwrap_or(resolved.as_os_str())
        .to_string_lossy()
        .into_owned();
    Ok(Picked { name, bytes })
}

fn not_hidden(resolved: &Path, cwd: Option<&Path>, attachments: &Path) -> Result<(), String> {
    let within = |root: &Path| {
        let root = root.canonicalize().ok()?;
        resolved.strip_prefix(root).ok().map(Path::to_path_buf)
    };
    // A session started in the home directory, or above it, has every dotfolder of the
    // user's inside its working directory: there the working directory excuses nothing.
    let cwd = cwd.filter(|cwd| !holds_home(cwd));
    let (checked, folders_too): (PathBuf, bool) = match cwd.and_then(within) {
        Some(inside) => (inside, false),
        None => (within(attachments).unwrap_or(resolved.to_path_buf()), true),
    };
    let mut names: Vec<_> = checked
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy()),
            _ => None,
        })
        .collect();
    if names.pop().is_some_and(|file| file.starts_with('.')) {
        return Err("is a hidden file, which is not attached".into());
    }
    match names.iter().find(|name| name.starts_with('.')) {
        Some(folder) if folders_too => Err(format!(
            "lies in the hidden folder {folder}, outside your working directory: such a \
             file is not attached"
        )),
        _ => Ok(()),
    }
}

/// The directory is the user's home or one above it, the root included.
fn holds_home(dir: &Path) -> bool {
    let inside = |home: PathBuf| match (home.canonicalize(), dir.canonicalize()) {
        (Ok(home), Ok(dir)) => home.starts_with(dir),
        _ => false,
    };
    std::env::home_dir().is_some_and(inside) || dir.parent().is_none()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// A folder with a working directory, another place and Tasket's attachments in it.
    struct Places {
        root: tempfile::TempDir,
    }

    impl Places {
        fn new() -> Self {
            // Not `tempdir()`: its folder's name starts with a dot.
            let root = tempfile::Builder::new()
                .prefix("tasket-attach")
                .tempdir()
                .unwrap();
            for dir in ["work/.playwright-mcp", "other/.ssh", ".tasket/attachments"] {
                fs::create_dir_all(root.path().join(dir)).unwrap();
            }
            Self { root }
        }

        fn file(&self, path: &str, bytes: &[u8]) -> String {
            let path = self.root.path().join(path);
            fs::write(&path, bytes).unwrap();
            path.display().to_string()
        }

        fn read(&self, path: String) -> Result<Vec<Picked>, String> {
            read(
                &[path],
                Some(&self.root.path().join("work")),
                &self.root.path().join(".tasket/attachments"),
            )
        }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]);
        bytes
    }

    #[test]
    fn a_plain_file_is_read_under_its_name() {
        let places = Places::new();
        let picked = places.read(places.file("other/out.log", b"ok")).unwrap();
        assert_eq!(picked[0].name, "out.log");
        assert_eq!(picked[0].bytes, b"ok");
    }

    #[test]
    fn hidden_files_and_folders_are_refused() {
        let places = Places::new();
        let refused = |path: String| places.read(path).unwrap_err();
        assert!(refused(places.file("other/.ssh/id_ed25519", b"key")).contains("hidden folder"));
        assert!(refused(places.file("other/.env", b"TOKEN=1")).contains("hidden file"));
        // Also inside the working directory, where only hidden folders are excused.
        assert!(refused(places.file("work/.env", b"TOKEN=1")).contains("hidden file"));
        // A link's name hides nothing: the check is on where it leads.
        let key = places.file("other/.ssh/key", b"key");
        let link = places.root.path().join("work/shot.png");
        symlink(key, &link).unwrap();
        let why = refused(link.display().to_string());
        assert!(why.contains("hidden folder .ssh"), "{why}");
    }

    #[test]
    fn hidden_folders_pass_in_the_working_directory_and_to_the_attachments() {
        let places = Places::new();
        let shot = places.file("work/.playwright-mcp/shot.png", &png(800, 600));
        assert_eq!(places.read(shot).unwrap()[0].name, "shot.png");
        let given = places.file(".tasket/attachments/17.pdf", b"%PDF");
        assert_eq!(places.read(given).unwrap()[0].name, "17.pdf");
        // Beside the attachments, the data dir is a hidden folder like any other.
        let token = places.file(".tasket/token", b"secret");
        assert!(places.read(token).unwrap_err().contains("hidden folder"));
    }

    #[test]
    fn what_cannot_be_attached_names_its_path_and_the_limit() {
        let places = Places::new();
        let why = places.read("shot.png".into()).unwrap_err();
        assert_eq!(why, "shot.png: give the file's absolute path");
        let gone = places.root.path().join("other/gone.png");
        let why = places.read(gone.display().to_string()).unwrap_err();
        assert!(why.contains("cannot be read"), "{why}");
        let folder = places.root.path().join("other").display().to_string();
        assert!(places.read(folder).unwrap_err().ends_with("is no file"));
        let wide = places.file("other/wide.png", &png(2880, 1800));
        let why = places.read(wide.clone()).unwrap_err();
        assert!(why.starts_with(&wide), "{why}");
        assert!(
            why.contains("2880 by 1800 px") && why.contains("2000 px"),
            "{why}"
        );
        let heavy = places.file("other/heavy.bin", &vec![0; MAX_FILE + 1]);
        assert!(places.read(heavy).unwrap_err().contains("at most 10 MiB"));
        // Above the home directory, a working directory excuses no hidden folder.
        let home = std::env::home_dir().unwrap();
        if let Some(above) = home.parent() {
            let key = home.join(".ssh/id_ed25519").display().to_string();
            let hidden = not_hidden(Path::new(&key), Some(above), Path::new("/nowhere"));
            assert!(hidden.unwrap_err().contains("hidden folder .ssh"));
        }
        // One bad path fails them all, before anything is uploaded.
        let fine = places.file("other/fine.txt", b"fine");
        let hidden = places.file("other/.env", b"TOKEN=1");
        let read = read(&[fine, hidden], None, Path::new("/nowhere"));
        assert!(read.unwrap_err().contains("hidden file"));
    }
}

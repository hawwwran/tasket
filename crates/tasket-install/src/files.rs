//! File writes that land where the user's links point, and never half done.
//!
//! The two Claude accounts on the user's machine share one `settings.json` through a
//! symlink; replacing the link with a regular file would split them.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Links followed at most, as Linux's `MAXSYMLINKS`.
const MAX_LINKS: usize = 40;

/// The file a write to `path` lands in: `path` with its own symlinks followed, also
/// when the last one dangles (the write then creates the file it points at).
pub(crate) fn resolve_links(path: &Path) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..MAX_LINKS {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(&current)?;
                current = match current.parent() {
                    Some(dir) => dir.join(target),
                    None => target,
                };
            }
            Ok(_) => return Ok(current),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(current),
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::other(format!(
        "{}: too many levels of symbolic links",
        path.display()
    )))
}

/// A key equal for two paths that reach the same file, also one not created yet.
pub(crate) fn identity(path: &Path) -> PathBuf {
    if let Ok(real) = fs::canonicalize(path) {
        return real;
    }
    let target = resolve_links(path).unwrap_or_else(|_| path.to_path_buf());
    match (target.parent(), target.file_name()) {
        (Some(dir), Some(name)) => {
            fs::canonicalize(dir).map_or(target.clone(), |dir| dir.join(name))
        }
        _ => target,
    }
}

/// `path` with its symlinks followed as far as it exists; what is not created yet keeps
/// its names.
pub(crate) fn real(path: &Path) -> PathBuf {
    let mut later = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = fs::canonicalize(at) {
            return later.iter().rev().fold(real, |path, name| path.join(name));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                later.push(name);
                at = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Replaces the file `path` leads to with `contents`: through symlinks, by a rename
/// from a temp file in the target's own dir, keeping the target's permissions.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    let target = resolve_links(path)?;
    let dir = target
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let permissions = match fs::metadata(&target) {
        Ok(meta) => Some(meta.permissions()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    let (temp_path, mut temp) = create_temp(dir, &target)?;
    let written = (|| {
        // Before the contents, so a private file is never readable by others.
        if let Some(permissions) = permissions {
            temp.set_permissions(permissions)?;
        }
        temp.write_all(contents)?;
        temp.sync_all()?;
        drop(temp);
        fs::rename(&temp_path, &target)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    written
}

fn create_temp(dir: &Path, target: &Path) -> io::Result<(PathBuf, fs::File)> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let name = target
        .file_name()
        .map_or_else(|| "file".into(), |name| name.to_string_lossy());
    for attempt in 0.. {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp_path = dir.join(format!(".{name}.tasket-{}-{n}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => return Ok((temp_path, file)),
            // Left over by a process that died with this pid; the next number is free.
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists && attempt < 1000 => {}
            Err(err) => return Err(err),
        }
    }
    unreachable!("the attempts end in a return")
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    #[test]
    fn the_real_path_follows_links_also_above_what_is_not_there_yet() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("disk/share")).unwrap();
        symlink(root.join("disk/share"), root.join("share")).unwrap();
        assert_eq!(
            real(&root.join("share/tasket/attachments")),
            root.join("disk/share/tasket/attachments")
        );
        fs::create_dir_all(root.join("disk/share/tasket/attachments")).unwrap();
        assert_eq!(
            real(&root.join("share/tasket/attachments")),
            root.join("disk/share/tasket/attachments")
        );
        assert_eq!(real(Path::new("data/x")), Path::new("data/x"));
    }

    #[test]
    fn writes_through_a_symlink_and_keeps_it() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("a/settings.json");
        fs::create_dir_all(real.parent().unwrap()).unwrap();
        fs::write(&real, "{}").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
        let link = temp.path().join("b/settings.json");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink("../a/settings.json", &link).unwrap();

        write_atomic(&link, b"{\"x\": 1}").unwrap();

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&real).unwrap(), "{\"x\": 1}");
        let mode = fs::metadata(&real).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(identity(&link), identity(&real));
        let leftovers: Vec<_> = fs::read_dir(real.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(leftovers, vec![std::ffi::OsString::from("settings.json")]);
    }

    #[test]
    fn a_dangling_link_creates_its_target() {
        let temp = tempfile::tempdir().unwrap();
        let link = temp.path().join("settings.json");
        symlink("shared/settings.json", &link).unwrap();
        let target = temp.path().join("shared/settings.json");
        assert_eq!(identity(&link), identity(&target));

        write_atomic(&link, b"{}").unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "{}");
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn a_link_loop_is_an_error() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a");
        let b = temp.path().join("b");
        symlink(&b, &a).unwrap();
        symlink(&a, &b).unwrap();
        assert!(write_atomic(&a, b"{}").is_err());
    }
}

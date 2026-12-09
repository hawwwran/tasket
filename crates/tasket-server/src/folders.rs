//! Where the attachments' files lie in the data dir: `attachments/<task>/<id>-<name>`, and
//! `attachments/new/` for an upload until a task or a comment takes it.
//! `Attachment::path_in` names the place from the record; this module keeps the files there.

use std::fmt::Display;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use tasket_types::{Attachment, AttachmentId, NEW_UPLOADS, TaskId, file_id, task_folder};

use crate::files::write_private;

/// Writes the file of an attachment just recorded, readable by the user only. It
/// appears whole or not at all, as `GET /attachments/{id}` may already ask for it.
pub(crate) fn write(dir: &Path, of: &Attachment, bytes: &[u8]) -> io::Result<()> {
    let path = of.path_in(dir);
    private_folder(&path)?;
    let partial = partial(&path, of);
    let written = write_private(&partial, bytes).and_then(|()| fs::rename(&partial, &path));
    if written.is_err() {
        let _ = fs::remove_file(&partial);
    }
    written
}

pub(crate) fn read(dir: &Path, of: &Attachment) -> io::Result<Vec<u8>> {
    match fs::read(of.path_in(dir)) {
        // Its move to the task's folder failed, or is still to come.
        Err(err) if err.kind() == ErrorKind::NotFound && of.task.is_some() => {
            fs::read(of.waiting_path_in(dir))
        }
        read => read,
    }
}

/// Removes the files of attachments the store dropped.
pub(crate) fn remove(dir: &Path, dropped: &[Attachment]) {
    for attachment in dropped {
        let path = attachment.path_in(dir);
        // A partial file is left when the server died while writing it.
        for path in [partial(&path, attachment), path] {
            remove_file(&path);
        }
    }
}

/// Removes the folder of a deleted task, and the files of its attachments that still
/// waited for their move there.
pub(crate) fn remove_task(dir: &Path, task: TaskId, had: &[Attachment]) {
    let folder = task_folder(dir, task);
    match fs::remove_dir_all(&folder) {
        Err(err) if err.kind() != ErrorKind::NotFound => {
            tracing::warn!("removing {}: {err}", folder.display());
        }
        _ => {}
    }
    for attachment in had {
        remove_file(&attachment.waiting_path_in(dir));
    }
}

/// Removes the folders of tasks that are no more: one that could not be removed when its
/// task was deleted. A folder `exists` fails for is left as it is.
pub(crate) fn remove_orphans<E: Display>(
    dir: &Path,
    mut exists: impl FnMut(TaskId) -> Result<bool, E>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        // Only a folder named as Tasket names a task's: `14`, not `014` or `new`.
        let task = name.to_str().and_then(|name| {
            let task: TaskId = name.parse().ok()?;
            (task > 0 && task.to_string() == name).then_some(task)
        });
        let Some(task) = task else {
            continue;
        };
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        match exists(task) {
            Ok(true) => {}
            Ok(false) => remove_task(dir, task, &[]),
            Err(err) => tracing::warn!("looking up task #{task} for its folder: {err}"),
        }
    }
}

/// Moves the files of attachments a task or a comment just took out of `new/`. A file that
/// will not move is still read where it waits (`read`), and `tidy` tries again.
pub(crate) fn settle(dir: &Path, taken: &[Attachment]) {
    for attachment in taken {
        let from = attachment.waiting_path_in(dir);
        match move_file(&from, &attachment.path_in(dir)) {
            // Taken by a guess of its id while its upload still runs: `tidy` moves it.
            Err(err) if err.kind() != ErrorKind::NotFound => {
                tracing::warn!("moving {}: {err}", from.display());
            }
            _ => {}
        }
    }
}

/// Puts the files that lie elsewhere where their records say: the files in `new/` that a
/// task has taken since, and with `flat_too`, as at the server's start, the files of the
/// layout before folders (`attachments/17.png`). A file whose record is gone is removed.
/// `record` answers None when there is no such attachment; a file it fails for is left as
/// it is.
pub(crate) fn tidy<E: Display>(
    dir: &Path,
    flat_too: bool,
    mut record: impl FnMut(AttachmentId) -> Result<Option<Attachment>, E>,
) {
    let flat = flat_too.then(|| (dir.to_owned(), true));
    for (folder, flat) in flat.into_iter().chain([(dir.join(NEW_UPLOADS), false)]) {
        for (path, name) in files_in(&folder) {
            let Some(id) = file_id(&name) else {
                continue;
            };
            // Only what the flat layout named, `17.png`: nothing else beside the folders
            // is taken for a file of Tasket's.
            if flat && !flat_name(&name, id) {
                continue;
            }
            // The flat layout wrote `17.partial` first, and kept no file of that extension.
            if flat && name.ends_with(".partial") {
                remove_file(&path);
                continue;
            }
            let of = match record(id) {
                Ok(Some(of)) => of,
                Ok(None) => {
                    remove_file(&path);
                    continue;
                }
                Err(err) => {
                    tracing::warn!("looking up the attachment of {}: {err}", path.display());
                    continue;
                }
            };
            let to = of.path_in(dir);
            // Ids are given again after the newest record is dropped, so a file in `new/`
            // under another name is not this record's: it must not be moved over its file,
            // and it goes once that file is in its place.
            if !flat && name != of.file_name() {
                if to.exists() {
                    remove_file(&path);
                }
                continue;
            }
            if to == path {
                continue;
            }
            if to.exists() || (flat && of.waiting_path_in(dir).exists()) {
                // The flat layout's leftover of an id given again: the record's own file
                // is in its place, or waits for its move.
                remove_file(&path);
            } else if let Err(err) = move_file(&path, &to) {
                tracing::warn!("moving {}: {err}", path.display());
            }
        }
    }
}

/// The files of a folder with their names, the folders in it left out. A folder that is
/// not there has none.
fn files_in(folder: &Path) -> Vec<(PathBuf, String)> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(err) => {
            if err.kind() != ErrorKind::NotFound {
                tracing::warn!("reading {}: {err}", folder.display());
            }
            return Vec::new();
        }
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| Some((entry.path(), entry.file_name().into_string().ok()?)))
        .collect()
}

/// Whether the layout before folders named a file so: the id and one extension.
fn flat_name(name: &str, id: AttachmentId) -> bool {
    name.strip_prefix(&format!("{id}."))
        .is_some_and(|end| !end.is_empty() && end.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// No attachment's file is named so: its name starts with its id.
fn partial(path: &Path, of: &Attachment) -> PathBuf {
    path.with_file_name(format!(".{}.partial", of.id))
}

fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if from == to {
        return Ok(());
    }
    private_folder(to)?;
    fs::rename(from, to)
}

/// Creates the folder of the file at `path`, for the user only.
fn private_folder(path: &Path) -> io::Result<()> {
    let Some(folder) = path.parent() else {
        return Ok(());
    };
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

fn remove_file(path: &Path) {
    match fs::remove_file(path) {
        Err(err) if err.kind() != ErrorKind::NotFound => {
            tracing::warn!("removing {}: {err}", path.display());
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use super::*;

    fn attachment(id: AttachmentId, task: Option<i64>, name: Option<&str>) -> Attachment {
        Attachment {
            id,
            task,
            comment: None,
            name: name.map(str::to_owned),
            mime: "text/plain".into(),
            size: 2,
            width: None,
            height: None,
            created_at: 0,
        }
    }

    /// The files under `dir`, as paths from it.
    fn found(dir: &Path) -> Vec<String> {
        let mut found = Vec::new();
        let mut folders = vec![dir.to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).unwrap().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    folders.push(entry.path());
                } else {
                    let path = entry.path();
                    let inside = path.strip_prefix(dir).unwrap();
                    found.push(inside.to_string_lossy().into_owned());
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn an_upload_waits_in_new_and_moves_to_its_task() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let mut log = attachment(17, None, Some("build.log"));
        write(dir, &log, b"ok").unwrap();
        assert_eq!(found(dir), ["new/17-build.log"]);
        assert_eq!(read(dir, &log).unwrap(), b"ok");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &str| fs::metadata(dir.join(path)).unwrap().permissions().mode();
            assert_eq!(mode("new") & 0o777, 0o700);
            assert_eq!(mode("new/17-build.log") & 0o777, 0o600);
        }

        log.task = Some(14);
        // Until it moved, it is read where it waits.
        assert_eq!(read(dir, &log).unwrap(), b"ok");
        settle(dir, std::slice::from_ref(&log));
        assert_eq!(found(dir), ["14/17-build.log"]);
        assert_eq!(read(dir, &log).unwrap(), b"ok");
        // Again changes nothing, and neither does one whose file never came.
        settle(dir, &[log.clone(), attachment(18, Some(14), None)]);
        assert_eq!(found(dir), ["14/17-build.log"]);

        let dropped = attachment(19, None, None);
        write(dir, &dropped, b"no").unwrap();
        fs::write(dir.join("new/.19.partial"), "n").unwrap();
        remove(dir, &[dropped]);
        assert_eq!(found(dir), ["14/17-build.log"]);

        // A deleted task's folder goes whole, and so does a file of it that never moved.
        let waiting = attachment(20, None, Some("late.txt"));
        write(dir, &waiting, b"late").unwrap();
        let other = attachment(21, None, None);
        write(dir, &other, b"another task's").unwrap();
        fs::write(dir.join("14/left-by-the-user.txt"), "x").unwrap();
        let had = [
            log,
            Attachment {
                task: Some(14),
                ..waiting
            },
        ];
        remove_task(dir, 14, &had);
        assert_eq!(found(dir), ["new/21.bin"]);
        assert!(!dir.join("14").exists());
        // Nothing to remove is no error.
        remove_task(dir, 15, &[]);

        // A folder left when its task went is removed later; nothing else is touched.
        for kept in ["16", "new", "016", "notes", "0", "-3"] {
            fs::create_dir_all(dir.join(kept)).unwrap();
        }
        fs::create_dir_all(dir.join("17/deeper")).unwrap();
        fs::write(dir.join("17/deeper/left.txt"), "x").unwrap();
        fs::write(dir.join("18"), "a file, not a folder").unwrap();
        remove_orphans(dir, |task| Ok::<_, String>(task == 16));
        let mut left: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["-3", "0", "016", "16", "18", "new", "notes"]);
    }

    #[test]
    fn tidying_puts_files_where_their_records_say() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        fs::create_dir_all(dir.join("new")).unwrap();
        fs::create_dir_all(dir.join("14")).unwrap();
        let records = [
            attachment(1, Some(14), None),
            attachment(2, Some(15), Some("build.log")),
            attachment(3, None, Some("spec.pdf")),
            attachment(5, Some(14), Some("notes.md")),
            attachment(6, None, Some("later.txt")),
            attachment(7, Some(14), Some("mine.txt")),
            attachment(8, Some(14), None),
            attachment(9, None, None),
            attachment(11, Some(14), Some("kept.txt")),
            attachment(12, Some(16), None),
        ];
        for (file, holds) in [
            // The flat layout: a task's, a comment's with a name, one nothing took yet,
            // one whose record is gone, and a write the server died in.
            ("1.bin", "one"),
            ("2.log", "two"),
            ("3.pdf", "three"),
            ("4.png", "four"),
            ("9.partial", "ni"),
            // Taken while it lay in `new/`, still waiting, and without a record.
            ("new/5-notes.md", "five"),
            ("new/6-later.txt", "six"),
            ("new/10-gone.txt", "ten"),
            // Another record's name under an id given again: it goes when that record's
            // file is in its place, and stays out of the way of one still to come.
            ("new/7-older.txt", "old seven"),
            ("new/11-older.txt", "old eleven"),
            // A write that runs.
            ("new/.6.partial", "s"),
            // The flat layout's leftover of an id whose file waits for its move.
            ("12.bin", "old twelve"),
            ("new/12.bin", "twelve"),
            // The flat layout's leftover of an id whose file is in place.
            ("8.bin", "old eight"),
            ("14/8.bin", "eight"),
            ("14/7-mine.txt", "seven"),
            // Not named as the flat layout named a file.
            ("notes.md", "the user's"),
            ("2026-12-09-notes.md", "the user's"),
            ("4.tar.gz", "the user's"),
        ] {
            fs::write(dir.join(file), holds).unwrap();
        }
        let mut failing = 0;
        let lookup = |id: AttachmentId| match id {
            // The store fails once: that file is left for the next time.
            3 if failing == 0 => {
                failing += 1;
                Err("locked")
            }
            id => Ok(records.iter().find(|record| record.id == id).cloned()),
        };
        tidy(dir, true, lookup);
        assert_eq!(
            found(dir),
            [
                "14/1.bin",
                "14/5-notes.md",
                "14/7-mine.txt",
                "14/8.bin",
                "15/2-build.log",
                "16/12.bin",
                "2026-12-09-notes.md",
                "3.pdf",
                "4.tar.gz",
                "new/.6.partial",
                "new/11-older.txt",
                "new/6-later.txt",
                "notes.md",
            ]
        );
        assert_eq!(fs::read(dir.join("16/12.bin")).unwrap(), b"twelve");
        assert_eq!(fs::read(dir.join("14/8.bin")).unwrap(), b"eight");
        assert_eq!(fs::read(dir.join("15/2-build.log")).unwrap(), b"two");

        let all = |id| Ok::<_, Infallible>(records.iter().find(|record| record.id == id).cloned());
        // The hourly run leaves what lies beside the folders alone.
        tidy(dir, false, all);
        assert!(dir.join("3.pdf").exists());
        tidy(dir, true, all);
        assert!(found(dir).contains(&"new/3-spec.pdf".to_owned()));
        assert!(!dir.join("3.pdf").exists());
        // No attachments folder yet is nothing to tidy.
        tidy(&dir.join("none"), true, all);
    }
}

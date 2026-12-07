//! The server's files in the data dir: lock, token and discovery file.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tasket_types::paths::DataDir;
use tasket_types::{Attachment, ServerInfo};

use crate::{ServeError, io_error, secret};

/// Held until the returned file is dropped; the OS lets it go if the server dies.
pub(crate) fn lock(data: &DataDir) -> Result<File, ServeError> {
    let path = data.lock();
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(io_error(format!("opening {}", path.display())))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(ServeError::AlreadyRunning(
            data.path().display().to_string(),
        )),
        Err(TryLockError::Error(err)) => Err(io_error(format!("locking {}", path.display()))(err)),
    }
}

pub(crate) fn load_or_create_token(data: &DataDir) -> Result<String, ServeError> {
    let path = data.token();
    match fs::read_to_string(&path) {
        Ok(token) if !token.trim().is_empty() => return Ok(token.trim().to_owned()),
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(io_error(format!("reading {}", path.display()))(err)),
    }
    let token = secret::new_token().map_err(|err| ServeError::Io {
        what: "generating the token".into(),
        source: io::Error::other(err.to_string()),
    })?;
    write_private(&path, token.as_bytes())
        .map_err(io_error(format!("writing {}", path.display())))?;
    Ok(token)
}

pub(crate) fn write_server_info(data: &DataDir, info: &ServerInfo) -> Result<(), ServeError> {
    let path = data.server_info();
    let json = serde_json::to_vec_pretty(info).expect("ServerInfo serializes");
    // Written aside and renamed, so a client never reads half a file.
    let partial = path.with_extension("json.partial");
    fs::write(&partial, json)
        .and_then(|()| fs::rename(&partial, &path))
        .map_err(io_error(format!("writing {}", path.display())))
}

/// Leaves the file alone when another server has written its own since.
pub(crate) fn remove_server_info(data: &DataDir, info: &ServerInfo) {
    let path = data.server_info();
    let ours = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ServerInfo>(&bytes).ok())
        .is_some_and(|found| found.pid == info.pid);
    if ours {
        let _ = fs::remove_file(path);
    }
}

/// Makes the database readable by the user only before SQLite opens it: it holds the
/// paired extensions' tokens, and the tasks. SQLite gives the `-wal` and `-shm` files
/// it creates the database's mode; ones a crash left behind keep theirs.
pub(crate) fn private_database(data: &DataDir) -> Result<(), ServeError> {
    let path = data.database();
    let what = format!("making {} private", path.display());
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        options.open(&path).map_err(io_error(what))?;
        let mut files = vec![path.clone()];
        for suffix in ["-wal", "-shm"] {
            let mut name = path.clone().into_os_string();
            name.push(suffix);
            files.push(name.into());
        }
        for file in files {
            // Some filesystems have no modes to set; the server still runs there.
            match fs::set_permissions(&file, fs::Permissions::from_mode(0o600)) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => {
                    tracing::warn!("could not make {} private: {err}", file.display());
                }
                _ => {}
            }
        }
    }
    #[cfg(not(unix))]
    options.open(&path).map_err(io_error(what))?;
    Ok(())
}

/// Writes the file of an attachment just recorded, readable by the user only. It
/// appears whole or not at all, as `GET /attachments/{id}` may already ask for it.
pub(crate) fn write_attachment(dir: &Path, of: &Attachment, bytes: &[u8]) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)?;
    let path = attachment_path(dir, of);
    let partial = path.with_extension("partial");
    let written = write_private(&partial, bytes).and_then(|()| fs::rename(&partial, &path));
    if written.is_err() {
        let _ = fs::remove_file(&partial);
    }
    written
}

pub(crate) fn read_attachment(dir: &Path, of: &Attachment) -> io::Result<Vec<u8>> {
    fs::read(attachment_path(dir, of))
}

/// Removes the files of attachments the store dropped.
pub(crate) fn remove_attachments(dir: &Path, dropped: &[Attachment]) {
    for attachment in dropped {
        let path = attachment_path(dir, attachment);
        // A partial file is left when the server died while writing it.
        for path in [path.with_extension("partial"), path] {
            match fs::remove_file(&path) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => {
                    tracing::warn!("removing {}: {err}", path.display());
                }
                _ => {}
            }
        }
    }
}

fn attachment_path(dir: &Path, of: &Attachment) -> PathBuf {
    dir.join(format!("{}.{}", of.id, of.mime.extension()))
}

/// Creates the file readable by the user only, replacing any file there.
fn write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    let _ = fs::remove_file(path);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents)?;
    file.sync_all()
}

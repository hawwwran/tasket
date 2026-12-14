//! The server's files in the data dir (lock, token and discovery file), and its entry in
//! the servers folder.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::Path;

use tasket_types::paths::{DataDir, ServersFolder};
use tasket_types::{ServerEntry, ServerInfo};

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
    let partial = data.server_info_partial();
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

/// Lists the server in the servers folder, for apps with the tasket-probe crate. The server
/// runs without it: every other client finds it through the data dir.
pub(crate) fn list(entry: &ServerEntry) -> Option<ServersFolder> {
    let Some(folder) = ServersFolder::locate() else {
        tracing::warn!(
            "XDG_RUNTIME_DIR is not set: apps with tasket-probe cannot find this server"
        );
        return None;
    };
    match write_entry(&folder, entry) {
        Ok(()) => Some(folder),
        Err(err) => {
            tracing::warn!(
                "could not list the server in {}: {err}",
                folder.path().display()
            );
            None
        }
    }
}

fn write_entry(folder: &ServersFolder, entry: &ServerEntry) -> io::Result<()> {
    folder.create()?;
    let json = serde_json::to_vec_pretty(entry).map_err(io::Error::other)?;
    let partial = folder.entry_partial(entry.port);
    fs::write(&partial, json)?;
    fs::rename(&partial, folder.entry(entry.port))
}

/// Leaves the entry alone when another server has taken the port since.
pub(crate) fn unlist(folder: &ServersFolder, entry: &ServerEntry) {
    let path = folder.entry(entry.port);
    let ours = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ServerEntry>(&bytes).ok())
        .is_some_and(|found| found.pid == entry.pid);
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
        for file in std::iter::once(path.clone()).chain(data.database_sidecars()) {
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

/// Creates the file readable by the user only, replacing any file there.
pub(crate) fn write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pid: u32) -> ServerEntry {
        ServerEntry {
            data_dir: "/data".into(),
            port: 7790,
            pid,
            version: "0.5.0".into(),
            probe: tasket_types::PROBE_CALLS,
        }
    }

    #[test]
    fn a_server_lists_itself_and_unlists_only_its_own_entry() {
        let dir = tempfile::tempdir().unwrap();
        let folder = ServersFolder::at(dir.path().join("tasket"));
        write_entry(&folder, &entry(1)).unwrap();
        let path = folder.entry(7790);
        let written: ServerEntry = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(written, entry(1));
        assert!(!folder.entry_partial(7790).exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(folder.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }

        // The port went to another server, which wrote its own entry.
        write_entry(&folder, &entry(2)).unwrap();
        unlist(&folder, &entry(1));
        assert!(path.exists());
        unlist(&folder, &entry(2));
        assert!(!path.exists());
    }
}

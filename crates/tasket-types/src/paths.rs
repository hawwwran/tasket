//! The data dir and the files in it (plan section 4).

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// Overrides the data dir: for tests, and for running a second, separate Tasket.
pub const DATA_DIR_ENV: &str = "TASKET_DATA_DIR";

/// Whether this runs inside a Flatpak sandbox, where Flatpak sets `FLATPAK_ID`.
pub fn in_flatpak() -> bool {
    std::env::var_os("FLATPAK_ID").is_some_and(|id| !id.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DataDir(PathBuf);

impl DataDir {
    /// `$TASKET_DATA_DIR`, or the OS's per-user data dir for `com.hawwwran.tasket`. Inside
    /// the Flatpak that is the host's dir, not the sandbox's own: the server, the token and
    /// the host's `tasket` are there (plan, Phase 3b).
    pub fn locate() -> Option<Self> {
        if let Some(dir) = Self::chosen() {
            return Some(Self(dir.into()));
        }
        if in_flatpak() {
            return Self::on_host(|name| std::env::var_os(name).filter(|value| !value.is_empty()));
        }
        let dirs = directories::ProjectDirs::from("com", "hawwwran", "tasket")?;
        Some(Self(dirs.data_dir().to_owned()))
    }

    /// The host's dir from inside a Flatpak sandbox, whose own `XDG_DATA_HOME` points into
    /// `~/.var/app`. Flatpak passes the host's on as `HOST_XDG_DATA_HOME` when the host
    /// sets one; the name in it is the one `ProjectDirs` gives on Linux.
    fn on_host(var: impl Fn(&str) -> Option<OsString>) -> Option<Self> {
        let data_home = var("HOST_XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| Some(PathBuf::from(var("HOME")?).join(".local/share")))?;
        Some(Self(data_home.join("tasket")))
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Creates the dir, readable by the user only, as it holds the token and every task
    /// the user wrote. An existing dir keeps its permissions: it may be one the user
    /// chose with `TASKET_DATA_DIR`.
    pub fn create(&self) -> io::Result<()> {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&self.0)
    }

    /// Narrows an existing dir to the user alone, as [`create`](Self::create) makes a new
    /// one. For the Flatpak, whose `--filesystem=xdg-data/tasket:create` makes the dir
    /// before the app runs, readable by everyone like any other dir it makes.
    pub fn make_private(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&self.0)?.permissions().mode();
            if mode & 0o077 != 0 {
                std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        Ok(())
    }

    /// Whether `TASKET_DATA_DIR` names the data dir, as in [`locate`](Self::locate).
    pub fn chosen_by_user() -> bool {
        Self::chosen().is_some()
    }

    fn chosen() -> Option<OsString> {
        std::env::var_os(DATA_DIR_ENV).filter(|dir| !dir.is_empty())
    }

    pub fn database(&self) -> PathBuf {
        self.0.join("tasket.db")
    }

    /// The API token; only the user may read it.
    pub fn token(&self) -> PathBuf {
        self.0.join("token")
    }

    /// `ServerInfo` of the running server.
    pub fn server_info(&self) -> PathBuf {
        self.0.join("server.json")
    }

    /// Held by the running server, so only one runs per data dir.
    pub fn lock(&self) -> PathBuf {
        self.0.join("server.lock")
    }

    /// Held by the running desktop app, so a second start only brings its window
    /// forward.
    pub fn app_lock(&self) -> PathBuf {
        self.0.join("app.lock")
    }

    /// Output of a server that a client started.
    pub fn log(&self) -> PathBuf {
        self.0.join("server.log")
    }

    /// The attachments' files, named by id.
    pub fn attachments(&self) -> PathBuf {
        self.0.join("attachments")
    }

    /// The `tasket` the Flatpak puts on the host, for Claude Code and the service to run.
    pub fn host_tasket(&self) -> PathBuf {
        self.0
            .join("bin")
            .join(format!("tasket{}", std::env::consts::EXE_SUFFIX))
    }
}

/// The binary `name` next to `beside` (another of Tasket's binaries), else the first on
/// `PATH`. Tasket's binaries are installed side by side.
pub fn sibling_or_on_path(beside: &Path, name: &str) -> Option<PathBuf> {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    beside
        .parent()
        .map(|dir| dir.join(&name))
        .filter(|path| path.is_file())
        .or_else(|| {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .map(|dir| dir.join(&name))
                .find(|path| path.is_file())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let vars: Vec<(String, OsString)> = vars
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).into()))
            .collect();
        move |name| {
            vars.iter()
                .find(|(set, _)| set == name)
                .map(|(_, value)| value.clone())
        }
    }

    #[test]
    fn the_flatpak_uses_the_hosts_data_dir() {
        let custom = env(&[("HOME", "/home/u"), ("HOST_XDG_DATA_HOME", "/data/u")]);
        assert_eq!(
            DataDir::on_host(custom),
            Some(DataDir::at("/data/u/tasket"))
        );
        let default = env(&[("HOME", "/home/u")]);
        assert_eq!(
            DataDir::on_host(default),
            Some(DataDir::at("/home/u/.local/share/tasket"))
        );
        // The XDG spec ignores a relative one.
        let relative = env(&[("HOME", "/home/u"), ("HOST_XDG_DATA_HOME", "data")]);
        assert_eq!(
            DataDir::on_host(relative),
            Some(DataDir::at("/home/u/.local/share/tasket"))
        );
        assert_eq!(DataDir::on_host(env(&[])), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_dir_made_by_someone_else_is_narrowed_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let dir = DataDir::at(temp.path().join("tasket"));
        std::fs::create_dir(dir.path()).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();

        dir.make_private().unwrap();

        let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}

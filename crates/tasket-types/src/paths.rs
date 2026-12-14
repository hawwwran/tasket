//! The data dir and the files in it (plan section 4).

use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Overrides the data dir: for tests, and for running a second, separate Tasket.
pub const DATA_DIR_ENV: &str = "TASKET_DATA_DIR";

/// What a new host's tasket is named around the pid of the process that writes it.
const NEW_HOST_TASKET: (&str, &str) = (".tasket.", ".new");

const SQLITE_SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];

/// [`ServersFolder`]'s name in the runtime dir; the tasket-probe crate has it too.
const SERVERS_FOLDER: &str = "tasket";

/// Whether this runs inside a Flatpak sandbox, where Flatpak sets `FLATPAK_ID`.
pub fn in_flatpak() -> bool {
    std::env::var_os("FLATPAK_ID").is_some_and(|id| !id.is_empty())
}

/// The data home the host's user chose with `XDG_DATA_HOME`, from inside a Flatpak
/// sandbox. None when the host passed none on, or a relative one, and outside a sandbox.
pub fn chosen_host_data_home() -> Option<PathBuf> {
    in_flatpak().then(|| chosen_on_host(set_var)).flatten()
}

/// The host's data home, from inside a Flatpak sandbox: the one its user chose, else the
/// default, `~/.local/share`. None outside a sandbox.
pub fn host_data_home() -> Option<PathBuf> {
    in_flatpak().then(|| data_home_on_host(set_var)).flatten()
}

/// An environment variable; an empty one counts as unset.
fn set_var(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

fn data_home_on_host(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    chosen_on_host(&var).or_else(|| Some(PathBuf::from(var("HOME")?).join(".local/share")))
}

/// The sandbox's own `XDG_DATA_HOME` points into `~/.var/app`. Flatpak passes the host's on
/// as `HOST_XDG_DATA_HOME` when the host sets one.
fn chosen_on_host(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    var("HOST_XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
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
            return Self::on_host(set_var);
        }
        let dirs = directories::ProjectDirs::from("com", "hawwwran", "tasket")?;
        Some(Self(dirs.data_dir().to_owned()))
    }

    /// The host's dir from inside a Flatpak sandbox; the name in the host's data home is
    /// the one `ProjectDirs` gives on Linux.
    fn on_host(var: impl Fn(&str) -> Option<OsString>) -> Option<Self> {
        Some(Self(data_home_on_host(var)?.join("tasket")))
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

    /// The files SQLite keeps beside the database while it is open.
    pub fn database_sidecars(&self) -> [PathBuf; 3] {
        SQLITE_SIDECARS.map(|suffix| {
            let mut name = self.database().into_os_string();
            name.push(suffix);
            PathBuf::from(name)
        })
    }

    /// The API token; only the user may read it.
    pub fn token(&self) -> PathBuf {
        self.0.join("token")
    }

    /// `ServerInfo` of the running server.
    pub fn server_info(&self) -> PathBuf {
        self.0.join("server.json")
    }

    /// Where `server_info` is written first and renamed from, so a client never reads half
    /// of it.
    pub fn server_info_partial(&self) -> PathBuf {
        self.0.join("server.json.partial")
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

    /// What the desktop app remembers between runs, such as its layout.
    pub fn app_prefs(&self) -> PathBuf {
        self.0.join("app.json")
    }

    /// Output of a server that a client started.
    pub fn log(&self) -> PathBuf {
        self.0.join("server.log")
    }

    /// `log`, moved aside before a server starts when it grew too large.
    pub fn old_log(&self) -> PathBuf {
        self.0.join("server.log.old")
    }

    /// The attachments' files, a folder for each task that has some
    /// (`Attachment::path_in`).
    pub fn attachments(&self) -> PathBuf {
        self.0.join("attachments")
    }

    /// The files of Tasket's integrations, a folder each, such as the Claude Code plugin.
    pub fn integrations(&self) -> PathBuf {
        self.0.join("integrations")
    }

    fn bin(&self) -> PathBuf {
        self.0.join("bin")
    }

    /// The `tasket` the Flatpak puts on the host, for Claude Code and the service to run.
    pub fn host_tasket(&self) -> PathBuf {
        self.bin()
            .join(format!("tasket{}", std::env::consts::EXE_SUFFIX))
    }

    /// Where process `pid` writes a new [`host_tasket`](Self::host_tasket), to rename it
    /// over the old one.
    pub fn new_host_tasket(&self, pid: u32) -> PathBuf {
        let (before, after) = NEW_HOST_TASKET;
        self.bin().join(format!("{before}{pid}{after}"))
    }

    /// Whether `entry`, a path relative to the data dir, is a file or folder Tasket keeps
    /// there, rather than something else put in it. All inside `attachments` and
    /// `integrations` is Tasket's.
    pub fn owns(&self, entry: &Path) -> bool {
        if !entry
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        {
            return false;
        }
        let path = self.0.join(entry);
        if [self.attachments(), self.integrations()]
            .iter()
            .any(|dir| path.starts_with(dir))
        {
            return true;
        }
        let new_host_tasket = path.parent() == Some(&self.bin())
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix(NEW_HOST_TASKET.0))
                .and_then(|rest| rest.strip_suffix(NEW_HOST_TASKET.1))
                .is_some_and(|pid| pid.parse::<u32>().is_ok());
        new_host_tasket
            || self.database_sidecars().contains(&path)
            || [
                self.database(),
                self.token(),
                self.server_info(),
                self.server_info_partial(),
                self.lock(),
                self.app_lock(),
                self.app_prefs(),
                self.log(),
                self.old_log(),
                self.bin(),
                self.host_tasket(),
            ]
            .contains(&path)
    }
}

/// `$XDG_RUNTIME_DIR/tasket`, where each running server lists itself in a file named by its
/// port, a [`ServerEntry`](crate::ServerEntry), so that a client can find every server,
/// whichever data dir it serves: the tasket-probe crate does (plan, Phase 8). Tasket's own
/// clients find their server through the data dir. The server runs on the host even for
/// the Flatpak, so this is the host's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServersFolder(PathBuf);

impl ServersFolder {
    /// None without an absolute `XDG_RUNTIME_DIR`: there is no folder of the user's own.
    pub fn locate() -> Option<Self> {
        let runtime = PathBuf::from(set_var("XDG_RUNTIME_DIR")?);
        runtime
            .is_absolute()
            .then(|| Self(runtime.join(SERVERS_FOLDER)))
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Readable by the user only, as the runtime dir is.
    pub fn create(&self) -> io::Result<()> {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&self.0)
    }

    pub fn entry(&self, port: u16) -> PathBuf {
        self.0.join(format!("{port}.json"))
    }

    /// Where [`entry`](Self::entry) is written first and renamed from. The crate reads
    /// `*.json` only.
    pub fn entry_partial(&self, port: u16) -> PathBuf {
        self.0.join(format!("{port}.json.partial"))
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
        assert_eq!(chosen_on_host(env(&[("HOME", "/home/u")])), None);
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

    #[test]
    fn the_data_dir_knows_its_own_files() {
        let dir = DataDir::at("/data");
        for own in [
            "tasket.db",
            "tasket.db-wal",
            "token",
            "server.json.partial",
            "server.log.old",
            "attachments",
            "attachments/14",
            "attachments/14/17-build.log",
            "attachments/new",
            "integrations/claude-code/hooks",
            "bin",
            "bin/.tasket.42.new",
        ] {
            assert!(dir.owns(Path::new(own)), "{own}");
        }
        let host_tasket = dir.host_tasket();
        assert!(dir.owns(host_tasket.strip_prefix("/data").unwrap()));
        assert_eq!(
            dir.new_host_tasket(42),
            Path::new("/data/bin/.tasket.42.new")
        );
        for other in [
            "notes.md",
            "tasket.db.bak",
            "bin/other-tool",
            "bin/.tasket.x.new",
            "token/inside",
            "attachments/../notes.md",
        ] {
            assert!(!dir.owns(Path::new(other)), "{other}");
        }
    }
}

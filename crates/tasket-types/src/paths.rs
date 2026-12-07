//! The data dir and the files in it (plan section 4).

use std::io;
use std::path::{Path, PathBuf};

/// Overrides the data dir: for tests, and for running a second, separate Tasket.
pub const DATA_DIR_ENV: &str = "TASKET_DATA_DIR";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DataDir(PathBuf);

impl DataDir {
    /// `$TASKET_DATA_DIR`, or the OS's per-user data dir for `com.hawwwran.tasket`.
    pub fn locate() -> Option<Self> {
        if let Some(dir) = std::env::var_os(DATA_DIR_ENV).filter(|dir| !dir.is_empty()) {
            return Some(Self(dir.into()));
        }
        let dirs = directories::ProjectDirs::from("com", "hawwwran", "tasket")?;
        Some(Self(dirs.data_dir().to_owned()))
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

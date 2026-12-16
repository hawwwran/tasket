//! Finds Tasket's running servers. Each lists itself in `$XDG_RUNTIME_DIR/tasket/` with a
//! file named by its port. `TASKET_DATA_DIR`, as for Tasket's other clients, narrows them
//! to the server of that data dir.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Tasket's `paths::ServersFolder`, in the runtime dir.
const FOLDER: &str = "tasket";
const DATA_DIR_ENV: &str = "TASKET_DATA_DIR";
/// Tasket's `PROBE_CALLS`: the version of the calls this crate makes.
const CALLS: u32 = 1;

/// A copy of Tasket's `ServerEntry`: the crate depends on no crate of Tasket's, which are
/// licensed apart. Both test against `server-entry.json`.
#[derive(Deserialize)]
struct Entry {
    data_dir: PathBuf,
    port: u16,
    pid: u32,
    version: String,
    /// None from a server of step 1, which answers none of the calls.
    #[serde(default)]
    probe: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Server {
    pub(crate) data_dir: PathBuf,
    pub(crate) port: u16,
    /// What `/health` must answer, so that the token goes to the server listed and not to
    /// a program that took the port of one that was killed.
    pub(crate) pid: u32,
    pub(crate) version: String,
}

/// Where to look, as the environment says.
#[derive(Debug, Clone)]
pub(crate) struct Search {
    folder: Option<PathBuf>,
    only: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Found {
    /// No `XDG_RUNTIME_DIR`, so no folder to look in.
    NoFolder,
    Servers {
        servers: Vec<Server>,
        only: Option<PathBuf>,
    },
}

impl Found {
    pub(crate) fn servers(&self) -> &[Server] {
        match self {
            Self::NoFolder => &[],
            Self::Servers { servers, .. } => servers,
        }
    }
}

impl Search {
    pub(crate) fn from_env() -> Self {
        let set = |name| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        Self {
            folder: set("XDG_RUNTIME_DIR")
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(FOLDER)),
            only: set(DATA_DIR_ENV),
        }
    }

    pub(crate) fn look(&self) -> Found {
        match &self.folder {
            None => Found::NoFolder,
            Some(folder) => Found::Servers {
                servers: servers_in(folder, self.only.as_deref(), running),
                only: self.only.clone(),
            },
        }
    }
}

/// The servers listed in `folder` whose process still runs and that answer this crate's
/// calls, by port: a server that was killed leaves its file behind. With `only`, the one
/// serving that data dir.
fn servers_in(folder: &Path, only: Option<&Path>, running: impl Fn(u32) -> bool) -> Vec<Server> {
    let Ok(files) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let only = only.map(canonical);
    let mut servers: Vec<Server> = files
        .filter_map(|file| {
            let path = file.ok()?.path();
            if path.extension()? != "json" {
                return None;
            }
            serde_json::from_slice::<Entry>(&std::fs::read(&path).ok()?).ok()
        })
        .filter(|entry| entry.probe == CALLS && running(entry.pid))
        .filter(|entry| {
            only.as_ref()
                .is_none_or(|dir| canonical(&entry.data_dir) == *dir)
        })
        .map(|entry| Server {
            data_dir: entry.data_dir,
            port: entry.port,
            pid: entry.pid,
            version: entry.version,
        })
        .collect();
    servers.sort_by_key(|server| server.port);
    servers
}

/// One data dir named by two paths compares equal; a path that does not exist stays as it is.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// Linux's processes; the crate is for Linux so far (plan, Phase 8). A Flatpak has a
/// process namespace of its own, without the host's servers, so there every server listed
/// counts as running: registering asks its `/health` first, which a killed server's file
/// does not pass (plan, Phase 8b).
fn running(pid: u32) -> bool {
    in_flatpak() || Path::new("/proc").join(pid.to_string()).exists()
}

fn in_flatpak() -> bool {
    Path::new("/.flatpak-info").exists()
}

impl fmt::Display for Found {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoFolder => write!(
                f,
                "XDG_RUNTIME_DIR is not set, so no Tasket server can be found"
            ),
            Self::Servers {
                servers,
                only: Some(dir),
            } if servers.is_empty() => write!(
                f,
                "no Tasket server runs for {} ({DATA_DIR_ENV})",
                dir.display()
            ),
            Self::Servers { servers, .. } if servers.is_empty() => {
                write!(f, "no Tasket server runs")
            }
            Self::Servers { servers, .. } => {
                let listed: Vec<String> = servers
                    .iter()
                    .map(|server| {
                        format!(
                            "{} on port {} ({})",
                            server.data_dir.display(),
                            server.port,
                            server.version
                        )
                    })
                    .collect();
                write!(f, "Tasket servers: {}", listed.join(", "))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_reads_as_tasket_writes_it() {
        let entry: Entry = serde_json::from_str(include_str!("server-entry.json")).unwrap();
        assert_eq!(entry.data_dir, Path::new("/home/user/.local/share/tasket"));
        assert_eq!(entry.port, 7787);
        assert_eq!(entry.pid, 4242);
        assert_eq!(entry.version, "0.5.0");
        assert_eq!(entry.probe, CALLS);
    }

    fn list(folder: &Path, file: &str, data_dir: &Path, port: u16, pid: u32) {
        let entry = serde_json::json!({
            "data_dir": data_dir, "port": port, "pid": pid, "version": "0.5.0", "probe": CALLS,
        });
        std::fs::write(folder.join(file), entry.to_string()).unwrap();
    }

    #[test]
    fn servers_that_run_are_found_and_the_data_dir_narrows_them() {
        let dir = tempfile::tempdir().unwrap();
        let (installed, dev) = (dir.path().join("installed"), dir.path().join("dev"));
        std::fs::create_dir(&installed).unwrap();
        std::fs::create_dir(&dev).unwrap();
        let folder = dir.path().join("tasket");
        std::fs::create_dir(&folder).unwrap();
        list(&folder, "7788.json", &canonical(&dev), 7788, 1);
        list(&folder, "7787.json", &canonical(&installed), 7787, 2);
        // Killed: its file stays behind.
        list(&folder, "7790.json", &canonical(&dev), 7790, 3);
        // Still being written.
        list(&folder, "7791.json.partial", &canonical(&dev), 7791, 1);
        std::fs::write(folder.join("7792.json"), "{\"port\": 7").unwrap();
        // A server of step 1, which knows none of the calls.
        let old = r#"{"data_dir": "/old", "port": 7793, "pid": 1, "version": "0.4.2"}"#;
        std::fs::write(folder.join("7793.json"), old).unwrap();
        let running = |pid| pid != 3;

        let ports = |only: Option<&Path>| -> Vec<u16> {
            servers_in(&folder, only, running)
                .iter()
                .map(|server| server.port)
                .collect()
        };
        assert_eq!(ports(None), [7787, 7788]);
        // Another path to the same data dir.
        assert_eq!(ports(Some(&dev.join("../dev"))), [7788]);
        assert_eq!(ports(Some(&dir.path().join("elsewhere"))), [] as [u16; 0]);
        assert!(servers_in(&dir.path().join("none"), None, running).is_empty());

        let found = Found::Servers {
            servers: servers_in(&folder, Some(&dev), running),
            only: Some(dev.clone()),
        };
        assert_eq!(
            found.to_string(),
            format!(
                "Tasket servers: {} on port 7788 (0.5.0)",
                canonical(&dev).display()
            )
        );
    }
}

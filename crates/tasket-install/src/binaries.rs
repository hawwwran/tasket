//! Which `tasket`, `claude` and `codex` binaries the integration uses, and which `tasket`
//! a written entry runs (plan section 10).
//!
//! Pure apart from `from_env` and `mismatched_version`: the caller passes in `PATH`,
//! the home dir and a test for whether a file exists, so the rules are testable
//! without real binaries.

use std::env::consts::EXE_SUFFIX;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use crate::files::identity;

/// The `tasket` the written plugin files and the status line call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TasketBinary {
    Found(PathBuf),
    /// Only a `tasket` that will not last was found: the given one, inside an AppImage
    /// mount or a cargo `target/` dir, and none on `PATH`.
    OnlyTemporary(PathBuf),
    NotFound,
}

impl TasketBinary {
    /// The given path (the CLI's own; for the app, the `tasket` next to `tasket-app`)
    /// when it exists and lasts, else the first lasting `tasket` on `PATH`.
    pub fn resolve(
        given: Option<&Path>,
        path_var: Option<&OsStr>,
        is_file: &dyn Fn(&Path) -> bool,
    ) -> Self {
        let given = given.filter(|path| path.is_absolute() && is_file(path));
        if let Some(path) = given.filter(|path| lasts(path)) {
            return Self::Found(path.to_path_buf());
        }
        let on_path = path_var
            .and_then(|var| search_path(var, &exe("tasket"), is_file).find(|path| lasts(path)));
        match (on_path, given) {
            (Some(path), _) => Self::Found(path),
            (None, Some(path)) => Self::OnlyTemporary(path.to_path_buf()),
            (None, None) => Self::NotFound,
        }
    }

    /// [`resolve`](Self::resolve) with this process's `PATH` and file system. A found
    /// `tasket` that a `PATH` entry links to keeps that entry's name: `current_exe` gives
    /// the real path behind the link, which a package manager's upgrade removes.
    pub fn from_env(given: Option<&Path>) -> Self {
        let path_var = std::env::var_os("PATH");
        let is_file = |path: &Path| path.is_file();
        match Self::resolve(given, path_var.as_deref(), &is_file) {
            Self::Found(path) => Self::Found(by_path_name(
                path,
                path_var.as_deref(),
                &is_file,
                &|a, b| identity(a) == identity(b),
            )),
            other => other,
        }
    }

    /// What the `tasket` the files call reports as its version, when it is another file
    /// than `running` and reports something other than `version`. The plugin files are
    /// the running `tasket`'s, made for its version, so another one has to match it.
    pub fn mismatched_version(&self, running: Option<&Path>, version: &str) -> Option<String> {
        let path = self.path()?;
        if running.is_some_and(|running| identity(running) == identity(path)) {
            return None;
        }
        let reported = std::process::Command::new(path)
            .arg("--version")
            .output()
            .ok()
            .and_then(|out| reported_version(&String::from_utf8_lossy(&out.stdout)));
        match reported {
            Some(reported) if reported == version => None,
            reported => Some(reported.unwrap_or_else(|| "unknown".to_owned())),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Found(path) => Some(path),
            Self::OnlyTemporary(_) | Self::NotFound => None,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Found(path) => format!("tasket: {}", path.display()),
            Self::OnlyTemporary(path) => format!(
                "tasket: only {}, which does not last (an AppImage mount or a cargo target dir), \
                 and none on PATH; install tasket on PATH first",
                path.display()
            ),
            Self::NotFound => "tasket: not found on PATH; install it first".to_owned(),
        }
    }
}

/// `claude` from `PATH`, then `~/.local/bin`, where its native installer puts it.
pub fn resolve_claude(
    path_var: Option<&OsStr>,
    home: &Path,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    resolve_client("claude", path_var, home, is_file)
}

/// `codex` from `PATH`, then `~/.local/bin`.
pub fn resolve_codex(
    path_var: Option<&OsStr>,
    home: &Path,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    resolve_client("codex", path_var, home, is_file)
}

fn resolve_client(
    name: &str,
    path_var: Option<&OsStr>,
    home: &Path,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let name = exe(name);
    path_var
        .and_then(|var| search_path(var, &name, is_file).next())
        .or_else(|| Some(home.join(".local/bin").join(&name)).filter(|path| is_file(path)))
}

/// Whether a command's program is a `tasket`, by its file name.
pub(crate) fn is_tasket(program: &str) -> bool {
    Path::new(program)
        .file_name()
        .is_some_and(|name| name == "tasket" || name == "tasket.exe")
}

/// The file a program runs from: a path as it is, a bare name from `PATH`.
pub(crate) fn program_path(
    program: &str,
    path_var: Option<&OsStr>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if program.contains('/') || program.contains('\\') {
        Some(PathBuf::from(program))
    } else {
        find_on_path(program, path_var, is_file)
    }
}

/// As [`program_path`] for the first word of a command a shell runs, which expands `~/`
/// where it is not quoted.
pub(crate) fn shell_program_path(
    command: &str,
    program: &str,
    home: &Path,
    path_var: Option<&OsStr>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    match program.strip_prefix("~/") {
        Some(rest) if command.trim_start().starts_with("~/") => Some(home.join(rest)),
        _ => program_path(program, path_var, is_file),
    }
}

/// The first `name` on `PATH`, for a bare command name in a status line.
pub(crate) fn find_on_path(
    name: &str,
    path_var: Option<&OsStr>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    path_var.and_then(|var| search_path(var, name, is_file).next())
}

fn search_path<'a>(
    path_var: &'a OsStr,
    name: &'a str,
    is_file: &'a dyn Fn(&Path) -> bool,
) -> impl Iterator<Item = PathBuf> + 'a {
    // A relative entry resolves against whatever dir the caller runs in.
    std::env::split_paths(path_var)
        .filter(|dir| dir.is_absolute())
        .map(move |dir| dir.join(name))
        .filter(move |path| is_file(path))
}

/// The first lasting `tasket` on `PATH` that is the same file as `found`, else `found`.
fn by_path_name(
    found: PathBuf,
    path_var: Option<&OsStr>,
    is_file: &dyn Fn(&Path) -> bool,
    same_file: &dyn Fn(&Path, &Path) -> bool,
) -> PathBuf {
    path_var
        .and_then(|var| {
            search_path(var, &exe("tasket"), is_file)
                .find(|path| lasts(path) && same_file(path, &found))
        })
        .unwrap_or(found)
}

/// The version in clap's `--version` line, `tasket 0.1.0`.
fn reported_version(out: &str) -> Option<String> {
    let version = out.lines().next()?.strip_prefix("tasket ")?.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

fn exe(name: &str) -> String {
    format!("{name}{EXE_SUFFIX}")
}

/// False for a path that goes away or changes under the files that call it: an
/// AppImage's mount (`/tmp/.mount_<name><random>`, gone when the app exits) or a
/// cargo build dir (`target/debug`, `target/release`, also under a target triple such
/// as `x86_64-unknown-linux-gnu`, which always holds a `-`).
fn lasts(path: &Path) -> bool {
    let dirs: Vec<&OsStr> = path
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect();
    let appimage = dirs
        .iter()
        .any(|name| name.to_string_lossy().starts_with(".mount_"));
    let profile = |name: &OsStr| name == "debug" || name == "release";
    let cargo = dirs.iter().enumerate().any(|(at, name)| {
        *name == "target"
            && (dirs.get(at + 1).is_some_and(|next| profile(next))
                || (dirs
                    .get(at + 1)
                    .is_some_and(|triple| triple.to_string_lossy().contains('-'))
                    && dirs.get(at + 2).is_some_and(|next| profile(next))))
    });
    !appimage && !cargo
}

// The cases use Unix paths.
#[cfg(all(test, unix))]
mod tests {
    use std::ffi::OsString;

    use super::*;

    fn files(present: &[&str]) -> impl Fn(&Path) -> bool + use<> {
        let present: Vec<PathBuf> = present.iter().map(PathBuf::from).collect();
        move |path: &Path| present.iter().any(|file| file == path)
    }

    fn path_var(dirs: &[&str]) -> OsString {
        std::env::join_paths(dirs).unwrap()
    }

    #[test]
    fn the_given_tasket_wins_when_it_lasts() {
        let is_file = files(&["/opt/tasket/bin/tasket", "/usr/bin/tasket"]);
        let var = path_var(&["/usr/bin"]);
        let found = TasketBinary::resolve(
            Some(Path::new("/opt/tasket/bin/tasket")),
            Some(&var),
            &is_file,
        );
        assert_eq!(found, TasketBinary::Found("/opt/tasket/bin/tasket".into()));
    }

    #[test]
    fn a_cargo_build_or_appimage_gives_way_to_path() {
        let is_file = files(&[
            "/home/u/git/tasket/target/release/tasket",
            "/home/u/git/tasket/target/x86_64-unknown-linux-gnu/debug/tasket",
            "/tmp/.mount_TasketAbc123/usr/bin/tasket",
            "/home/u/.cargo/bin/tasket",
        ]);
        let var = path_var(&["/home/u/.cargo/bin"]);
        for given in [
            "/home/u/git/tasket/target/release/tasket",
            "/home/u/git/tasket/target/x86_64-unknown-linux-gnu/debug/tasket",
            "/tmp/.mount_TasketAbc123/usr/bin/tasket",
        ] {
            let found = TasketBinary::resolve(Some(Path::new(given)), Some(&var), &is_file);
            assert_eq!(
                found,
                TasketBinary::Found("/home/u/.cargo/bin/tasket".into()),
                "{given}"
            );
        }
    }

    #[test]
    fn a_tasket_reached_through_a_path_link_keeps_the_link_name() {
        let cellar = Path::new("/home/linuxbrew/.linuxbrew/Cellar/tasket/0.1.0/bin/tasket");
        let link = Path::new("/home/linuxbrew/.linuxbrew/bin/tasket");
        let is_file = files(&["/usr/bin/tasket", link.to_str().unwrap()]);
        let same_file = |a: &Path, b: &Path| a == b || (a == link && b == cellar);
        let var = path_var(&["/usr/bin", "/home/linuxbrew/.linuxbrew/bin"]);

        let named = by_path_name(cellar.into(), Some(&var), &is_file, &same_file);
        assert_eq!(named, link);
        let elsewhere = Path::new("/opt/tasket/tasket");
        let kept = by_path_name(elsewhere.into(), Some(&var), &is_file, &same_file);
        assert_eq!(kept, elsewhere);
    }

    #[test]
    fn the_version_is_read_from_the_version_line() {
        assert_eq!(reported_version("tasket 0.2.0\n").as_deref(), Some("0.2.0"));
        assert_eq!(reported_version("tasket-app 0.2.0\n"), None);
        assert_eq!(reported_version("tasket \n"), None);
        assert_eq!(reported_version(""), None);
    }

    #[test]
    fn the_running_tasket_is_not_asked_its_version() {
        let temp = tempfile::tempdir().unwrap();
        let tasket = temp.path().join("tasket");
        std::fs::write(&tasket, "not a program").unwrap();
        let found = TasketBinary::Found(tasket.clone());
        assert_eq!(found.mismatched_version(Some(&tasket), "0.1.0"), None);
        assert_eq!(
            found
                .mismatched_version(Some(Path::new("/other/tasket")), "0.1.0")
                .as_deref(),
            Some("unknown")
        );
    }

    #[test]
    fn a_temporary_tasket_alone_is_reported_not_used() {
        let given = "/home/u/git/tasket/target/debug/tasket";
        let is_file = files(&[given]);
        let found = TasketBinary::resolve(Some(Path::new(given)), Some(&path_var(&[])), &is_file);
        assert_eq!(found, TasketBinary::OnlyTemporary(given.into()));
        assert_eq!(found.path(), None);
    }

    #[test]
    fn path_is_searched_in_order_skipping_temporary_and_relative_entries() {
        let is_file = files(&[
            "/home/u/git/tasket/target/release/tasket",
            "bin/tasket",
            "/usr/local/bin/tasket",
            "/usr/bin/tasket",
        ]);
        let var = path_var(&[
            "/home/u/git/tasket/target/release",
            "bin",
            "/usr/local/bin",
            "/usr/bin",
        ]);
        let found = TasketBinary::resolve(None, Some(&var), &is_file);
        assert_eq!(found, TasketBinary::Found("/usr/local/bin/tasket".into()));
    }

    #[test]
    fn a_given_path_that_is_gone_or_relative_is_skipped() {
        let is_file = files(&["/usr/bin/tasket", "tasket"]);
        let var = path_var(&["/usr/bin"]);
        for given in ["/opt/gone/tasket", "tasket"] {
            let found = TasketBinary::resolve(Some(Path::new(given)), Some(&var), &is_file);
            assert_eq!(found, TasketBinary::Found("/usr/bin/tasket".into()));
        }
        assert_eq!(
            TasketBinary::resolve(Some(Path::new("/opt/gone/tasket")), None, &is_file),
            TasketBinary::NotFound
        );
    }

    #[test]
    fn a_dir_merely_named_target_is_not_a_build_dir() {
        let deployed = "/srv/target/apps/release/tasket";
        let found = TasketBinary::resolve(Some(Path::new(deployed)), None, &files(&[deployed]));
        assert_eq!(found, TasketBinary::Found(deployed.into()));
        let is_file = files(&["/srv/target/bin/tasket"]);
        let found =
            TasketBinary::resolve(Some(Path::new("/srv/target/bin/tasket")), None, &is_file);
        assert_eq!(found, TasketBinary::Found("/srv/target/bin/tasket".into()));
    }

    #[test]
    fn claude_comes_from_path_then_local_bin() {
        let home = Path::new("/home/u");
        let is_file = files(&["/usr/bin/claude", "/home/u/.local/bin/claude"]);
        assert_eq!(
            resolve_claude(Some(&path_var(&["/usr/bin"])), home, &is_file),
            Some("/usr/bin/claude".into())
        );
        assert_eq!(
            resolve_claude(Some(&path_var(&["/opt/bin"])), home, &is_file),
            Some("/home/u/.local/bin/claude".into())
        );
        assert_eq!(resolve_claude(None, home, &files(&[])), None);
        let is_file = files(&["/home/u/.local/bin/codex"]);
        assert_eq!(
            resolve_codex(Some(&path_var(&["/usr/bin"])), home, &is_file),
            Some("/home/u/.local/bin/codex".into())
        );
    }
}

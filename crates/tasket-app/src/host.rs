//! The host's `tasket`, which the app runs for what acts on the machine rather than on the
//! queue: starting the server, and checking and installing the integrations (plan section
//! 10, Integrations). Installed with cargo, it is the one beside this binary or on PATH.
//! Inside the Flatpak it is a copy of the bundled one in the data dir, run on the host
//! through `flatpak-spawn --host`, where Claude Code calls it too (plan, Phase 3b).

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use tasket_types::paths::{self, DATA_DIR_ENV, DataDir};

#[derive(Debug, Clone)]
pub(crate) enum Host {
    /// Beside this binary or on PATH.
    Direct(PathBuf),
    /// Inside the Flatpak: the copy in the data dir, which the host sees at the same path.
    Flatpak { tasket: PathBuf, data: PathBuf },
}

impl Host {
    /// The host's `tasket`; inside the Flatpak, once the bundled one is in place.
    pub(crate) fn find(data: &DataDir) -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|err| format!("finding this app: {err}"))?;
        if !paths::in_flatpak() {
            return paths::sibling_or_on_path(&exe, "tasket")
                .map(Self::Direct)
                .ok_or_else(|| "no tasket was found beside this app or on PATH".to_owned());
        }
        let tasket = data.host_tasket();
        data.create()
            .map_err(|err| format!("creating {}: {err}", data.path().display()))?;
        // A dir the user named keeps its permissions, as DataDir::create keeps them. One
        // that cannot be narrowed still works.
        if !DataDir::chosen_by_user()
            && let Err(err) = data.make_private()
        {
            eprintln!(
                "tasket-app: narrowing {} to you: {err}",
                data.path().display()
            );
        }
        provide(&exe.with_file_name("tasket"), data)
            .map_err(|err| format!("putting tasket in {}: {err}", tasket.display()))?;
        Ok(Self::Flatpak {
            tasket,
            data: data.path().to_owned(),
        })
    }

    fn tasket(&self) -> &Path {
        match self {
            Self::Direct(tasket) | Self::Flatpak { tasket, .. } => tasket,
        }
    }

    /// A command that runs `tasket` and takes its arguments next. On the host, a run is
    /// tied to the `flatpak-spawn` that started it, so it ends when the app stops that one
    /// or ends itself. It runs in the data dir, as the app's own dir may not be on the host.
    fn command(&self) -> Command {
        match self {
            Self::Direct(tasket) => direct(tasket),
            Self::Flatpak { tasket, data } => {
                let mut command = on_host(data);
                command.arg(env_arg(data)).arg(tasket);
                command
            }
        }
    }

    /// A command that starts `tasket serve` once `serve` is added, for a server that
    /// outlives the app. On the host `setsid -f` hands it over and ends at once, so no
    /// `flatpak-spawn` keeps the sandbox running after the app.
    pub(crate) fn server_launcher(&self) -> Command {
        match self {
            Self::Direct(tasket) => direct(tasket),
            Self::Flatpak { tasket, data } => {
                let mut command = Command::new("flatpak-spawn");
                command
                    .arg("--host")
                    .arg(env_arg(data))
                    .args(["setsid", "-f"])
                    .arg(tasket);
                command
            }
        }
    }
}

fn direct(tasket: &Path) -> Command {
    let mut command = Command::new(tasket);
    crate::session::hand_on(&mut command);
    command
}

/// `flatpak-spawn` for a host command that ends with the app, run in the data dir.
fn on_host(data: &Path) -> Command {
    let mut directory = OsString::from("--directory=");
    directory.push(data);
    let mut command = Command::new("flatpak-spawn");
    command.args(["--host", "--watch-bus"]).arg(directory);
    command
}

/// The data dir for `flatpak-spawn`, which passes the host command none of the app's
/// environment.
fn env_arg(data: &Path) -> OsString {
    let mut arg = OsString::from(format!("--env={DATA_DIR_ENV}="));
    arg.push(data);
    arg
}

/// Puts `bundled` in `data` as the host's tasket unless that holds the same bytes. A new
/// file is renamed over the old one, so MCP bridges still running keep the binary they
/// started with.
fn provide(bundled: &Path, data: &DataDir) -> io::Result<()> {
    let target = data.host_tasket();
    let bytes = fs::read(bundled)?;
    if fs::read(&target).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    let new = data.new_host_tasket(std::process::id());
    if let Some(dir) = new.parent() {
        fs::create_dir_all(dir)?;
    }
    let written = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o755);
        let mut file = options.open(&new)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&new, &target)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&new);
    }
    written
}

/// Runs `tasket` with `args`, with no terminal to ask on. A run is given up after `limit`,
/// or when the app ends during it; then it is stopped with the `claude` commands it
/// started, so a hang keeps neither the view nor the ending app waiting.
pub(crate) async fn run(
    host: Host,
    args: Vec<&'static str>,
    limit: Duration,
) -> Result<Output, String> {
    let shown = host.tasket().display().to_string();
    run_command(host.command(), shown, args, limit).await
}

/// Runs `args`, a host command and its arguments, from inside the Flatpak, as [`run`] runs
/// `tasket`: for the host's flatpak, which the sandbox has no copy of. `shown` names it in
/// errors.
pub(crate) async fn run_on_host(
    data: PathBuf,
    shown: &str,
    args: Vec<String>,
    limit: Duration,
) -> Result<Output, String> {
    let data_home = paths::host_data_home();
    let command = flatpak_on_host(&data, DataDir::chosen_by_user(), data_home.as_deref());
    run_command(command, shown.to_owned(), args, limit).await
}

/// `flatpak-spawn` for the host's flatpak, in `data`. The session helper runs the command
/// in its own environment, whose `XDG_DATA_HOME` may differ from the one the app was
/// started with. The host's flatpak finds the user's installation in that data home, so
/// the app's is passed on.
fn flatpak_on_host(data: &Path, data_dir_chosen: bool, data_home: Option<&Path>) -> Command {
    let mut command = on_host(data);
    // A dir the user chose, passed on to an app this starts. Only then: an app given one
    // takes it for the user's choice.
    if data_dir_chosen {
        command.arg(env_arg(data));
    }
    if let Some(home) = data_home {
        let mut arg = OsString::from("--env=XDG_DATA_HOME=");
        arg.push(home);
        command.arg(arg);
    }
    command
}

async fn run_command<A: AsRef<OsStr>>(
    command: Command,
    shown: String,
    args: Vec<A>,
    limit: Duration,
) -> Result<Output, String> {
    let mut command = tokio::process::Command::from(command);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let child = command
        .spawn()
        .map_err(|err| format!("running {shown}: {err}"))?;
    let mut group = Group(child.id());
    match tokio::time::timeout(limit, child.wait_with_output()).await {
        Ok(output) => {
            group.0 = None;
            output.map_err(|err| format!("running {shown}: {err}"))
        }
        Err(_) => Err(format!(
            "{shown} did not finish within {} s and was stopped",
            limit.as_secs()
        )),
    }
}

/// A run's process group, which its leader's pid names: killed when the run is given up,
/// right as the leader is, long before that pid could come round for another process.
struct Group(Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(group) = self.0.and_then(|pid| libc::pid_t::try_from(pid).ok()) {
            // SAFETY: killpg only sends a signal; a group that is gone gives ESRCH.
            unsafe { libc::killpg(group, libc::SIGKILL) };
        }
    }
}

/// What a `tasket` puts before a warning: something it could not do and went on without.
const WARNING: &str = "tasket: warning: ";

/// What a `tasket` that failed said, without its `tasket: ` prefix and without what it
/// warned of before it failed.
pub(crate) fn complaint(output: &Output) -> String {
    let said = String::from_utf8_lossy(&output.stderr);
    let said: Vec<&str> = said
        .lines()
        .filter(|line| !line.starts_with(WARNING))
        .collect();
    let said = said.join("\n");
    let said = said.trim();
    match said.strip_prefix("tasket: ").unwrap_or(said) {
        "" => format!("tasket failed ({})", output.status),
        said => said.to_owned(),
    }
}

/// What a `tasket` warned of, a line each on standard error.
pub(crate) fn warnings(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter_map(|line| line.strip_prefix(WARNING))
        .map(str::to_owned)
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::time::Instant;

    use super::*;

    fn shell() -> Host {
        Host::Direct("/bin/sh".into())
    }

    #[tokio::test]
    async fn a_run_past_its_limit_is_stopped_with_what_it_started() {
        let marker = std::env::temp_dir().join(format!("tasket-host-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let script =
            Box::leak(format!("(sleep 1; touch {}) & sleep 30", marker.display()).into_boxed_str());
        let started = Instant::now();
        let ran = run(shell(), vec!["-c", script], Duration::from_millis(300)).await;
        assert!(ran.unwrap_err().contains("did not finish"));
        assert!(started.elapsed() < Duration::from_secs(5));
        // The background child belonged to the group, so it never got to its touch.
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!marker.exists(), "a child of the stopped run lived on");
    }

    #[tokio::test]
    async fn a_run_within_its_limit_gives_its_output() {
        let ran = run(
            shell(),
            vec!["-c", "echo hi; echo oops >&2; exit 3"],
            Duration::from_secs(10),
        )
        .await
        .unwrap();
        assert_eq!(ran.stdout, b"hi\n");
        assert_eq!(complaint(&ran), "oops");
        assert!(warnings(&ran).is_empty());
    }

    #[tokio::test]
    async fn a_run_that_went_through_tells_what_it_warned_of() {
        let ran = run(
            shell(),
            vec![
                "-c",
                "echo Done.; echo 'tasket: warning: no rule' >&2; echo 'tasket: oops' >&2; \
                 echo 'tasket: warning: try again' >&2",
            ],
            Duration::from_secs(10),
        )
        .await
        .unwrap();
        assert!(ran.status.success());
        assert_eq!(warnings(&ran), ["no rule", "try again"]);
        // Had it failed, the error would stand without them.
        assert_eq!(complaint(&ran), "oops");
    }

    #[test]
    fn the_bundled_tasket_replaces_the_host_one_only_when_it_differs() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = dir.path().join("app/tasket");
        let data = DataDir::at(dir.path().join("data"));
        let target = data.host_tasket();
        fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        fs::write(&bundled, b"version 1").unwrap();

        provide(&bundled, &data).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"version 1");
        let mode = fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        let first = fs::metadata(&target).unwrap().ino();

        provide(&bundled, &data).unwrap();
        assert_eq!(
            fs::metadata(&target).unwrap().ino(),
            first,
            "left as it was"
        );

        fs::write(&bundled, b"version 2").unwrap();
        provide(&bundled, &data).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"version 2");
        // A new file, so a bridge that runs the old one keeps it.
        assert_ne!(fs::metadata(&target).unwrap().ino(), first);
        let left: Vec<_> = fs::read_dir(target.parent().unwrap()).unwrap().collect();
        assert_eq!(left.len(), 1, "no temporary file is left");
    }

    #[test]
    fn inside_the_flatpak_runs_go_to_the_host_with_the_data_dir() {
        let host = Host::Flatpak {
            tasket: "/home/u/.local/share/tasket/bin/tasket".into(),
            data: "/home/u/.local/share/tasket".into(),
        };
        let args = |command: Command| -> Vec<String> {
            std::iter::once(command.get_program())
                .chain(command.get_args())
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            args(host.command()),
            [
                "flatpak-spawn",
                "--host",
                "--watch-bus",
                "--directory=/home/u/.local/share/tasket",
                "--env=TASKET_DATA_DIR=/home/u/.local/share/tasket",
                "/home/u/.local/share/tasket/bin/tasket",
            ]
        );
        assert_eq!(
            args(host.server_launcher()),
            [
                "flatpak-spawn",
                "--host",
                "--env=TASKET_DATA_DIR=/home/u/.local/share/tasket",
                "setsid",
                "-f",
                "/home/u/.local/share/tasket/bin/tasket",
            ]
        );
        let flatpak = |data_home: Option<&str>| {
            let data = Path::new("/home/u/.local/share/tasket");
            args(flatpak_on_host(data, false, data_home.map(Path::new)))
        };
        let spawn = [
            "flatpak-spawn",
            "--host",
            "--watch-bus",
            "--directory=/home/u/.local/share/tasket",
        ];
        assert_eq!(flatpak(None), spawn);
        assert_eq!(
            flatpak(Some("/data/u")),
            [&spawn[..], &["--env=XDG_DATA_HOME=/data/u"]].concat()
        );
    }
}

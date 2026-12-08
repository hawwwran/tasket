//! The systemd user unit that runs `tasket serve` from login on. Install shows its steps
//! first, as `tasket install` does, since one of them stops the server agents use.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Output, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use tasket_client::Client;
use tasket_install::{PlanSummary, ServiceSummary, TasketBinary, tilde};
use tasket_types::APP_ID;
use tasket_types::paths::{DATA_DIR_ENV, DataDir};

use super::ALREADY_RUNNING;
use crate::output::{self, say};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How long a server gets to stop, or to answer once started.
const WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(100);

/// What install does, in this order.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Write,
    Enable,
    /// Stops the server a client started, with this pid, and starts the service.
    Replace(u32),
    Start,
    /// The service runs an older unit.
    Restart,
}

/// The unit's file and what `systemctl` says of it.
struct Current {
    unit: Option<String>,
    enabled: bool,
    active: bool,
    /// The pid of the server the service runs.
    main_pid: Option<u32>,
    /// The file systemd loaded the unit from, when it knows the unit.
    fragment: Option<PathBuf>,
}

pub(super) fn install(yes: bool, dry_run: bool, json: bool) -> anyhow::Result<ExitCode> {
    let tasket = lasting_tasket()?;
    let data = data_dir()?;
    let path = unit_path()?;
    let unit = unit(&tasket, &absolute(&data)?)?;
    let current = Current::read(&path)?;
    let runtime = crate::runtime()?;
    let server = runtime.block_on(server_pid(&data));
    let steps = plan(&current, &unit, server);
    let changes: Vec<String> = steps
        .iter()
        .map(|step| describe(step, &path, &tasket))
        .collect();
    // In place and enabled, yet not running the server, which none of the steps mends.
    let shortfall =
        (steps.is_empty() && (server.is_none() || server != current.main_pid)).then(|| {
            format!(
                "the service is installed but does not run the server; see journalctl --user \
                 -u {}",
                unit_name()
            )
        });
    if dry_run {
        let falls_short = shortfall.is_some();
        if json {
            let summary = PlanSummary {
                changes,
                skipped: Vec::new(),
                shortfall,
            };
            say!("{}", serde_json::to_string(&summary)?);
        } else {
            show(&changes);
            match shortfall {
                Some(why) => say!("{why}"),
                None if changes.is_empty() => say!("{NOTHING_TO_DO}"),
                None => {}
            }
        }
        return Ok(crate::install::dry_run_status(falls_short));
    }
    if steps.is_empty() {
        if let Some(why) = shortfall {
            bail!("{why}");
        }
        say!("{NOTHING_TO_DO}");
        return Ok(ExitCode::SUCCESS);
    }
    show(&changes);
    if !output::agreed("Apply these changes?", yes)? {
        say!("Nothing changed.");
        return Ok(ExitCode::FAILURE);
    }
    let name = unit_name();
    for step in &steps {
        match *step {
            Step::Write => {
                write(&path, &unit)?;
                systemctl(&["daemon-reload"])?;
            }
            Step::Enable => systemctl(&["enable", &name])?,
            // Read again: the server may have changed while the user read the steps.
            Step::Replace(_) => {
                if let Some(pid) = runtime.block_on(server_pid(&data)) {
                    runtime.block_on(stop(pid))?;
                }
                systemctl(&["start", &name])?;
            }
            Step::Start => systemctl(&["start", &name])?,
            Step::Restart => systemctl(&["restart", &name])?,
        }
    }
    let served = runtime.block_on(wait_for_server(&data));
    match (served, Current::read(&path)?.main_pid) {
        (Some(pid), Some(main)) if pid == main => {
            say!("Done. The service runs the server (pid {pid}) and starts it at every login.");
        }
        (Some(pid), _) => say!(
            "Done. A client started a server (pid {pid}) at the same moment, so the service \
             runs the server from the next login on."
        ),
        (None, _) => bail!("the service did not start the server; see journalctl --user -u {name}"),
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn uninstall() -> anyhow::Result<ExitCode> {
    let removal = removal(false)?;
    if !removal.installed() {
        say!("Nothing to do: the service is not installed.");
        return Ok(ExitCode::SUCCESS);
    }
    let active = removal.current.active;
    removal.apply()?;
    if active {
        say!("The server stopped; the next client to need it starts one.");
    }
    say!("Done. The server no longer starts at login.");
    Ok(ExitCode::SUCCESS)
}

/// What takes the service away: the unit stopped, disabled and removed.
pub(super) struct Removal {
    path: PathBuf,
    /// Where `enable` links the unit. With the unit's file gone, systemctl no longer knows
    /// the link and leaves it.
    link: PathBuf,
    linked: bool,
    current: Current,
    /// For `everything`: the file systemd loads a unit of Tasket's name from, when that is
    /// not the one `install` writes. What it runs is not known, and it is not Tasket's to
    /// remove.
    foreign: Option<PathBuf>,
    /// For `everything`: the data dir of a server a client started, which goes too.
    every_server: Option<DataDir>,
    /// That server's pid when the removal was worked out, to show.
    client_server: Option<u32>,
}

/// `everything`, for `tasket uninstall everything`, which removes the host's tasket and
/// the data dir next: also stops a server a client started, rather than leaving it to
/// run, and leaves alone a unit of Tasket's name loaded from another file, which may run
/// them.
pub(super) fn removal(everything: bool) -> anyhow::Result<Removal> {
    let path = unit_path()?;
    let current = Current::read(&path)?;
    let link = path
        .with_file_name("default.target.wants")
        .join(unit_name());
    let linked = fs::symlink_metadata(&link).is_ok();
    let foreign = everything
        .then(|| foreign(current.fragment.as_deref(), &path))
        .flatten();
    let every_server = everything.then(data_dir).transpose()?;
    // A unit left alone may run its server through a wrapper, under another pid than its
    // own: every server stays with it.
    let client_server = match every_server.as_ref().filter(|_| foreign.is_none()) {
        Some(data) => crate::runtime()?
            .block_on(server_pid(data))
            .filter(|&pid| Some(pid) != current.main_pid),
        None => None,
    };
    Ok(Removal {
        path,
        link,
        linked,
        current,
        foreign,
        every_server,
        client_server,
    })
}

impl Removal {
    fn installed(&self) -> bool {
        let current = &self.current;
        self.foreign.is_none()
            && (current.unit.is_some() || current.enabled || current.active || self.linked)
    }

    /// Why the service stays, when it does.
    pub(super) fn left_alone(&self, home: &Path) -> Option<String> {
        let file = self.foreign.as_ref()?;
        let ours = match (&self.current.unit, self.linked) {
            (Some(_), _) => format!("; so does Tasket's own, {}", tilde(&self.path, home)),
            (None, true) => format!("; so does Tasket's link, {}", tilde(&self.link, home)),
            (None, false) => String::new(),
        };
        Some(format!(
            "the server at login stays, and any server running: systemd loads it from {}, \
             which Tasket did not write{ours}",
            tilde(file, home)
        ))
    }

    pub(super) fn changes(&self, home: &Path) -> Vec<String> {
        let name = unit_name();
        let current = &self.current;
        let mut changes = Vec::new();
        if self.installed() {
            if current.active {
                changes.push(format!(
                    "stop the service and the server it runs: `systemctl --user stop {name}`"
                ));
            }
            if current.unit.is_some() && current.enabled {
                changes.push(format!(
                    "stop starting the server at login: `systemctl --user disable {name}`"
                ));
            }
            if current.unit.is_some() {
                changes.push(format!("remove the unit {}", tilde(&self.path, home)));
            }
            if self.linked && !(current.unit.is_some() && current.enabled) {
                changes.push(format!("remove the link {}", tilde(&self.link, home)));
            }
        }
        if let Some(pid) = self.client_server {
            changes.push(format!("stop the server a client started, pid {pid}"));
        }
        changes
    }

    pub(super) fn apply(self) -> anyhow::Result<()> {
        if self.installed() {
            let name = unit_name();
            if self.current.active {
                systemctl(&["stop", &name])?;
            }
            if self.current.unit.is_some() {
                if self.current.enabled {
                    systemctl(&["disable", &name])?;
                }
                fs::remove_file(&self.path)
                    .with_context(|| format!("removing {}", self.path.display()))?;
            }
            if fs::symlink_metadata(&self.link).is_ok() {
                fs::remove_file(&self.link)
                    .with_context(|| format!("removing {}", self.link.display()))?;
            }
            systemctl(&["daemon-reload"])?;
        }
        if let Some(data) = self
            .every_server
            .as_ref()
            .filter(|_| self.foreign.is_none())
        {
            // Read again: the one shown may have ended while the user read the changes,
            // and its pid gone to another process. The service's own has stopped above.
            let runtime = crate::runtime()?;
            if let Some(pid) = runtime.block_on(server_pid(data)) {
                runtime.block_on(stop(pid))?;
            }
        }
        Ok(())
    }
}

pub(super) fn status(json: bool) -> anyhow::Result<ExitCode> {
    let data = data_dir()?;
    let path = unit_path()?;
    let current = Current::read(&path)?;
    // What install would write now, or why it would refuse.
    let wanted = lasting_tasket().and_then(|tasket| unit(&tasket, &absolute(&data)?));
    let mut set_up = current.enabled;
    let mut lines = Vec::new();
    match (&current.unit, &wanted) {
        (None, _) => {
            lines.push("Unit: not installed".to_owned());
            set_up = false;
        }
        (Some(unit), Ok(wanted)) if unit == wanted => {
            lines.push(format!("Unit: {}", path.display()));
        }
        (Some(_), Err(err)) => lines.push(format!(
            "Unit: {}; not compared with what install writes, as {err:#}",
            path.display()
        )),
        (Some(_), Ok(_)) => {
            lines.push(format!(
                "Unit: {}, which differs from what tasket service install writes now; \
                 install updates it",
                path.display()
            ));
            set_up = false;
        }
    }
    lines.push(format!(
        "Starts at login: {}",
        if current.enabled { "yes" } else { "no" }
    ));
    lines.push(
        match (
            crate::runtime()?.block_on(server_pid(&data)),
            current.main_pid,
        ) {
            (Some(pid), Some(main)) if pid == main => {
                format!("Server: run by the service, pid {pid}")
            }
            (Some(pid), _) => {
                set_up = false;
                format!("Server: started by a client, pid {pid}")
            }
            (None, _) => {
                set_up = false;
                "Server: not running".to_owned()
            }
        },
    );
    if json {
        say!(
            "{}",
            serde_json::to_string(&ServiceSummary { set_up, lines })?
        );
    } else {
        for line in &lines {
            say!("{line}");
        }
    }
    Ok(if set_up {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn plan(current: &Current, unit: &str, server: Option<u32>) -> Vec<Step> {
    let mut steps = Vec::new();
    let rewrite = current.unit.as_deref() != Some(unit);
    if rewrite {
        steps.push(Step::Write);
    }
    if !current.enabled {
        steps.push(Step::Enable);
    }
    if current.active {
        if rewrite {
            steps.push(Step::Restart);
        }
    } else {
        steps.push(server.map_or(Step::Start, Step::Replace));
    }
    steps
}

const NOTHING_TO_DO: &str = "Nothing to do: the service runs the server and starts it at login.";

fn show(changes: &[String]) {
    if !changes.is_empty() {
        say!("Changes:");
        for (at, change) in changes.iter().enumerate() {
            say!("  {}. {change}", at + 1);
        }
    }
}

fn describe(step: &Step, path: &Path, tasket: &Path) -> String {
    match step {
        Step::Write => format!(
            "Write {}: it runs {} serve from login on, and again if the server fails",
            path.display(),
            tasket.display()
        ),
        Step::Enable => "Enable it, so the server starts at login".into(),
        Step::Replace(pid) => format!(
            "Stop the server a client started (pid {pid}) and start the service in its \
             place; agents and the app reconnect by themselves"
        ),
        Step::Start => "Start the service".into(),
        Step::Restart => "Restart the service, so it runs the new unit".into(),
    }
}

fn unit_name() -> String {
    format!("{APP_ID}.service")
}

/// Where `systemctl --user` finds the user's own units.
fn unit_path() -> anyhow::Result<PathBuf> {
    let dirs = directories::BaseDirs::new().context("no home directory to keep the unit in")?;
    Ok(dirs.config_dir().join("systemd/user").join(unit_name()))
}

/// The unit for `tasket`, serving `data_dir`. The data dir is spelled out, as the user
/// manager's environment (`XDG_DATA_HOME`) may differ from the shell's.
fn unit(tasket: &Path, data_dir: &Path) -> anyhow::Result<String> {
    let mut text = String::from(
        "# Written by `tasket service install`; `tasket service uninstall` removes it.\n\
         [Unit]\n\
         Description=Tasket, the task queue for coding agents\n\
         \n\
         [Service]\n",
    );
    text.push_str(&format!(
        "ExecStart={} serve\n",
        quoted(utf8(tasket)?, true)?
    ));
    let assignment = format!("{DATA_DIR_ENV}={}", utf8(data_dir)?);
    text.push_str(&format!("Environment={}\n", quoted(&assignment, false)?));
    text.push_str(&format!(
        "Restart=on-failure\n\
         RestartSec=2\n\
         # A server a client started holds the data dir; the service runs it from the next\n\
         # login on.\n\
         RestartPreventExitStatus={ALREADY_RUNNING}\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    ));
    Ok(text)
}

fn utf8(path: &Path) -> anyhow::Result<&str> {
    path.to_str()
        .with_context(|| format!("{} is not UTF-8, which a unit file needs", path.display()))
}

/// A word of a unit file, quoted with systemd's escapes so a path with spaces or quotes
/// survives. `%` starts a specifier anywhere, `$` a variable on a command line.
fn quoted(word: &str, command_line: bool) -> anyhow::Result<String> {
    if word.chars().any(char::is_control) {
        bail!("{word:?} holds a control character, which a unit file cannot");
    }
    let mut out = String::from("\"");
    for c in word.chars() {
        match c {
            '\\' | '"' => {
                out.push('\\');
                out.push(c);
            }
            '%' => out.push_str("%%"),
            '$' if command_line => out.push_str("$$"),
            c => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}

fn write(path: &Path, unit: &str) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    fs::write(path, unit).with_context(|| format!("writing {}", path.display()))
}

/// The `tasket` the unit runs: one that lasts, as the unit outlives this command, and of
/// this version. Another version may serve another API, or end otherwise when it finds
/// the data dir locked.
fn lasting_tasket() -> anyhow::Result<PathBuf> {
    let running = std::env::current_exe().ok();
    let tasket = TasketBinary::from_env(running.as_deref());
    if let Some((path, reported)) = tasket
        .path()
        .zip(tasket.mismatched_version(running.as_deref(), VERSION))
    {
        bail!(
            "{} reports version {reported}, not {VERSION} like this tasket; install this \
             version first",
            path.display()
        );
    }
    match tasket {
        TasketBinary::Found(path) => Ok(path),
        TasketBinary::OnlyTemporary(path) => bail!(
            "{} does not last (it is in a cargo target dir or an AppImage mount), and no \
             tasket is on PATH; install tasket first",
            path.display()
        ),
        TasketBinary::NotFound => bail!("found no tasket binary for the service to run"),
    }
}

fn data_dir() -> anyhow::Result<DataDir> {
    DataDir::locate().context("no home directory to keep Tasket's data in")
}

fn absolute(data: &DataDir) -> anyhow::Result<PathBuf> {
    std::path::absolute(data.path()).context("resolving the data dir")
}

impl Current {
    fn read(path: &Path) -> anyhow::Result<Self> {
        let unit = match fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(err).with_context(|| format!("reading {}", path.display())),
        };
        let name = unit_name();
        let shown =
            systemctl_output(&["show", "--property=ActiveState,MainPID,FragmentPath", &name])?;
        let property = |key: &str| {
            shown
                .lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
                .unwrap_or_default()
        };
        Ok(Self {
            unit,
            enabled: systemctl_says_yes(&["is-enabled", "--quiet", &name])?,
            // Also while it waits to restart a server that failed, which comes back, and
            // while it stops its own.
            active: matches!(
                property("ActiveState"),
                "active" | "activating" | "reloading" | "deactivating"
            ),
            main_pid: property("MainPID").parse().ok().filter(|&pid| pid != 0),
            fragment: Some(property("FragmentPath"))
                .filter(|file| !file.is_empty())
                .map(PathBuf::from),
        })
    }
}

/// The file systemd loads a unit of Tasket's name from, when that is not `path`. A masked
/// unit, loaded from /dev/null, starts nothing.
fn foreign(fragment: Option<&Path>, path: &Path) -> Option<PathBuf> {
    let file = fragment.filter(|file| *file != Path::new("/dev/null"))?;
    let ours = file == path
        || match fs::metadata(file) {
            Ok(_) => same_file(file, path),
            // Loaded before the file was removed: Tasket's when it was at Tasket's path.
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                file.file_name() == path.file_name()
                    && match (file.parent(), path.parent()) {
                        (Some(one), Some(other)) => same_file(one, other),
                        _ => false,
                    }
            }
            // Not known, so not taken for Tasket's.
            Err(_) => false,
        };
    (!ours).then(|| file.to_owned())
}

/// The same file, however each path spells it: systemd's environment may name the home
/// or the config dir differently from this process's.
fn same_file(one: &Path, other: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(one), fs::metadata(other)) {
        (Ok(one), Ok(other)) => one.dev() == other.dev() && one.ino() == other.ino(),
        _ => false,
    }
}

fn run_systemctl(args: &[&str]) -> anyhow::Result<Output> {
    Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .context("running systemctl --user; the service needs systemd")
}

fn systemctl(args: &[&str]) -> anyhow::Result<()> {
    let ran = run_systemctl(args)?;
    if !ran.status.success() {
        bail!(
            "systemctl --user {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&ran.stderr).trim()
        );
    }
    Ok(())
}

/// For `is-enabled` and `is-active`, which answer with their exit status.
fn systemctl_says_yes(args: &[&str]) -> anyhow::Result<bool> {
    Ok(run_systemctl(args)?.status.success())
}

/// Fails when systemctl does, for example with no user manager to reach (an ssh session
/// without lingering): reading that as "not installed" would mislead.
fn systemctl_output(args: &[&str]) -> anyhow::Result<String> {
    let ran = run_systemctl(args)?;
    if !ran.status.success() {
        bail!(
            "systemctl --user {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&ran.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&ran.stdout).into_owned())
}

/// The pid of the server answering for this data dir, if one runs.
async fn server_pid(data: &DataDir) -> Option<u32> {
    let client = Client::connect(data).await.ok()?;
    client.health().await.ok().map(|health| health.pid)
}

async fn wait_for_server(data: &DataDir) -> Option<u32> {
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if let Some(pid) = server_pid(data).await {
            return Some(pid);
        }
        tokio::time::sleep(POLL).await;
    }
    None
}

/// Stops the server a client started, and waits until it has ended and so let go of the
/// data dir's lock: a service started before then would find it held and end.
async fn stop(pid: u32) -> anyhow::Result<()> {
    let stopped = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .context("running kill")?;
    // One that ended by itself in the meantime counts as stopped.
    if !stopped.success() && !ended(pid) {
        bail!("could not stop the server (pid {pid})");
    }
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if ended(pid) {
            return Ok(());
        }
        tokio::time::sleep(POLL).await;
    }
    bail!(
        "the server (pid {pid}) did not stop within {} s",
        WAIT.as_secs()
    )
}

/// Whether the process is gone or a zombie, which has closed its files. Not by taking
/// the lock to test it: a client starting a server at that moment would find it held.
fn ended(pid: u32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        // The state follows the command name, which is in parentheses and may hold any.
        Ok(stat) => stat
            .rsplit_once(')')
            .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z')),
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current(unit: Option<&str>, enabled: bool, active: bool) -> Current {
        Current {
            unit: unit.map(Into::into),
            enabled,
            active,
            main_pid: active.then_some(7),
            fragment: None,
        }
    }

    fn removal(path: &Path, current: Current, linked: bool) -> Removal {
        Removal {
            foreign: foreign(current.fragment.as_deref(), path),
            link: path.with_file_name("default.target.wants/com.hawwwran.tasket.service"),
            path: path.to_owned(),
            linked,
            current,
            every_server: None,
            client_server: None,
        }
    }

    #[test]
    fn a_unit_loaded_from_elsewhere_is_left_alone() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("config");
        fs::create_dir(&config).unwrap();
        let ours = config.join("com.hawwwran.tasket.service");
        fs::write(&ours, "the unit").unwrap();
        // The same file, spelled as another environment may spell it.
        std::os::unix::fs::symlink(&config, home.path().join("cfg")).unwrap();
        let theirs = home.path().join("com.hawwwran.tasket.service");
        fs::write(&theirs, "another unit").unwrap();

        let loaded = |fragment: &Path| Current {
            fragment: Some(fragment.to_owned()),
            ..current(Some("the unit"), true, true)
        };
        let spelled = home.path().join("cfg/com.hawwwran.tasket.service");
        let same = removal(&ours, loaded(&spelled), true);
        assert_eq!(
            same.changes(home.path()).len(),
            3,
            "{:?}",
            same.changes(home.path())
        );
        assert_eq!(same.left_alone(home.path()), None);
        let gone = home.path().join("gone.service");
        assert_eq!(
            removal(&gone, loaded(&gone), true).left_alone(home.path()),
            None
        );
        // Tasket's, removed, and spelled as another environment may spell it.
        let gone_spelled = home.path().join("cfg/gone.service");
        let ours_gone = removal(&config.join("gone.service"), loaded(&gone_spelled), true);
        assert_eq!(ours_gone.left_alone(home.path()), None);
        let theirs_gone = removal(&ours, loaded(&gone), true);
        assert!(theirs_gone.left_alone(home.path()).is_some());
        let masked = removal(&ours, loaded(Path::new("/dev/null")), true);
        assert_eq!(masked.left_alone(home.path()), None);

        let elsewhere = removal(
            &ours,
            Current {
                unit: None,
                ..loaded(&theirs)
            },
            true,
        );
        assert!(!elsewhere.installed());
        assert_eq!(elsewhere.changes(home.path()), Vec::<String>::new());
        assert!(elsewhere.left_alone(home.path()).is_some());
    }

    #[test]
    fn the_unit_quotes_what_systemd_would_read_otherwise() {
        let text = unit(
            Path::new("/home/a b/bin/my\"tasket%$x"),
            Path::new("/data/50% $off"),
        )
        .unwrap();
        assert!(
            text.contains("\nExecStart=\"/home/a b/bin/my\\\"tasket%%$$x\" serve\n"),
            "{text}"
        );
        assert!(
            text.contains("\nEnvironment=\"TASKET_DATA_DIR=/data/50%% $off\"\n"),
            "{text}"
        );
        assert!(text.contains(&format!("\nRestartPreventExitStatus={ALREADY_RUNNING}\n")));
        assert!(unit(Path::new("/bin/tas\nket"), Path::new("/data")).is_err());
    }

    #[test]
    fn a_process_has_ended_once_it_is_a_zombie() {
        assert!(!ended(std::process::id()));
        let mut child = Command::new("true").spawn().unwrap();
        // Not waited for yet, so it stays a zombie once it exits.
        let deadline = Instant::now() + WAIT;
        while !ended(child.id()) {
            assert!(Instant::now() < deadline, "true never ended");
            std::thread::sleep(POLL);
        }
        child.wait().unwrap();
        assert!(ended(child.id()));
    }

    #[test]
    fn the_unit_is_named_for_the_app() {
        assert_eq!(unit_name(), "com.hawwwran.tasket.service");
    }

    #[test]
    fn install_does_only_what_is_missing() {
        let unit = "the unit";
        let fresh = current(None, false, false);
        assert_eq!(
            plan(&fresh, unit, None),
            [Step::Write, Step::Enable, Step::Start]
        );
        assert_eq!(
            plan(&fresh, unit, Some(42)),
            [Step::Write, Step::Enable, Step::Replace(42)]
        );
        assert_eq!(plan(&current(Some(unit), true, true), unit, Some(7)), []);
        assert_eq!(
            plan(&current(Some("an older unit"), true, true), unit, Some(7)),
            [Step::Write, Step::Restart]
        );
        assert_eq!(
            plan(&current(Some(unit), true, false), unit, None),
            [Step::Start]
        );
    }
}

//! The systemd user unit that runs `tasket serve` from login on. Install shows its steps
//! first, as `tasket install` does, since one of them stops the server agents use.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Output, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use tasket_client::Client;
use tasket_install::{PlanSummary, ServiceState, ServiceSummary, TasketBinary, tilde};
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
    /// The service runs an older unit, or a server of this other version: an update of
    /// the app replaced the host's tasket under it.
    Restart(Option<String>),
}

/// The server answering for the data dir.
struct Server {
    pid: u32,
    version: String,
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
    /// Masked by the user, so that nothing starts it.
    masked: bool,
}

pub(super) fn install(yes: bool, dry_run: bool, json: bool) -> anyhow::Result<ExitCode> {
    let tasket = lasting_tasket()?;
    let data = data_dir()?;
    let path = unit_path()?;
    let unit = unit(&tasket, &absolute(&data)?)?;
    let current = Current::read(&path)?;
    let runtime = crate::runtime()?;
    let server = runtime.block_on(server(&data));
    // A masked unit is the user's to unmask: nothing is planned, and the shortfall says so.
    let steps = if current.masked {
        Vec::new()
    } else {
        plan(&current, &unit, server.as_ref())
    };
    let changes: Vec<String> = steps
        .iter()
        .map(|step| describe(step, &path, &tasket))
        .collect();
    // In place and enabled, yet not running the server, which none of the steps mends.
    let runs_server = server
        .as_ref()
        .is_some_and(|server| Some(server.pid) == current.main_pid);
    let shortfall = if current.masked {
        Some(masked())
    } else {
        (steps.is_empty() && !runs_server).then(|| {
            format!(
                "the service is installed but does not run the server; see journalctl \
                 --user -u {}",
                unit_name()
            )
        })
    };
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
            Step::Restart(_) => systemctl(&["restart", &name])?,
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
    /// For `everything`: why the service is left alone, when it is.
    stays: Option<Stays>,
    /// For `everything`: the data dir of a server a client started, which goes too.
    every_server: Option<DataDir>,
    /// That server's pid when the removal was worked out, to show.
    client_server: Option<u32>,
}

/// A service `tasket uninstall everything` leaves alone, and with it the host's tasket and
/// the data dir it may run.
enum Stays {
    /// A unit of Tasket's name that systemd loads from a file `install` did not write:
    /// what it runs is not known, and it is not Tasket's to remove.
    Foreign(PathBuf),
    /// No systemd runs here, yet Tasket's unit or link is in place: a machine that shares
    /// this home may start it. Only those two are looked for; a unit of Tasket's name in
    /// another of systemd's folders, which only systemd could name, goes unseen.
    Unseen,
}

fn leave_alone(current: &Current, path: &Path, linked: bool, systemd: bool) -> Option<Stays> {
    if systemd {
        foreign(current.fragment.as_deref(), path).map(Stays::Foreign)
    } else {
        (current.unit.is_some() || linked).then_some(Stays::Unseen)
    }
}

/// `everything`, for `tasket uninstall everything`, which removes the host's tasket and
/// the data dir next: also stops a server a client started, rather than leaving it to
/// run, goes on without systemd, and leaves alone a unit that may run what goes next.
pub(super) fn removal(everything: bool) -> anyhow::Result<Removal> {
    let path = unit_path()?;
    // A container may reach the host's user manager without systemd of its own, so
    // systemctl is asked first. One that runs and does not answer may start the unit; and
    // the service's own commands need systemd.
    let (current, systemd) = match Current::read(&path) {
        Ok(current) => (current, true),
        Err(_) if everything && !systemd_runs() => (Current::without_systemd(&path)?, false),
        Err(err) => return Err(err),
    };
    let link = path
        .with_file_name("default.target.wants")
        .join(unit_name());
    let linked = fs::symlink_metadata(&link).is_ok();
    let stays = everything
        .then(|| leave_alone(&current, &path, linked, systemd))
        .flatten();
    let every_server = everything.then(data_dir).transpose()?;
    // A unit left alone may run its server through a wrapper, under another pid than its
    // own: every server stays with it.
    let client_server = match every_server.as_ref().filter(|_| stays.is_none()) {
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
        stays,
        every_server,
        client_server,
    })
}

impl Removal {
    fn installed(&self) -> bool {
        let current = &self.current;
        self.stays.is_none()
            && (current.unit.is_some() || current.enabled || current.active || self.linked)
    }

    /// Why the service stays, when it does.
    pub(super) fn left_alone(&self, home: &Path) -> Option<String> {
        let ours = match (&self.current.unit, self.linked) {
            (Some(_), _) => Some(format!("unit {}", tilde(&self.path, home))),
            (None, true) => Some(format!("link {}", tilde(&self.link, home))),
            (None, false) => None,
        };
        match self.stays.as_ref()? {
            Stays::Foreign(file) => Some(format!(
                "the server at login stays, and any server running: systemd loads it from {}, \
                 which Tasket did not write{}",
                tilde(file, home),
                ours.map(|ours| format!("; so does Tasket's {ours}"))
                    .unwrap_or_default()
            )),
            Stays::Unseen => Some(format!(
                "the server at login stays, and any server running: no systemd runs here, \
                 and a machine that shares this home may start Tasket's {}; delete it if none \
                 does",
                ours.unwrap_or_default()
            )),
        }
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
        if let Some(data) = self.every_server.as_ref().filter(|_| self.stays.is_none()) {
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
    let resolved = absolute(&data);
    let wanted = lasting_tasket().and_then(|tasket| {
        let resolved = resolved
            .as_ref()
            .map_err(|err| anyhow::anyhow!("{err:#}"))?;
        unit(&tasket, resolved)
    });
    let server = crate::runtime()?.block_on(server(&data));
    // A data dir that cannot be resolved is compared as given: the report still prints.
    let state = state(
        &current,
        wanted.as_deref().ok(),
        resolved.as_deref().unwrap_or(data.path()),
        server.as_ref(),
    );
    let mut set_up = current.enabled;
    let mut outdated = false;
    let mut lines = Vec::new();
    match (&current.unit, &wanted, &state) {
        _ if current.masked => {
            lines.push(format!("Unit: {}", masked()));
            set_up = false;
        }
        (None, ..) => {
            lines.push("Unit: not installed".to_owned());
            set_up = false;
        }
        (Some(_), _, ServiceState::Elsewhere { tasket, data, .. }) => {
            lines.push(format!(
                "Unit: {}, of another install: it runs {tasket} on the data in {data}",
                path.display()
            ));
            set_up = false;
        }
        (Some(unit), Ok(wanted), _) if unit == wanted => {
            lines.push(format!("Unit: {}", path.display()));
        }
        (Some(_), Err(err), _) => lines.push(format!(
            "Unit: {}; not compared with what install writes, as {err:#}",
            path.display()
        )),
        (Some(_), Ok(_), _) => {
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
    lines.push(match (server, current.main_pid) {
        (Some(Server { pid, version }), Some(main)) if pid == main && version != VERSION => {
            outdated = set_up;
            set_up = false;
            format!(
                "Server: run by the service, pid {pid}, of version {version}; tasket \
                     service install restarts it at {VERSION}"
            )
        }
        (Some(Server { pid, .. }), Some(main)) if pid == main => {
            format!("Server: run by the service, pid {pid}")
        }
        (Some(Server { pid, .. }), _) => {
            set_up = false;
            format!("Server: started by a client, pid {pid}")
        }
        (None, _) => {
            set_up = false;
            "Server: not running".to_owned()
        }
    });
    if json {
        say!(
            "{}",
            serde_json::to_string(&ServiceSummary {
                set_up,
                outdated,
                lines,
                state: Some(state),
                blocked: wanted.as_ref().err().map(|err| format!("{err:#}")),
            })?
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

/// Where the service stands. `wanted`: the unit install would write, when this `tasket`
/// can install it; `data`: the data dir it would serve.
fn state(
    current: &Current,
    wanted: Option<&str>,
    data: &Path,
    server: Option<&Server>,
) -> ServiceState {
    if current.masked {
        return ServiceState::Masked;
    }
    let Some(unit) = &current.unit else {
        return ServiceState::NotInstalled;
    };
    if let Some((tasket, served)) = runs(unit) {
        let other_tasket = wanted
            .and_then(runs)
            .is_some_and(|(wanted, _)| wanted != tasket);
        let other_data = Path::new(&served) != data;
        if other_tasket || other_data {
            let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_owned());
            let shown = |path: String| match &home {
                Some(home) => tilde(Path::new(&path), home),
                None => path,
            };
            return ServiceState::Elsewhere {
                tasket: shown(tasket),
                data: shown(served),
                other_data,
                active: current.active,
            };
        }
    }
    if wanted.is_some_and(|wanted| wanted != unit) {
        return ServiceState::Changed;
    }
    if !current.enabled {
        return ServiceState::NotAtLogin;
    }
    match (server, current.main_pid) {
        (Some(server), Some(main)) if server.pid == main && server.version != VERSION => {
            ServiceState::Outdated {
                version: server.version.clone(),
            }
        }
        (Some(server), Some(main)) if server.pid == main => ServiceState::Active,
        (server, _) => ServiceState::NotRunning {
            server: server.is_some(),
        },
    }
}

/// The `tasket` a unit of Tasket's runs and the data dir it serves, as [`unit`] writes
/// them. None for a unit written otherwise.
fn runs(unit: &str) -> Option<(String, String)> {
    let line = |key: &str| unit.lines().find_map(|line| line.strip_prefix(key));
    let tasket = unquoted(line("ExecStart=")?.strip_suffix(" serve")?, true)?;
    let assignment = unquoted(line("Environment=")?, false)?;
    let data = assignment.strip_prefix(DATA_DIR_ENV)?.strip_prefix('=')?;
    Some((tasket, data.to_owned()))
}

/// The word [`quoted`] wrote.
fn unquoted(word: &str, command_line: bool) -> Option<String> {
    let inner = word.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(chars.next()?),
            '%' => out.push(chars.next().filter(|next| *next == '%')?),
            '$' if command_line => out.push(chars.next().filter(|next| *next == '$')?),
            c => out.push(c),
        }
    }
    Some(out)
}

fn plan(current: &Current, unit: &str, server: Option<&Server>) -> Vec<Step> {
    let mut steps = Vec::new();
    let rewrite = current.unit.as_deref() != Some(unit);
    if rewrite {
        steps.push(Step::Write);
    }
    if !current.enabled {
        steps.push(Step::Enable);
    }
    if current.active {
        let other = server
            .filter(|server| Some(server.pid) == current.main_pid && server.version != VERSION)
            .map(|server| server.version.clone());
        if rewrite || other.is_some() {
            steps.push(Step::Restart(other));
        }
    } else {
        steps.push(server.map_or(Step::Start, |server| Step::Replace(server.pid)));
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
        Step::Restart(None) => "Restart the service, so it runs the new unit".into(),
        Step::Restart(Some(other)) => {
            format!("Restart the service, so its server runs version {VERSION} in place of {other}")
        }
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

/// Whether a systemd may start the unit: this machine's init, as sd_booted(3) tells, or a
/// user manager whose runtime dir a container shares with its host. Neither runs in WSL
/// without systemd.
fn systemd_runs() -> bool {
    Path::new("/run/systemd/system").is_dir()
        || std::env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|dir| Path::new(&dir).join("systemd").is_dir())
}

/// The unit at Tasket's path; a mask there is the user's and no unit of Tasket's.
fn read_unit(path: &Path) -> anyhow::Result<Option<String>> {
    if is_mask(path) {
        return Ok(None);
    }
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("reading {}", path.display())),
    }
}

impl Current {
    /// Where no systemd runs, nothing here starts the unit. Its file may still be there,
    /// in a home shared with a machine that runs systemd.
    fn without_systemd(path: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            unit: read_unit(path)?,
            enabled: false,
            active: false,
            main_pid: None,
            fragment: None,
            masked: is_mask(path),
        })
    }

    fn read(path: &Path) -> anyhow::Result<Self> {
        let unit = read_unit(path)?;
        let name = unit_name();
        let shown = systemctl_output(&[
            "show",
            "--property=ActiveState,MainPID,FragmentPath,LoadState",
            &name,
        ])?;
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
            // A mask at Tasket's path counts before systemd has loaded it, as install would
            // write the unit through it into /dev/null.
            masked: property("LoadState") == "masked" || is_mask(path),
        })
    }
}

/// What `systemctl --user mask` puts at a unit's path.
fn is_mask(path: &Path) -> bool {
    fs::read_link(path).is_ok_and(|target| target == Path::new("/dev/null"))
}

/// Why install leaves a masked unit be, and what lets it start again.
fn masked() -> String {
    let name = unit_name();
    format!(
        "{name} is masked in systemd, so nothing starts it; once it is unmasked \
         (`systemctl --user unmask {name}` for a mask of the user's), tasket service install \
         sets it up"
    )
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

/// The server answering for this data dir, if one runs.
async fn server(data: &DataDir) -> Option<Server> {
    let client = Client::connect(data).await.ok()?;
    let health = client.health().await.ok()?;
    Some(Server {
        pid: health.pid,
        version: health.version,
    })
}

async fn server_pid(data: &DataDir) -> Option<u32> {
    server(data).await.map(|server| server.pid)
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
            masked: false,
        }
    }

    #[test]
    fn a_unit_tells_what_it_runs_whatever_its_paths_hold() {
        let tasket = Path::new("/opt/my \"tools\"/100% $HOME/tasket");
        let data = Path::new("/data/50% $off");
        let written = unit(tasket, data).unwrap();
        assert_eq!(
            runs(&written),
            Some((
                tasket.to_str().unwrap().to_owned(),
                data.to_str().unwrap().to_owned()
            ))
        );
        assert_eq!(runs("[Service]\nExecStart=/usr/bin/other\n"), None);
    }

    #[test]
    fn the_state_names_what_keeps_the_service_from_running_the_server() {
        let data = Path::new("/home/u/.local/share/tasket");
        let wanted = unit(Path::new("/home/u/bin/tasket"), data).unwrap();
        let served = |version: &str| Server {
            pid: 7,
            version: version.to_owned(),
        };
        let state_of = |current: &Current, server: Option<&Server>| {
            state(current, Some(&wanted), data, server)
        };
        assert_eq!(
            state_of(&current(None, false, false), None),
            ServiceState::NotInstalled
        );
        let ours = current(Some(&wanted), true, true);
        assert_eq!(
            state_of(&ours, Some(&served(VERSION))),
            ServiceState::Active
        );
        assert_eq!(
            state_of(&ours, Some(&served("0.0.1"))),
            ServiceState::Outdated {
                version: "0.0.1".into()
            }
        );
        // A server a client started is not the service's.
        let other = Server {
            pid: 8,
            version: VERSION.to_owned(),
        };
        assert_eq!(
            state_of(&ours, Some(&other)),
            ServiceState::NotRunning { server: true }
        );
        assert_eq!(
            state_of(&ours, None),
            ServiceState::NotRunning { server: false }
        );
        assert_eq!(
            state_of(&current(Some(&wanted), false, false), None),
            ServiceState::NotAtLogin
        );
        let older = wanted.replace("RestartSec=2", "RestartSec=5");
        assert_eq!(
            state_of(&current(Some(&older), true, true), Some(&served(VERSION))),
            ServiceState::Changed
        );
        let mut masked = current(None, false, false);
        masked.masked = true;
        assert_eq!(state_of(&masked, None), ServiceState::Masked);
    }

    #[test]
    fn a_unit_of_another_install_is_told_apart() {
        let data = Path::new("/srv/tasket-data");
        let wanted = unit(Path::new("/srv/bin/tasket"), data).unwrap();
        // Another data dir: seen even when this tasket cannot say what it would write.
        let theirs = unit(Path::new("/srv/bin/tasket"), Path::new("/srv/other-data")).unwrap();
        assert_eq!(
            state(&current(Some(&theirs), true, true), None, data, None),
            ServiceState::Elsewhere {
                tasket: "/srv/bin/tasket".into(),
                data: "/srv/other-data".into(),
                other_data: true,
                active: true,
            }
        );
        // Another tasket on the same data.
        let theirs = unit(Path::new("/srv/appimage/tasket"), data).unwrap();
        assert_eq!(
            state(
                &current(Some(&theirs), true, false),
                Some(&wanted),
                data,
                None
            ),
            ServiceState::Elsewhere {
                tasket: "/srv/appimage/tasket".into(),
                data: "/srv/tasket-data".into(),
                other_data: false,
                active: false,
            }
        );
        // Which tasket it would be is not known: the same data dir is enough.
        assert_eq!(
            state(&current(Some(&theirs), true, false), None, data, None),
            ServiceState::NotRunning { server: false }
        );
    }

    #[test]
    fn a_mask_at_tasket_s_path_is_no_unit_of_tasket_s() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("com.hawwwran.tasket.service");
        std::os::unix::fs::symlink("/dev/null", &path).unwrap();
        assert_eq!(read_unit(&path).unwrap(), None);
        assert!(Current::without_systemd(&path).unwrap().masked);
        let masked = removal(&path, Current::without_systemd(&path).unwrap(), false);
        assert!(!masked.installed(), "the user's mask stays");
    }

    fn removal(path: &Path, current: Current, linked: bool) -> Removal {
        built(path, current, linked, true)
    }

    fn built(path: &Path, current: Current, linked: bool, systemd: bool) -> Removal {
        Removal {
            stays: leave_alone(&current, path, linked, systemd),
            link: path.with_file_name("default.target.wants/com.hawwwran.tasket.service"),
            path: path.to_owned(),
            linked,
            current,
            every_server: None,
            client_server: None,
        }
    }

    #[test]
    fn without_systemd_a_unit_in_place_stays() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("com.hawwwran.tasket.service");
        let unread = || Current::without_systemd(&path).unwrap();
        let nothing = built(&path, unread(), false, false);
        assert!(!nothing.installed());
        assert_eq!(nothing.left_alone(home.path()), None);

        let linked = built(&path, unread(), true, false);
        assert!(linked.left_alone(home.path()).is_some());
        fs::write(&path, "the unit").unwrap();
        let shared = built(&path, unread(), false, false);
        assert!(!shared.installed());
        assert_eq!(shared.changes(home.path()), Vec::<String>::new());
        assert!(
            shared
                .left_alone(home.path())
                .unwrap()
                .contains("may start Tasket's unit ~/com.hawwwran.tasket.service;")
        );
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
        let server = |pid, version: &str| Server {
            pid,
            version: version.into(),
        };
        let fresh = current(None, false, false);
        assert_eq!(
            plan(&fresh, unit, None),
            [Step::Write, Step::Enable, Step::Start]
        );
        assert_eq!(
            plan(&fresh, unit, Some(&server(42, "0.0.1"))),
            [Step::Write, Step::Enable, Step::Replace(42)]
        );
        let running = current(Some(unit), true, true);
        assert_eq!(plan(&running, unit, Some(&server(7, VERSION))), []);
        assert_eq!(
            plan(
                &current(Some("an older unit"), true, true),
                unit,
                Some(&server(7, VERSION))
            ),
            [Step::Write, Step::Restart(None)]
        );
        // The app's update replaced the host's tasket under the service's server.
        assert_eq!(
            plan(&running, unit, Some(&server(7, "0.0.1"))),
            [Step::Restart(Some("0.0.1".into()))]
        );
        // Not the service's server: the service waits to take over at the next login.
        assert_eq!(plan(&running, unit, Some(&server(9, "0.0.1"))), []);
        assert_eq!(
            plan(&current(Some(unit), true, false), unit, None),
            [Step::Start]
        );
    }
}

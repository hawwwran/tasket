//! Updates of the app itself (plan, Phase 3b, Updates). Inside the Flatpak the app asks the
//! host's flatpak at start and once a day whether its remote, hwnhub, has a newer build,
//! and a banner offers to update. An update deploys the new build beside the running one,
//! as GNOME Software's does in the background; the app notices that too, and Restart starts
//! the new build and ends this one. Installed with cargo, the app checks nothing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use iced::widget::{button, container, row, space};
use iced::{Alignment, Element, Length, Task};
use tasket_types::APP_ID;

use crate::app::Message as AppMessage;
use crate::host;
use crate::theme::{self, T};
use crate::ui::{self, SPACING};

/// Starts `flatpak run` with the arguments given, and fails when it has ended two seconds
/// later. Run by the host's sh, where a background job is in the shell's process group,
/// so setsid makes a session of its own without forking and `$!` is `flatpak run`.
const RESTART: &str = "setsid flatpak run \"$@\" </dev/null >/dev/null 2>&1 & pid=$!; sleep 2; \
                       kill -0 \"$pid\" 2>/dev/null || { echo 'flatpak run ended at once' >&2; exit 1; }";

/// How often a running app checks again.
pub(crate) const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// For a check, which reads the remote's summary over the network.
const CHECK_LIMIT: Duration = Duration::from_secs(120);
/// For an update, which downloads the new build.
const UPDATE_LIMIT: Duration = Duration::from_secs(600);

/// The build that runs, as the sandbox's `/.flatpak-info` describes it. Arch and branch
/// tell it from others installed beside it, where the app's id alone is ambiguous.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Running {
    /// The installation it is deployed in: `--user` or `--system`.
    scope: &'static str,
    arch: String,
    branch: String,
    commit: String,
}

impl Running {
    /// None outside the Flatpak, and in an installation other than the user's or the
    /// system's default one.
    pub(crate) fn current() -> Option<Self> {
        if !tasket_types::paths::in_flatpak() {
            return None;
        }
        // Flatpak's user installation is in the host's data home, when its user chose one.
        let user = tasket_types::paths::chosen_host_data_home().map(|home| home.join("flatpak"));
        Self::parse(
            &std::fs::read_to_string("/.flatpak-info").ok()?,
            user.as_deref(),
        )
    }

    fn parse(info: &str, user: Option<&Path>) -> Option<Self> {
        let mut section = "";
        let (mut path, mut commit, mut arch, mut branch) = (None, None, None, None);
        for line in info.lines() {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name;
            } else if section == "Instance"
                && let Some((key, value)) = line.split_once('=')
            {
                match key {
                    "app-path" => path = Some(value),
                    "app-commit" => commit = Some(value),
                    "arch" => arch = Some(value),
                    "branch" => branch = Some(value),
                    _ => {}
                }
            }
        }
        let path = path?;
        // In the data home the user chose, else in the default one, wherever HOME is.
        let in_user = match user {
            Some(user) => Path::new(path).starts_with(user),
            None => path.contains("/.local/share/flatpak/"),
        };
        let scope = if path.starts_with("/var/lib/flatpak/") {
            "--system"
        } else if in_user {
            "--user"
        } else {
            return None;
        };
        Some(Self {
            scope,
            arch: arch?.to_owned(),
            branch: branch?.to_owned(),
            commit: commit?.to_owned(),
        })
    }

    /// `<app>/<arch>/<branch>`, as `flatpak info` and `flatpak update` take it.
    fn reference(&self) -> String {
        format!("{APP_ID}/{}/{}", self.arch, self.branch)
    }
}

#[derive(Debug)]
pub(crate) struct State {
    running: Option<Running>,
    /// Where the host commands run: the data dir, which is on the host.
    dir: PathBuf,
    found: Found,
    checking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    Nothing,
    /// The remote has a newer build: its version, when the remote's catalog has it yet.
    Available(Option<String>),
    Updating,
    /// A newer build is deployed: a restart runs it.
    Deployed,
    /// The new build is being started.
    Restarting,
    /// What failed, and whether it was the restart, which Try again then repeats.
    Failed {
        error: String,
        restart: bool,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Check,
    Checked(Result<Found, String>),
    Update,
    Updated(Result<(), String>),
    /// What a look after the update found: a build deployed, or nothing new after all.
    Verified(Result<Found, String>),
    Restart,
    /// The new build is starting: this one ends.
    Restarting(Result<(), String>),
}

impl State {
    pub(crate) fn new(running: Option<Running>, dir: PathBuf) -> Self {
        Self {
            running,
            dir,
            found: Found::Nothing,
            checking: false,
        }
    }

    /// Whether the app checks for updates at all.
    pub(crate) fn enabled(&self) -> bool {
        self.running.is_some()
    }

    /// An update runs, or the new build is being started, which ending the app would cut
    /// off.
    pub(crate) fn is_busy(&self) -> bool {
        matches!(self.found, Found::Updating | Found::Restarting)
    }

    /// An update under way or done, or a restart: what a check or a second press must
    /// leave alone.
    fn is_past_checks(&self) -> bool {
        matches!(
            self.found,
            Found::Updating | Found::Deployed | Found::Restarting
        )
    }

    pub(crate) fn check(&mut self) -> Task<AppMessage> {
        let Some(running) = self.running.clone() else {
            return Task::none();
        };
        if self.checking || self.is_past_checks() {
            return Task::none();
        }
        self.checking = true;
        Task::perform(look(self.dir.clone(), running), |found| {
            AppMessage::Update(Message::Checked(found))
        })
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<AppMessage> {
        match message {
            Message::Check => return self.check(),
            Message::Checked(found) => {
                self.checking = false;
                // A failed check changes nothing: the next one may work, and the app works
                // as it is meanwhile.
                if let Ok(found) = found
                    && !self.is_past_checks()
                {
                    self.found = found;
                }
            }
            Message::Update => {
                let Some(running) = self.running.clone() else {
                    return Task::none();
                };
                if self.is_past_checks() {
                    return Task::none();
                }
                self.found = Found::Updating;
                let mut args =
                    strings(&["flatpak", "update", running.scope, "-y", "--noninteractive"]);
                args.push(running.reference());
                return Task::perform(
                    host::run_on_host(self.dir.clone(), "flatpak update", args, UPDATE_LIMIT),
                    |ran| AppMessage::Update(Message::Updated(succeeded(ran))),
                );
            }
            // flatpak says nothing to do with success too, as when the remote's summary
            // listed an update that is not there yet: only a deployed build counts.
            Message::Updated(Ok(())) => {
                let Some(running) = self.running.clone() else {
                    return Task::none();
                };
                return Task::perform(look(self.dir.clone(), running), |found| {
                    AppMessage::Update(Message::Verified(found))
                });
            }
            Message::Verified(Ok(Found::Deployed)) => self.found = Found::Deployed,
            Message::Verified(Ok(_)) => {
                self.found = Found::Failed {
                    error: "flatpak found nothing to install yet; try again later".to_owned(),
                    restart: false,
                };
            }
            Message::Verified(Err(error)) => {
                self.found = Found::Failed {
                    error,
                    restart: false,
                };
            }
            Message::Updated(Err(error)) => {
                self.found = Found::Failed {
                    error,
                    restart: false,
                };
            }
            Message::Restart => {
                let Some(running) = self.running.clone() else {
                    return Task::none();
                };
                // Once: a second press would start a second new app.
                if !matches!(
                    self.found,
                    Found::Deployed | Found::Failed { restart: true, .. }
                ) {
                    return Task::none();
                }
                self.found = Found::Restarting;
                // The new app runs in a session of its own, so it outlives this one, and
                // without the output this run reads, which it would otherwise hold open. It
                // waits for this one's lock rather than bringing this window forward. A
                // build that ends at once, failing to start, is reported, and this app stays.
                let mut args = strings(&["sh", "-c", RESTART, "sh", running.scope]);
                args.extend([
                    format!("--arch={}", running.arch),
                    format!("--branch={}", running.branch),
                    APP_ID.to_owned(),
                    crate::RESTARTED.to_owned(),
                ]);
                return Task::perform(
                    host::run_on_host(self.dir.clone(), "flatpak run", args, CHECK_LIMIT),
                    |ran| AppMessage::Update(Message::Restarting(succeeded(ran))),
                );
            }
            // Nothing left to wait for here: the app ends once its requests are through.
            Message::Restarting(Ok(())) => {
                self.found = Found::Nothing;
                return Task::done(AppMessage::Leave);
            }
            Message::Restarting(Err(error)) => {
                self.found = Found::Failed {
                    error,
                    restart: true,
                };
            }
        }
        Task::none()
    }

    /// Shown above every screen while there is something to say.
    pub(crate) fn banner(&self, t: T, idle: bool) -> Option<Element<'_, AppMessage>> {
        let send = |message| AppMessage::Update(message);
        let (said, action): (String, Option<(&str, Message)>) = match &self.found {
            Found::Nothing => return None,
            Found::Available(Some(version)) => (
                format!("Tasket {version} is available."),
                Some(("Update", Message::Update)),
            ),
            Found::Available(None) => (
                "A new version of Tasket is available.".to_owned(),
                Some(("Update", Message::Update)),
            ),
            Found::Updating => ("Updating Tasket...".to_owned(), None),
            Found::Restarting => ("Starting the new version of Tasket...".to_owned(), None),
            // Not "new": a rollback deploys another build too.
            Found::Deployed => (
                "Another version of Tasket is installed: restart the app to use it.".to_owned(),
                Some(("Restart", Message::Restart)),
            ),
            Found::Failed { error, restart } => (
                if *restart {
                    format!("The new version did not start: {error}")
                } else {
                    format!("The update failed: {error}")
                },
                Some((
                    "Try again",
                    if *restart {
                        Message::Restart
                    } else {
                        Message::Update
                    },
                )),
            ),
        };
        let mut line = row![ui::body(t, said), space::horizontal()]
            .spacing(SPACING)
            .align_y(Alignment::Center);
        if let Some((label, message)) = action {
            // Restarting while an install runs would leave it half done.
            let press = (idle || !matches!(message, Message::Restart)).then(|| send(message));
            line = line.push(
                button(ui::small_label(t, label))
                    .padding(ui::button_padding(t, true))
                    .style(t.primary())
                    .on_press_maybe(press),
            );
        }
        Some(
            container(line)
                .padding([8.0, ui::gutter(t)])
                .width(Length::Fill)
                .style(move |_| theme::fill(t.accent_tint, 0.0))
                .into(),
        )
    }
}

/// What the host's flatpak says of the app: a newer build deployed beside the running one,
/// or one on the remote.
async fn look(dir: PathBuf, running: Running) -> Result<Found, String> {
    let mut info = strings(&["flatpak", "info", running.scope, "--show-commit"]);
    info.push(running.reference());
    let deployed = output(host::run_on_host(dir.clone(), "flatpak info", info, CHECK_LIMIT).await)?;
    if deployed.trim() != running.commit {
        return Ok(Found::Deployed);
    }
    let list = strings(&[
        "flatpak",
        "remote-ls",
        running.scope,
        "--updates",
        "--app",
        "--columns=application,arch,branch,version",
    ]);
    let listed = output(host::run_on_host(dir, "flatpak remote-ls", list, CHECK_LIMIT).await)?;
    Ok(available(&listed, &running))
}

/// The running build's line in `flatpak remote-ls --updates`. Its version comes from this
/// machine's copy of the remote's catalog, which may still name the running version right
/// after a release: then none is shown.
fn available(listed: &str, running: &Running) -> Found {
    let build = [APP_ID, &running.arch, &running.branch];
    listed
        .lines()
        .map(|line| line.split('\t').map(str::trim).collect::<Vec<_>>())
        .find(|columns| columns.get(..3) == Some(&build[..]))
        .map_or(Found::Nothing, |columns| {
            let version = columns.get(3).copied().unwrap_or_default();
            Found::Available(
                (!version.is_empty() && version != env!("CARGO_PKG_VERSION"))
                    .then(|| version.to_owned()),
            )
        })
}

fn output(ran: Result<std::process::Output, String>) -> Result<String, String> {
    let ran = ran?;
    if ran.status.success() {
        return Ok(String::from_utf8_lossy(&ran.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&ran.stderr);
    Err(match said.trim() {
        "" => format!("flatpak failed ({})", ran.status),
        said => said.to_owned(),
    })
}

fn succeeded(ran: Result<std::process::Output, String>) -> Result<(), String> {
    output(ran).map(drop)
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|&arg| arg.to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use iced_test::simulator;

    use super::*;

    fn look() -> T {
        crate::theme::Layout::Lanes.tokens(false)
    }

    const INFO: &str = "[Application]\nname=com.hawwwran.tasket\n\n[Instance]\n\
        instance-id=1\napp-path=/var/lib/flatpak/app/com.hawwwran.tasket/x86_64/stable/abc/files\n\
        app-commit=abc\nbranch=stable\narch=x86_64\n";

    #[test]
    fn the_running_build_is_read_from_the_sandbox() {
        assert_eq!(
            Running::parse(INFO, None),
            Some(Running {
                scope: "--system",
                arch: "x86_64".into(),
                branch: "stable".into(),
                commit: "abc".into()
            })
        );
        let user = INFO.replace("/var/lib/flatpak/", "/home/u/.local/share/flatpak/");
        assert_eq!(Running::parse(&user, None).unwrap().scope, "--user");
        // In a data home of the user's choice.
        let chosen = INFO.replace("/var/lib/flatpak/", "/data/u/flatpak/");
        let data_home = Some(Path::new("/data/u/flatpak"));
        assert_eq!(Running::parse(&chosen, data_home).unwrap().scope, "--user");
        let elsewhere = INFO.replace("/var/lib/flatpak/", "/mnt/extra/flatpak/");
        assert_eq!(Running::parse(&elsewhere, data_home), None);
        // The default place is another installation once the data home is elsewhere.
        assert_eq!(Running::parse(&user, data_home), None);
    }

    #[test]
    fn the_remote_list_names_the_running_build_with_a_version_when_it_knows_one() {
        let running = Running::parse(INFO, None).unwrap();
        let ours = env!("CARGO_PKG_VERSION");
        let line = |branch: &str, version: &str| {
            format!("com.hawwwran.tasket\tx86_64\t{branch}\t{version}\n")
        };
        let other = "org.example.Other\tx86_64\tstable\t2.0\n";
        assert_eq!(available(other, &running), Found::Nothing);
        assert_eq!(
            available(&format!("{other}{}", line("stable", "9.9.9")), &running),
            Found::Available(Some("9.9.9".into()))
        );
        // Another branch installed beside it is not this build.
        assert_eq!(available(&line("beta", "9.9.9"), &running), Found::Nothing);
        // The catalog of this machine is a day behind the remote.
        assert_eq!(
            available(&line("stable", ours), &running),
            Found::Available(None)
        );
        assert_eq!(
            available("com.hawwwran.tasket\tx86_64\tstable\n", &running),
            Found::Available(None)
        );
    }

    #[test]
    fn an_update_is_offered_then_a_restart() {
        let mut state = State::new(Running::parse(INFO, None), PathBuf::from("/data"));
        assert!(state.enabled());
        assert!(state.banner(look(), true).is_none());
        let _ = state.update(Message::Checked(Ok(Found::Available(Some("9.9.9".into())))));
        let mut ui = simulator(state.banner(look(), true).unwrap());
        assert!(ui.find("Tasket 9.9.9 is available.").is_ok());
        ui.click("Update").unwrap();
        drop(ui);
        let _ = state.update(Message::Update);
        assert_eq!(state.found, Found::Updating);
        // A daily check that lands meanwhile changes nothing.
        let _ = state.update(Message::Checked(Ok(Found::Nothing)));
        assert_eq!(state.found, Found::Updating);
        let _ = state.update(Message::Updated(Ok(())));
        assert!(state.is_busy());
        let _ = state.update(Message::Verified(Ok(Found::Deployed)));
        let mut ui = simulator(state.banner(look(), true).unwrap());
        assert!(
            ui.find("Another version of Tasket is installed: restart the app to use it.")
                .is_ok()
        );
        ui.click("Restart").unwrap();
        assert_eq!(ui.into_messages().count(), 1);
        // Not while an install runs, which the restart would cut off.
        let mut ui = simulator(state.banner(look(), false).unwrap());
        ui.click("Restart").unwrap();
        assert_eq!(ui.into_messages().count(), 0);
        let _ = state.update(Message::Restart);
        assert_eq!(state.found, Found::Restarting);
        assert!(state.is_busy());
        // A second press starts no second app.
        assert_eq!(state.update(Message::Restart).units(), 0);
        // A failed start is tried again, not the update, which is done.
        let _ = state.update(Message::Restarting(Err("flatpak failed".into())));
        let mut ui = simulator(state.banner(look(), true).unwrap());
        assert!(
            ui.find("The new version did not start: flatpak failed")
                .is_ok()
        );
        ui.click("Try again").unwrap();
        assert!(matches!(
            ui.into_messages().next(),
            Some(AppMessage::Update(Message::Restart))
        ));
        // Nor does a daily check that fails offline hide it.
        let _ = state.update(Message::Checked(Err("offline".into())));
        assert!(matches!(state.found, Found::Failed { restart: true, .. }));
        // Started: this app is free to end.
        let _ = state.update(Message::Restart);
        let _ = state.update(Message::Restarting(Ok(())));
        assert!(!state.is_busy());
        assert!(state.banner(look(), true).is_none());
    }

    #[test]
    fn an_update_that_installs_nothing_says_so() {
        let mut state = State::new(Running::parse(INFO, None), PathBuf::from("/data"));
        let _ = state.update(Message::Checked(Ok(Found::Available(None))));
        let _ = state.update(Message::Update);
        let _ = state.update(Message::Verified(Ok(Found::Available(None))));
        assert!(matches!(state.found, Found::Failed { restart: false, .. }));
    }

    #[test]
    fn installed_with_cargo_the_app_checks_nothing() {
        let mut state = State::new(None, PathBuf::from("/data"));
        assert!(!state.enabled());
        let _ = state.update(Message::Update);
        assert_eq!(state.found, Found::Nothing);
    }
}

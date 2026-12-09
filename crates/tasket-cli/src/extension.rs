//! `tasket extension install|uninstall|status`: the released browser extension in Chrome
//! and Brave (plan, Phase 3b). A file named for the extension's id in a browser's folder of
//! external extensions names its update URL on hwnhub. The browser installs the extension
//! from there in every profile at its next start without asking, keeps it up to date, and
//! removes it at the first start after the file is gone. Only root writes in those folders,
//! so the files go through pkexec, which asks for the user's password once for all of
//! them. Linux only: elsewhere Chrome takes an extension only from its Web Store (Phase 6).

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use serde_json::{Value, json};
use tasket_install::{BrowserSummary, ExtensionSummary, PlanSummary};
use tasket_types::{EXTENSION_ID, EXTENSION_UPDATE_URL};

use crate::install::dry_run_status;
use crate::output::{self, say};

/// Runs a command as root after asking for the user's password, in the desktop session's
/// dialog or, without one, on the terminal.
const PKEXEC: &str = "pkexec";

/// A browser that installs the extension from a file in its folder of external extensions.
struct Browser {
    name: &'static str,
    /// Where its packages install it.
    installed: &'static str,
    /// Its commands on PATH, for one installed elsewhere.
    commands: [&'static str; 2],
    folder: &'static str,
    /// Its default user data dir, in the config dir.
    data_dir: &'static str,
}

static BROWSERS: [Browser; 2] = [
    Browser {
        name: "Chrome",
        installed: "/opt/google/chrome/chrome",
        commands: ["google-chrome-stable", "google-chrome"],
        folder: "/usr/share/google-chrome/extensions",
        data_dir: "google-chrome",
    },
    // Chromium's folder: Chrome's is for Google's own builds, and Brave keeps Chromium's.
    // So Chromium takes the extension too.
    Browser {
        name: "Brave",
        installed: "/opt/brave.com/brave/brave",
        commands: ["brave-browser-stable", "brave-browser"],
        folder: "/usr/share/chromium/extensions",
        data_dir: "BraveSoftware/Brave-Browser",
    },
];

impl Browser {
    /// Where it is on this machine: where its packages put it, or on PATH.
    fn find(&self) -> Option<PathBuf> {
        let installed = PathBuf::from(self.installed);
        if installed.is_file() {
            return Some(installed);
        }
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .flat_map(|dir| self.commands.map(|name| dir.join(name)))
            .find(|candidate| candidate.is_file())
    }

    fn id(&self) -> String {
        self.name.to_lowercase()
    }

    /// The one `tasket extension install <browser>` names.
    fn named(id: &str) -> anyhow::Result<&'static Self> {
        BROWSERS
            .iter()
            .find(|browser| browser.id() == id)
            .with_context(|| {
                let known: Vec<String> = BROWSERS.iter().map(Self::id).collect();
                format!("no browser {id:?}: {}", known.join(" or "))
            })
    }

    fn file(&self) -> PathBuf {
        Path::new(self.folder).join(format!("{EXTENSION_ID}.json"))
    }

    /// The profiles of its default user data dir that hold the extension.
    fn profiles_with_extension(&self, config: &Path) -> Vec<String> {
        let Ok(entries) = fs::read_dir(config.join(self.data_dir)) else {
            return Vec::new();
        };
        let mut profiles: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.path().join("Extensions").join(EXTENSION_ID).is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        profiles.sort();
        profiles
    }
}

#[derive(Args)]
pub(crate) struct Extension {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Have Chrome and Brave install the extension at their next start and keep it up to
    /// date. Asks for your password, as the files they read are root's to write.
    Install {
        /// Only this one: chrome or brave.
        browser: Option<String>,
        /// Apply the change without asking first; the password is still asked for.
        #[arg(long)]
        yes: bool,
        /// Show the change and make none.
        #[arg(long, conflicts_with = "yes")]
        dry_run: bool,
        /// Print the dry run as JSON, for the desktop app.
        #[arg(long, requires = "dry_run")]
        json: bool,
    },
    /// Have Chrome and Brave remove the extension at their next start. Asks for your
    /// password.
    Uninstall {
        /// Apply the change without asking first; the password is still asked for.
        #[arg(long)]
        yes: bool,
    },
    /// Whether Chrome and Brave are told to install the extension, and whether they have.
    /// Exits with 0 when each one on this machine is told.
    Status {
        /// Print it as JSON, for the desktop app.
        #[arg(long)]
        json: bool,
    },
}

pub(crate) fn run(extension: Extension) -> anyhow::Result<ExitCode> {
    if !cfg!(target_os = "linux") {
        bail!(
            "tasket extension runs on Linux only: elsewhere Chrome installs extensions from \
             its Web Store alone"
        );
    }
    match extension.action {
        Action::Install {
            browser,
            yes,
            dry_run,
            json,
        } => install(browser.as_deref(), yes, dry_run, json),
        Action::Uninstall { yes } => uninstall(yes),
        Action::Status { json } => status(json),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum FileState {
    Missing,
    /// Names the update URL, as install writes it.
    Current,
    /// Says something else, which install writes over: the file is named for Tasket's id.
    Other,
}

fn state(file: &Path) -> anyhow::Result<FileState> {
    match fs::read(file) {
        Ok(bytes) => Ok(
            if serde_json::from_slice::<Value>(&bytes).ok() == Some(wanted()) {
                FileState::Current
            } else {
                FileState::Other
            },
        ),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(FileState::Missing),
        Err(err) => Err(err).with_context(|| format!("reading {}", file.display())),
    }
}

fn wanted() -> Value {
    json!({ "external_update_url": EXTENSION_UPDATE_URL })
}

fn write_change(browsers: &[&Browser]) -> String {
    let (files, names) = (files_of(browsers), names_of(browsers));
    let tells = if browsers.len() == 1 {
        "it tells"
    } else {
        "they tell"
    };
    // Brave's folder is Chromium's, which takes the extension from it too.
    let chromium = if browsers.iter().any(|browser| browser.name == "Brave") {
        " (and Chromium, whose folder Brave reads)"
    } else {
        ""
    };
    format!(
        "write {} as root, through pkexec, which asks for your password: {tells} \
         {names}{chromium} to install the extension from {EXTENSION_UPDATE_URL}",
        listed(&files)
    )
}

fn remove_change(browsers: &[&Browser]) -> String {
    let (files, names) = (files_of(browsers), names_of(browsers));
    format!(
        "remove {} as root, through pkexec, which asks for your password: {names} then {}",
        listed(&files),
        removals(browsers)
    )
}

fn removals(browsers: &[&Browser]) -> &'static str {
    if browsers.len() == 1 {
        "removes the extension at its next start"
    } else {
        "remove the extension at their next start"
    }
}

fn files_of(browsers: &[&Browser]) -> Vec<PathBuf> {
    browsers.iter().map(|browser| browser.file()).collect()
}

/// `Chrome`, or `Chrome and Brave`.
fn names_of(browsers: &[&Browser]) -> String {
    let names: Vec<&str> = browsers.iter().map(|browser| browser.name).collect();
    names.join(" and ")
}

fn listed(files: &[PathBuf]) -> String {
    let shown: Vec<String> = files
        .iter()
        .map(|file| file.display().to_string())
        .collect();
    shown.join(" and ")
}

/// Writes the files, with their folders when the browser's package did not make them, in
/// one run of `as_root`, so the password is asked for once. The text goes to the shell as
/// an argument, so the loop can pipe it into each `install`.
fn write(files: &[PathBuf], as_root: &str) -> anyhow::Result<()> {
    const SCRIPT: &str = "text=$1; shift; for file do printf '%s' \"$text\" | \
                          /usr/bin/install -D -m 644 /dev/stdin \"$file\" || exit 1; done";
    let mut text = serde_json::to_string_pretty(&wanted())?;
    text.push('\n');
    let args = [
        OsStr::new("/bin/sh"),
        OsStr::new("-c"),
        OsStr::new(SCRIPT),
        OsStr::new("sh"),
        OsStr::new(&text),
    ]
    .into_iter()
    .chain(files.iter().map(|file| file.as_os_str()));
    root(as_root, args, "run tasket extension install in a terminal")
        .with_context(|| format!("writing {}", listed(files)))?;
    for file in files {
        if state(file)? != FileState::Current {
            bail!("{} does not say what was written", file.display());
        }
    }
    Ok(())
}

fn remove(files: &[PathBuf], as_root: &str) -> anyhow::Result<()> {
    let shown: Vec<String> = files
        .iter()
        .map(|file| file.display().to_string())
        .collect();
    // /bin/rm is there with a merged /usr and without one.
    let args = [OsStr::new("/bin/rm"), OsStr::new("-f")]
        .into_iter()
        .chain(files.iter().map(|file| file.as_os_str()));
    root(
        as_root,
        args,
        &format!(
            "remove them yourself with `sudo rm -f {}`, then try again",
            shown.join(" ")
        ),
    )
    .with_context(|| format!("removing {}", listed(files)))?;
    for file in files {
        if state(file)? != FileState::Missing {
            bail!("{} is still there", file.display());
        }
    }
    Ok(())
}

/// Runs `args` through `as_root`. When pkexec does not run them, the error says
/// `otherwise`: what the user can do instead.
fn root<'a>(
    as_root: &str,
    args: impl IntoIterator<Item = &'a OsStr>,
    otherwise: &str,
) -> anyhow::Result<()> {
    let done = Command::new(as_root)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .with_context(|| format!("running {as_root}"))?;
    if done.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&done.stderr);
    let said = said.trim();
    // pkexec's own: 126 when the dialog was dismissed or the user may not, 127 when it
    // could not ask or could not run the command.
    match done.status.code() {
        Some(126) if as_root == PKEXEC => {
            bail!("the password was not given, so nothing changed; {otherwise}")
        }
        Some(127) if as_root == PKEXEC => {
            bail!("pkexec failed ({said}), so nothing changed; {otherwise}")
        }
        _ if said.is_empty() => bail!("it failed ({})", done.status),
        _ => bail!("{said}"),
    }
}

const NO_BROWSER: &str = "neither Chrome nor Brave is on this machine";

fn install(only: Option<&str>, yes: bool, dry_run: bool, json: bool) -> anyhow::Result<ExitCode> {
    let only = only.map(Browser::named).transpose()?;
    let found: Vec<&Browser> = BROWSERS
        .iter()
        .filter(|browser| only.is_none_or(|only| std::ptr::eq(only, *browser)))
        .filter(|browser| browser.find().is_some())
        .collect();
    let mut stale = Vec::new();
    for browser in &found {
        if state(&browser.file())? != FileState::Current {
            stale.push(*browser);
        }
    }
    let changes: Vec<String> = if stale.is_empty() {
        Vec::new()
    } else {
        vec![write_change(&stale)]
    };
    let shortfall = found.is_empty().then(|| match only {
        Some(browser) => format!("{} is not on this machine", browser.name),
        None => NO_BROWSER.to_owned(),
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
        } else if let Some(why) = shortfall {
            say!("Nothing to do: {why}.");
        } else if changes.is_empty() {
            say!("{NOTHING_TO_INSTALL}");
        } else {
            show(&changes);
        }
        return Ok(dry_run_status(falls_short));
    }
    if let Some(why) = shortfall {
        bail!("{why}");
    }
    if changes.is_empty() {
        say!("{NOTHING_TO_INSTALL}");
        return Ok(ExitCode::SUCCESS);
    }
    show(&changes);
    if !output::agreed("Apply this change?", yes)? {
        say!("Nothing changed.");
        return Ok(ExitCode::FAILURE);
    }
    write(&files_of(&stale), PKEXEC)?;
    let installs = if stale.len() == 1 {
        "it installs the extension at its next start, in every profile, and opens its options"
    } else {
        "they install the extension at their next start, in every profile, and open its options"
    };
    say!("Done. Restart {}: {installs} to pair it.", names_of(&stale));
    Ok(ExitCode::SUCCESS)
}

const NOTHING_TO_INSTALL: &str =
    "Nothing to do: each browser here is told to install the extension at its next start.";

fn uninstall(yes: bool) -> anyhow::Result<ExitCode> {
    let removal = Removal::find()?;
    if removal.0.is_empty() {
        say!("Nothing to do: no browser is told to install the extension.");
        return Ok(ExitCode::SUCCESS);
    }
    show(&removal.changes());
    if !output::agreed("Apply this change?", yes)? {
        say!("Nothing changed.");
        return Ok(ExitCode::FAILURE);
    }
    removal.apply()?;
    say!("Done. {} {}.", names_of(&removal.0), removals(&removal.0));
    Ok(ExitCode::SUCCESS)
}

fn status(json: bool) -> anyhow::Result<ExitCode> {
    let config = directories::BaseDirs::new().map(|dirs| dirs.config_dir().to_owned());
    let mut browsers = Vec::new();
    for browser in &BROWSERS {
        let name = browser.name;
        let mut summary = BrowserSummary {
            id: browser.id(),
            present: false,
            set_up: false,
            profiles: Vec::new(),
            lines: Vec::new(),
        };
        let Some(binary) = browser.find() else {
            summary.lines.push(format!("{name}: not found"));
            browsers.push(summary);
            continue;
        };
        summary.present = true;
        let lines = &mut summary.lines;
        lines.push(format!("{name}: {}", binary.display()));
        let file = browser.file();
        let shown = file.display();
        let state = state(&file)?;
        lines.push(match state {
            FileState::Current => format!("File: {shown}"),
            FileState::Missing => format!("File: {shown}, not written"),
            FileState::Other => format!(
                "File: {shown}, which says something else; tasket extension install writes \
                 it again"
            ),
        });
        if state == FileState::Current {
            summary.set_up = true;
            let profiles = config
                .as_deref()
                .map_or_else(Vec::new, |config| browser.profiles_with_extension(config));
            lines.push(match profiles.len() {
                // A browser run with --user-data-dir keeps the extension there.
                0 => format!(
                    "In {name}: not in its default user data dir yet, the only one checked; \
                     {name} installs it at its next start"
                ),
                1 => format!("In {name}: in the profile {}", profiles[0]),
                _ => format!("In {name}: in the profiles {}", profiles.join(", ")),
            });
            summary.profiles = profiles;
        }
        browsers.push(summary);
    }
    let found = || browsers.iter().filter(|browser| browser.present);
    let lines: Vec<String> = if found().next().is_none() {
        vec!["Chrome or Brave: not found".to_owned()]
    } else {
        found().flat_map(|browser| browser.lines.clone()).collect()
    };
    let set_up = found().next().is_some() && found().all(|browser| browser.set_up);
    if json {
        let summary = ExtensionSummary {
            present: found().next().is_some(),
            set_up,
            lines,
            browsers,
        };
        say!("{}", serde_json::to_string(&summary)?);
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

fn show(changes: &[String]) {
    say!("Changes:");
    for (at, change) in changes.iter().enumerate() {
        say!("  {}. {change}", at + 1);
    }
}

/// Taking the files away, for `tasket extension uninstall` and `tasket uninstall
/// everything`: each browser's whose file is there, the browser still installed or not.
pub(crate) struct Removal(Vec<&'static Browser>);

impl Removal {
    /// Nothing to remove where the extension is not the browsers' to install from a file.
    pub(crate) fn find() -> anyhow::Result<Self> {
        if !cfg!(target_os = "linux") {
            return Ok(Self(Vec::new()));
        }
        let mut there = Vec::new();
        for browser in &BROWSERS {
            if state(&browser.file())? != FileState::Missing {
                there.push(browser);
            }
        }
        Ok(Self(there))
    }

    pub(crate) fn changes(&self) -> Vec<String> {
        if self.0.is_empty() {
            Vec::new()
        } else {
            vec![remove_change(&self.0)]
        }
    }

    pub(crate) fn apply(&self) -> anyhow::Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        remove(&files_of(&self.0), PKEXEC)
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::Cli;

    /// Files in folders of the test's, written and removed with `env` in pkexec's place:
    /// the same commands, without root.
    fn files(dir: &Path) -> Vec<PathBuf> {
        ["google-chrome", "chromium"]
            .map(|folder| dir.join(folder).join(format!("{EXTENSION_ID}.json")))
            .to_vec()
    }

    #[test]
    fn one_run_writes_each_file_with_the_update_url_and_one_removes_them() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let files = files(dir.path());
        for file in &files {
            assert_eq!(state(file).unwrap(), FileState::Missing);
        }
        write(&files, "env").unwrap();
        for file in &files {
            assert_eq!(state(file).unwrap(), FileState::Current);
            assert_eq!(
                fs::read_to_string(file).unwrap(),
                format!("{{\n  \"external_update_url\": \"{EXTENSION_UPDATE_URL}\"\n}}\n")
            );
            let mode = fs::metadata(file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o644, "the browser reads it as another user");
        }

        fs::write(&files[0], "{\"external_crx\": \"/tmp/x.crx\"}").unwrap();
        assert_eq!(state(&files[0]).unwrap(), FileState::Other);
        remove(&files, "env").unwrap();
        for file in &files {
            assert_eq!(state(file).unwrap(), FileState::Missing);
        }
    }

    #[test]
    fn a_command_that_fails_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let blocked = dir.path().join("blocked");
        fs::write(&blocked, "a file where the folder would go").unwrap();
        let err = write(&files(&blocked), "env").unwrap_err();
        assert!(format!("{err:#}").starts_with("writing "), "{err:#}");
    }

    #[test]
    fn one_change_names_each_browser_and_its_file() {
        let both: Vec<&Browser> = BROWSERS.iter().collect();
        let change = write_change(&both);
        for folder in [
            "/usr/share/google-chrome/extensions/",
            "/usr/share/chromium/extensions/",
        ] {
            assert!(change.contains(folder), "{change}");
        }
        assert!(change.contains("they tell Chrome and Brave"), "{change}");
        let brave = remove_change(&both[1..]);
        assert!(
            brave.ends_with("Brave then removes the extension at its next start"),
            "{brave}"
        );
    }

    #[test]
    fn a_browser_is_named_by_its_id() {
        assert_eq!(Browser::named("brave").unwrap().name, "Brave");
        let err = Browser::named("firefox").err().unwrap();
        assert_eq!(
            format!("{err:#}"),
            "no browser \"firefox\": chrome or brave"
        );
    }

    #[test]
    fn json_goes_with_a_dry_run_or_the_status() {
        let parses =
            |args: &[&str]| Cli::try_parse_from(["tasket", "extension"].iter().chain(args)).is_ok();
        assert!(parses(&["install"]));
        assert!(parses(&["install", "brave", "--dry-run", "--json"]));
        assert!(parses(&["install", "--dry-run", "--json"]));
        assert!(parses(&["status", "--json"]));
        assert!(parses(&["uninstall", "--yes"]));
        assert!(!parses(&["install", "--json"]));
        assert!(!parses(&["install", "--dry-run", "--yes"]));
    }
}

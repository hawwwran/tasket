//! `tasket extension install|uninstall|status`: the released browser extension in Chrome
//! (plan, Phase 3b). A file named for the extension's id in Chrome's folder of external
//! extensions names its update URL on hwnhub. Chrome installs the extension from there at
//! its next start without asking, keeps it up to date, and removes it at the first start
//! after the file is gone. Only root writes in that folder, so the file goes through
//! pkexec, which asks for the user's password. Linux only: elsewhere Chrome takes an
//! extension only from its Web Store (Phase 6).

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use serde_json::{Value, json};
use tasket_install::{ExtensionSummary, PlanSummary};
use tasket_types::{EXTENSION_ID, EXTENSION_UPDATE_URL};

use crate::output::{self, say};

/// Where Chrome on Linux looks for external extensions, as its packages install it.
const CHROME_EXTENSIONS: &str = "/usr/share/google-chrome/extensions";
/// Where Google's packages install Chrome.
const CHROME: &str = "/opt/google/chrome/chrome";

/// Runs a command as root after asking for the user's password, in the desktop session's
/// dialog or, without one, on the terminal.
const PKEXEC: &str = "pkexec";

#[derive(Args)]
pub(crate) struct Extension {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Have Chrome install the extension at its next start and keep it up to date. Asks
    /// for your password, as the file Chrome reads is root's to write.
    Install {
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
    /// Have Chrome remove the extension at its next start. Asks for your password.
    Uninstall {
        /// Apply the change without asking first; the password is still asked for.
        #[arg(long)]
        yes: bool,
    },
    /// Whether Chrome is told to install the extension, and whether it has. Exits with 0
    /// when it is told.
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
    let file = ChromeFile::system();
    match extension.action {
        Action::Install { yes, dry_run, json } => install(&file, yes, dry_run, json),
        Action::Uninstall { yes } => uninstall(&file, yes),
        Action::Status { json } => status(&file, json),
    }
}

/// The extension's file in Chrome's folder.
struct ChromeFile {
    path: PathBuf,
    /// Runs the commands that write and remove it, which pkexec makes root's.
    as_root: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
enum FileState {
    Missing,
    /// Names the update URL, as install writes it.
    Current,
    /// Says something else, which install writes over: the file is named for Tasket's id.
    Other,
}

impl ChromeFile {
    fn system() -> Self {
        Self {
            path: Path::new(CHROME_EXTENSIONS).join(format!("{EXTENSION_ID}.json")),
            as_root: PKEXEC,
        }
    }

    fn state(&self) -> anyhow::Result<FileState> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(
                if serde_json::from_slice::<Value>(&bytes).ok() == Some(wanted()) {
                    FileState::Current
                } else {
                    FileState::Other
                },
            ),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(FileState::Missing),
            Err(err) => Err(err).with_context(|| format!("reading {}", self.path.display())),
        }
    }

    fn write_change(&self) -> String {
        format!(
            "write {} as root, through pkexec, which asks for your password: it tells Chrome \
             to install the extension from {EXTENSION_UPDATE_URL}",
            self.path.display()
        )
    }

    fn remove_change(&self) -> String {
        format!(
            "remove {} as root, through pkexec, which asks for your password: Chrome then \
             removes the extension at its next start",
            self.path.display()
        )
    }

    /// Writes the file, with the folder when Chrome's package did not make it.
    fn write(&self) -> anyhow::Result<()> {
        let mut text = serde_json::to_string_pretty(&wanted())?;
        text.push('\n');
        self.root(
            [
                OsStr::new("/usr/bin/install"),
                OsStr::new("-D"),
                OsStr::new("-m"),
                OsStr::new("644"),
                OsStr::new("/dev/stdin"),
                self.path.as_os_str(),
            ],
            Some(text.as_bytes()),
            "run tasket extension install in a terminal",
        )
        .with_context(|| format!("writing {}", self.path.display()))?;
        if self.state()? != FileState::Current {
            bail!("{} does not say what was written", self.path.display());
        }
        Ok(())
    }

    fn remove(&self) -> anyhow::Result<()> {
        // /bin/rm is there with a merged /usr and without one.
        self.root(
            [
                OsStr::new("/bin/rm"),
                OsStr::new("-f"),
                self.path.as_os_str(),
            ],
            None,
            &format!(
                "remove the file yourself with `sudo rm -f {}`, then try again",
                self.path.display()
            ),
        )
        .with_context(|| format!("removing {}", self.path.display()))?;
        if self.state()? != FileState::Missing {
            bail!("{} is still there", self.path.display());
        }
        Ok(())
    }

    /// Runs `args` through [`Self::as_root`], with `input` on its standard input. When
    /// pkexec does not run them, the error says `otherwise`: what the user can do instead.
    fn root<'a>(
        &self,
        args: impl IntoIterator<Item = &'a OsStr>,
        input: Option<&[u8]>,
        otherwise: &str,
    ) -> anyhow::Result<()> {
        let mut child = Command::new(self.as_root)
            .args(args)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("running {}", self.as_root))?;
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            // A pkexec that ends before reading, refused, says why on its own.
            let _ = stdin.write_all(input);
        }
        let done = child
            .wait_with_output()
            .with_context(|| format!("running {}", self.as_root))?;
        if done.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&done.stderr);
        let said = said.trim();
        // pkexec's own: 126 when the dialog was dismissed or the user may not, 127 when
        // it could not ask or could not run the command.
        match done.status.code() {
            Some(126) if self.as_root == PKEXEC => {
                bail!("the password was not given, so nothing changed; {otherwise}")
            }
            Some(127) if self.as_root == PKEXEC => {
                bail!("pkexec failed ({said}), so nothing changed; {otherwise}")
            }
            _ if said.is_empty() => bail!("it failed ({})", done.status),
            _ => bail!("{said}"),
        }
    }
}

fn wanted() -> Value {
    json!({ "external_update_url": EXTENSION_UPDATE_URL })
}

fn install(file: &ChromeFile, yes: bool, dry_run: bool, json: bool) -> anyhow::Result<ExitCode> {
    let changes = match file.state()? {
        FileState::Current => Vec::new(),
        FileState::Missing | FileState::Other => vec![file.write_change()],
    };
    if dry_run {
        if json {
            let summary = PlanSummary {
                changes,
                skipped: Vec::new(),
                shortfall: None,
            };
            say!("{}", serde_json::to_string(&summary)?);
        } else if changes.is_empty() {
            say!("{NOTHING_TO_INSTALL}");
        } else {
            show(&changes);
        }
        return Ok(ExitCode::SUCCESS);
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
    file.write()?;
    say!(
        "Done. Restart Chrome: it installs the extension at its next start and opens its \
         options to pair it."
    );
    Ok(ExitCode::SUCCESS)
}

const NOTHING_TO_INSTALL: &str =
    "Nothing to do: Chrome is told to install the extension at its next start.";

fn uninstall(file: &ChromeFile, yes: bool) -> anyhow::Result<ExitCode> {
    if file.state()? == FileState::Missing {
        say!("Nothing to do: Chrome is not told to install the extension.");
        return Ok(ExitCode::SUCCESS);
    }
    show(&[file.remove_change()]);
    if !output::agreed("Apply this change?", yes)? {
        say!("Nothing changed.");
        return Ok(ExitCode::FAILURE);
    }
    file.remove()?;
    say!("Done. Chrome removes the extension at its next start.");
    Ok(ExitCode::SUCCESS)
}

fn status(file: &ChromeFile, json: bool) -> anyhow::Result<ExitCode> {
    let chrome = chrome();
    let state = file.state()?;
    let shown = file.path.display();
    let mut lines = vec![match &chrome {
        Some(chrome) => format!("Chrome: {}", chrome.display()),
        None => "Chrome: not found".to_owned(),
    }];
    lines.push(match state {
        FileState::Current => format!("File: {shown}"),
        FileState::Missing => format!("File: {shown}, not written"),
        FileState::Other => format!(
            "File: {shown}, which says something else; tasket extension install writes it \
             again"
        ),
    });
    if state == FileState::Current {
        let config = directories::BaseDirs::new().map(|dirs| dirs.config_dir().to_owned());
        let profiles = config.map_or_else(Vec::new, |config| profiles_with_extension(&config));
        lines.push(if profiles.is_empty() {
            "In Chrome: not yet; Chrome installs it at its next start".to_owned()
        } else {
            format!("In Chrome: in the profile {}", profiles.join(", "))
        });
    }
    let set_up = state == FileState::Current;
    if json {
        let summary = ExtensionSummary {
            present: chrome.is_some(),
            set_up,
            lines,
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

/// Google's Chrome, where its packages put it or on PATH.
fn chrome() -> Option<PathBuf> {
    let installed = PathBuf::from(CHROME);
    if installed.is_file() {
        return Some(installed);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| ["google-chrome-stable", "google-chrome"].map(|name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// The profiles of Chrome's default user data dir that hold the extension.
fn profiles_with_extension(config: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(config.join("google-chrome")) else {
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

/// Taking the file away, for `tasket uninstall everything`.
pub(crate) struct Removal(Option<ChromeFile>);

impl Removal {
    /// Nothing to remove where the extension is not Chrome's to install from a file.
    pub(crate) fn find() -> anyhow::Result<Self> {
        if !cfg!(target_os = "linux") {
            return Ok(Self(None));
        }
        let file = ChromeFile::system();
        Ok(Self((file.state()? != FileState::Missing).then_some(file)))
    }

    pub(crate) fn changes(&self) -> Vec<String> {
        self.0.iter().map(ChromeFile::remove_change).collect()
    }

    pub(crate) fn apply(&self) -> anyhow::Result<()> {
        match &self.0 {
            Some(file) => file.remove(),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::Cli;

    /// The file in a folder of the test's, written and removed with `env` in pkexec's
    /// place: the same commands, without root.
    fn file(dir: &Path) -> ChromeFile {
        ChromeFile {
            path: dir.join("extensions").join(format!("{EXTENSION_ID}.json")),
            as_root: "env",
        }
    }

    #[test]
    fn the_file_names_the_update_url_and_goes_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = file(dir.path());
        assert_eq!(file.state().unwrap(), FileState::Missing);
        file.write().unwrap();
        assert_eq!(file.state().unwrap(), FileState::Current);
        let text = fs::read_to_string(&file.path).unwrap();
        assert_eq!(
            text,
            format!("{{\n  \"external_update_url\": \"{EXTENSION_UPDATE_URL}\"\n}}\n")
        );
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&file.path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644, "Chrome reads it as another user");

        fs::write(&file.path, "{\"external_crx\": \"/tmp/x.crx\"}").unwrap();
        assert_eq!(file.state().unwrap(), FileState::Other);
        file.remove().unwrap();
        assert_eq!(file.state().unwrap(), FileState::Missing);
    }

    #[test]
    fn a_command_that_fails_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let blocked = dir.path().join("blocked");
        fs::write(&blocked, "a file where the folder would go").unwrap();
        let err = file(&blocked).write().unwrap_err();
        assert!(format!("{err:#}").starts_with("writing "), "{err:#}");
    }

    #[test]
    fn json_goes_with_a_dry_run_or_the_status() {
        let parses =
            |args: &[&str]| Cli::try_parse_from(["tasket", "extension"].iter().chain(args)).is_ok();
        assert!(parses(&["install"]));
        assert!(parses(&["install", "--dry-run", "--json"]));
        assert!(parses(&["status", "--json"]));
        assert!(parses(&["uninstall", "--yes"]));
        assert!(!parses(&["install", "--json"]));
        assert!(!parses(&["install", "--dry-run", "--yes"]));
    }
}

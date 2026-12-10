//! What is set up where: [`check`] and the [`Report`] it returns, which the CLI prints
//! and the app shows.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::binaries::TasketBinary;
use crate::claude_cli::{self, ClaudeCli, ListedPlugin};
use crate::codex::{self, CodexReport};
use crate::config_dirs::ConfigDir;
use crate::files::{identity, real, resolve_links};
use crate::plugin::{self, FilesState, MARKETPLACE_NAME, PLUGIN_ID, plugin_dir};
use crate::read_rule::{self, ReadRuleState};
use crate::status_line::{self, StatusLineState};
use crate::{json_edit, tilde};

/// What [`check`] looks at.
pub struct Setup<'a> {
    pub home: &'a Path,
    pub data_dir: &'a Path,
    /// The folder of the attachments' files, which agents read from.
    pub attachments: &'a Path,
    /// The running `tasket`'s version. The plugin is current when it carries this one.
    pub version: &'a str,
    pub tasket: &'a TasketBinary,
    /// [`detect_config_dirs`](crate::detect_config_dirs), or the one dir the user gave.
    pub dirs: &'a [ConfigDir],
    /// `None` when `claude` was not found; the plugin's state is then unknown.
    pub claude: Option<&'a dyn ClaudeCli>,
    /// `PATH`, to find `codex`, and the `tasket` of an entry that names no dir.
    pub path_var: Option<&'a OsStr>,
    /// `CODEX_HOME`, where Codex keeps its config when it is not `~/.codex`.
    pub codex_home: Option<&'a OsStr>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub home: PathBuf,
    pub version: String,
    pub tasket: TasketBinary,
    pub claude_code: ClaudeCodeReport,
    pub codex: CodexReport,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeCodeReport {
    pub claude: Option<PathBuf>,
    /// The marketplace dir in the data dir.
    pub plugin_dir: PathBuf,
    /// `None` when there is no lasting `tasket` to compare the files against.
    pub plugin_files: Option<FilesState>,
    pub dirs: Vec<DirReport>,
    /// One per `settings.json`: dirs whose files are one file through symlinks share it.
    pub status_lines: Vec<StatusLineReport>,
    /// One per `settings.json` as well.
    pub read_rules: Vec<ReadRuleReport>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DirReport {
    pub dir: ConfigDir,
    pub marketplace: MarketplaceState,
    pub plugin: PluginState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketplaceState {
    Missing,
    /// Added from the plugin dir.
    Added,
    /// A marketplace named `tasket` is added from somewhere else.
    Elsewhere {
        source: String,
    },
    Unknown {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginState {
    /// Not installed in the user scope.
    Missing,
    Installed(InstalledPlugin),
    Unknown {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPlugin {
    pub version: String,
    pub enabled: bool,
    /// The `tasket` its MCP entry calls; `None` when that entry cannot be read.
    pub tasket: Option<PathBuf>,
    pub tasket_exists: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatusLineReport {
    /// The file a write lands in, symlinks followed.
    pub settings: PathBuf,
    /// The config dirs that read it.
    pub dirs: Vec<PathBuf>,
    /// Config dirs found on the computer that read it too and are not in this report,
    /// as when the user gave one dir: nothing is known of their plugin.
    pub outside: Vec<PathBuf>,
    pub state: StatusLineState,
    /// The entry as found: a removal takes it out only while it still reads so.
    pub entry: Option<Value>,
    /// The file is made elsewhere, such as by a configuration manager: Install does not
    /// write to it.
    pub read_only: bool,
}

/// Whether a `settings.json` lets Claude Code read attachments without asking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRuleReport {
    /// The file a write lands in, symlinks followed.
    pub settings: PathBuf,
    /// The config dirs that read it.
    pub dirs: Vec<PathBuf>,
    /// The entries of `permissions.allow` that do it: a second one when the folder is
    /// reached through a symlink, and none when no rule can name it.
    pub rules: Vec<String>,
    pub state: ReadRuleState,
    /// The file's mode allows no write, as with one a configuration manager keeps:
    /// Tasket leaves its rules to the place where the file is made.
    pub read_only: bool,
}

impl ReadRuleReport {
    /// The rules that are not there and can be added: none when all are, or when no rule
    /// can name the folder, or the file's `permissions` cannot be read.
    pub fn missing(&self) -> Vec<String> {
        match &self.state {
            ReadRuleState::Missing => self.rules.clone(),
            ReadRuleState::Partly { missing, .. } => vec![missing.clone()],
            _ => Vec::new(),
        }
    }

    pub fn describe(&self) -> String {
        if !self.missing().is_empty() && self.read_only {
            format!("{}, and settings.json is read-only", self.state.describe())
        } else {
            self.state.describe()
        }
    }
}

impl InstalledPlugin {
    /// Carries `version`, is enabled and calls a `tasket` that exists.
    pub fn is_current(&self, version: &str) -> bool {
        self.version == version && self.enabled && self.tasket_exists
    }

    pub fn describe(&self, version: &str) -> String {
        let mut parts = vec![format!("plugin: {}", self.version)];
        if self.version != version {
            parts.push(format!("this tasket is {version}"));
        }
        parts.push(if self.enabled { "enabled" } else { "disabled" }.to_owned());
        parts.push(match &self.tasket {
            Some(tasket) if self.tasket_exists => format!("calls {}", tasket.display()),
            Some(tasket) => format!("calls {}, which no longer exists", tasket.display()),
            None => "its MCP entry cannot be read".to_owned(),
        });
        parts.join(", ")
    }
}

impl PluginState {
    pub fn describe(&self, version: &str) -> String {
        match self {
            Self::Missing => "plugin: not installed".to_owned(),
            Self::Installed(plugin) => plugin.describe(version),
            Self::Unknown { reason } => format!("plugin: unknown ({reason})"),
        }
    }
}

impl MarketplaceState {
    pub fn describe(&self) -> String {
        match self {
            Self::Missing => "marketplace: not added".to_owned(),
            Self::Added => "marketplace: added".to_owned(),
            Self::Elsewhere { source } => {
                format!("marketplace: one named {MARKETPLACE_NAME} is added from {source}")
            }
            Self::Unknown { reason } => format!("marketplace: unknown ({reason})"),
        }
    }
}

impl ClaudeCodeReport {
    /// Set up but for the version: some plugin is of another version than `version`, and
    /// the plugin files may be too. What an update of the app leaves until install runs
    /// again.
    pub fn is_outdated(&self, version: &str) -> bool {
        fn installed(dir: &DirReport) -> Option<&InstalledPlugin> {
            match &dir.plugin {
                PluginState::Installed(plugin) => Some(plugin),
                _ => None,
            }
        }
        matches!(
            self.plugin_files,
            Some(FilesState::Current | FilesState::Differ)
        ) && !self.dirs.is_empty()
            && self.dirs.iter().all(|dir| {
                dir.marketplace == MarketplaceState::Added
                    && installed(dir).is_some_and(|plugin| plugin.enabled && plugin.tasket_exists)
            })
            && self
                .dirs
                .iter()
                .any(|dir| installed(dir).is_some_and(|plugin| plugin.version != version))
    }

    /// Whether the client is on this machine, so the app's banner covers it.
    pub fn is_present(&self) -> bool {
        self.claude.is_some()
    }

    /// Claude Code asks before it reads an attachment, and Install can add the rule that
    /// stops it: to a `settings.json` it writes to.
    pub fn lacks_read_rule(&self) -> bool {
        self.read_rules
            .iter()
            .any(|rule| !rule.read_only && !rule.missing().is_empty())
    }

    /// The plugin files are this `tasket`'s, there is a config dir and every dir's plugin
    /// carries its version, is enabled and calls a `tasket` that exists: what `--check`
    /// and the app's banner go by. Install may still have work then: the status line
    /// entry of an earlier install, whose row the plugin leaves out while it draws the
    /// line itself, or the rule for the attachments, without which Claude Code asks
    /// before it reads one.
    pub fn is_set_up(&self, version: &str) -> bool {
        self.plugin_files == Some(FilesState::Current)
            && !self.dirs.is_empty()
            && self.dirs.iter().all(|dir| {
                dir.marketplace == MarketplaceState::Added
                    && matches!(&dir.plugin, PluginState::Installed(plugin) if plugin.is_current(version))
            })
    }
}

impl Report {
    /// The report as lines of text, for the CLI.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![self.tasket.describe()];
        lines.extend(self.claude_code_lines());
        lines.extend(self.codex.lines(&self.home));
        lines
    }

    pub(crate) fn claude_code_lines(&self) -> Vec<String> {
        let home = &self.home;
        let cc = &self.claude_code;
        let mut lines = Vec::new();
        lines.push(match &cc.claude {
            Some(claude) => format!("claude: {}", claude.display()),
            None => "claude: not found on PATH or in ~/.local/bin".to_owned(),
        });
        if let Some(files) = cc.plugin_files {
            lines.push(format!(
                "plugin files in {}: {}",
                tilde(&cc.plugin_dir, home),
                files.describe()
            ));
        }
        if cc.dirs.is_empty() {
            lines.push("no Claude Code config dir: claude has not been run yet".to_owned());
        }
        for dir in &cc.dirs {
            lines.push(format!("{}:", tilde(dir.dir.path(), home)));
            lines.push(format!("  {}", dir.marketplace.describe()));
            lines.push(format!("  {}", dir.plugin.describe(&self.version)));
        }
        for line in &cc.status_lines {
            let Some(found) = line.state.describe() else {
                continue;
            };
            let dirs: Vec<String> = line.dirs.iter().map(|dir| tilde(dir, home)).collect();
            lines.push(format!(
                "{} ({}): {found}",
                tilde(&line.settings, home),
                dirs.join(", ")
            ));
        }
        let is_kept = cc
            .status_lines
            .iter()
            .any(|line| matches!(line.state, StatusLineState::Kept { .. }));
        if let (Some(_), Some(tasket), false) = (&cc.claude, self.tasket.path(), is_kept) {
            lines.push(format!(
                "the plugin draws the agent's line; where Claude Code has no hooks modules \
                 (an older one, or an organization's policy), set `{}` as the statusLine \
                 command by hand, with a `refreshInterval` to keep it current: install \
                 leaves it alone",
                status_line::by_hand(tasket)
            ));
        }
        // A file that cannot be read is said so above, for its status line.
        let readable =
            |rule: &&ReadRuleReport| !matches!(rule.state, ReadRuleState::Unreadable { .. });
        for rule in cc.read_rules.iter().filter(readable) {
            let dirs: Vec<String> = rule.dirs.iter().map(|dir| tilde(dir, home)).collect();
            lines.push(format!(
                "{} ({}): {}",
                tilde(&rule.settings, home),
                dirs.join(", "),
                rule.describe()
            ));
        }
        lines
    }
}

pub fn check(setup: &Setup) -> Report {
    let is_file = |path: &Path| path.is_file();
    let dir = plugin_dir(setup.data_dir);
    // A file that cannot be read counts as out of date: rewriting it reports the error.
    let plugin_files = setup.tasket.path().map(|tasket| {
        plugin::state(&dir, &plugin::render(tasket, setup.version)).unwrap_or(FilesState::Differ)
    });
    let dirs = setup
        .dirs
        .iter()
        .map(|config_dir| DirReport {
            dir: config_dir.clone(),
            marketplace: marketplace_state(setup.claude, config_dir, &dir),
            plugin: plugin_state(setup.claude, config_dir, &is_file),
        })
        .collect();
    let settings = settings_files(setup.dirs, setup.home);
    let status_lines = status_lines(&settings);
    let read_rules = read_rules(&settings, setup.attachments);
    Report {
        home: setup.home.to_path_buf(),
        version: setup.version.to_owned(),
        tasket: setup.tasket.clone(),
        claude_code: ClaudeCodeReport {
            claude: setup.claude.map(|claude| claude.program().to_path_buf()),
            plugin_dir: dir,
            plugin_files,
            dirs,
            status_lines,
            read_rules,
        },
        codex: codex::check(setup.home, setup.codex_home, setup.path_var, &is_file),
    }
}

fn marketplace_state(
    claude: Option<&dyn ClaudeCli>,
    config_dir: &ConfigDir,
    plugin_dir: &Path,
) -> MarketplaceState {
    let Some(claude) = claude else {
        return MarketplaceState::Unknown {
            reason: "claude not found".into(),
        };
    };
    let listed = match claude_cli::marketplaces(claude, config_dir, MARKETPLACE_NAME) {
        Ok(listed) => listed,
        Err(err) => {
            return MarketplaceState::Unknown {
                reason: err.to_string(),
            };
        }
    };
    let Some(ours) = listed.into_iter().next() else {
        return MarketplaceState::Missing;
    };
    match ours.path.or(ours.install_location) {
        Some(source) if identity(&source) == identity(plugin_dir) => MarketplaceState::Added,
        Some(source) => MarketplaceState::Elsewhere {
            source: source.display().to_string(),
        },
        None => MarketplaceState::Elsewhere {
            source: "a source that is not a local dir".into(),
        },
    }
}

fn plugin_state(
    claude: Option<&dyn ClaudeCli>,
    config_dir: &ConfigDir,
    is_file: &dyn Fn(&Path) -> bool,
) -> PluginState {
    let Some(claude) = claude else {
        return PluginState::Unknown {
            reason: "claude not found".into(),
        };
    };
    let listed = match claude_cli::plugins(claude, config_dir, PLUGIN_ID) {
        Ok(listed) => listed,
        Err(err) => {
            return PluginState::Unknown {
                reason: err.to_string(),
            };
        }
    };
    // Install puts the plugin in the user scope; a project's own install is the
    // project's business.
    match listed.into_iter().find(|entry| entry.scope == "user") {
        Some(entry) => PluginState::Installed(installed(entry, is_file)),
        None => PluginState::Missing,
    }
}

fn installed(entry: ListedPlugin, is_file: &dyn Fn(&Path) -> bool) -> InstalledPlugin {
    // A plugin of a marketplace added from a local dir loads in place, from
    // `readFromFolder`, with the version found there.
    let root = entry.read_from_folder.or(entry.install_path);
    let tasket = root.as_deref().and_then(plugin::called_tasket);
    InstalledPlugin {
        version: entry.folder_version.unwrap_or(entry.version),
        enabled: entry.enabled,
        tasket_exists: tasket.as_deref().is_some_and(is_file),
        tasket,
    }
}

/// A `settings.json` and the config dirs that read it.
struct SettingsFile {
    /// The file a write lands in, symlinks followed.
    path: PathBuf,
    dirs: Vec<PathBuf>,
    /// Config dirs found on the computer that read it too and are not among `dirs`,
    /// as when the user gave one dir.
    outside: Vec<PathBuf>,
    /// Empty when the file does not exist.
    text: Result<String, String>,
    /// The file's mode allows no write, as with one in a Nix store.
    read_only: bool,
}

/// One per `settings.json`: dirs whose files are one file through symlinks share it.
fn settings_files(dirs: &[ConfigDir], home: &Path) -> Vec<SettingsFile> {
    let mut files: Vec<(PathBuf, SettingsFile)> = Vec::new();
    for config_dir in dirs {
        let file = config_dir.settings_file();
        let key = identity(&file);
        if let Some((_, known)) = files.iter_mut().find(|(seen, _)| *seen == key) {
            known.dirs.push(config_dir.path().to_path_buf());
            continue;
        }
        let path = resolve_links(&file).unwrap_or(file);
        let text = match fs::read_to_string(&path) {
            Ok(text) => Ok(text),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            Err(err) => Err(err.to_string()),
        };
        let read_only = fs::metadata(&path).is_ok_and(|meta| meta.permissions().readonly());
        files.push((
            key,
            SettingsFile {
                path,
                dirs: vec![config_dir.path().to_path_buf()],
                outside: Vec::new(),
                text,
                read_only,
            },
        ));
    }
    for found in crate::detect_config_dirs(home).unwrap_or_default() {
        // By identity: a dir may be given through a link or by another spelling.
        let dir = identity(found.path());
        if dirs.iter().any(|given| identity(given.path()) == dir) {
            continue;
        }
        let key = identity(&found.settings_file());
        if let Some((_, known)) = files.iter_mut().find(|(seen, _)| *seen == key) {
            known.outside.push(found.path().to_path_buf());
        }
    }
    files.into_iter().map(|(_, file)| file).collect()
}

impl SettingsFile {
    fn member(&self, key: &str) -> Result<Option<Value>, String> {
        json_edit::member(self.text.as_ref().map_err(Clone::clone)?, key)
    }
}

fn status_lines(settings: &[SettingsFile]) -> Vec<StatusLineReport> {
    settings
        .iter()
        .map(|file| {
            let (state, entry) = match file.member(status_line::KEY) {
                Ok(entry) => (status_line::state(entry.as_ref()), entry),
                Err(reason) => (StatusLineState::Unreadable { reason }, None),
            };
            StatusLineReport {
                settings: file.path.clone(),
                dirs: file.dirs.clone(),
                outside: file.outside.clone(),
                state,
                entry,
                read_only: file.read_only,
            }
        })
        .collect()
}

fn read_rules(settings: &[SettingsFile], attachments: &Path) -> Vec<ReadRuleReport> {
    let rules = read_rule::rules(attachments, &real(attachments));
    settings
        .iter()
        .map(|file| ReadRuleReport {
            settings: file.path.clone(),
            dirs: file.dirs.clone(),
            state: match file.member(read_rule::KEY) {
                Ok(permissions) => read_rule::state(permissions.as_ref(), &rules),
                Err(reason) => ReadRuleState::Unreadable { reason },
            },
            read_only: file.read_only,
            rules: rules.clone(),
        })
        .collect()
}

//! Install, and its reverse: the changes a [`Report`] calls for, described before any is
//! made.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::binaries::TasketBinary;
use crate::claude_cli::{self, ClaudeCli};
use crate::codex::{self, ConfigState, Part, ServerState};
use crate::config_dirs::ConfigDir;
use crate::files::write_atomic;
use crate::plugin::{self, FilesState, MARKETPLACE_NAME, PLUGIN_ID};
use crate::read_rule::{self, ReadRuleState};
use crate::report::{DirReport, MarketplaceState, PluginState, Report};
use crate::status_line::{self, StatusLineState};
use crate::{InstallError, Result, json_edit, tilde};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// In the order they are applied.
    pub changes: Vec<Change>,
    /// What the plan leaves alone, and why.
    pub skipped: Vec<Skip>,
    /// Takes Tasket out, from [`removal`] or [`codex_removal`].
    pub removes: bool,
    pub integration: Integration,
}

/// The client a plan sets Tasket up in, or takes it out of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Integration {
    #[default]
    ClaudeCode,
    Codex,
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Change {
    /// Writes the plugin's marketplace to `dir`, calling `tasket`.
    WritePluginFiles {
        dir: PathBuf,
        tasket: PathBuf,
        version: String,
    },
    AddMarketplace {
        config_dir: ConfigDir,
        source: PathBuf,
    },
    InstallPlugin {
        config_dir: ConfigDir,
    },
    /// Refreshes the marketplace and updates the plugin, also when only the `tasket`
    /// path changed.
    UpdatePlugin {
        config_dir: ConfigDir,
        from: String,
        to: String,
    },
    EnablePlugin {
        config_dir: ConfigDir,
    },
    UninstallPlugin {
        config_dir: ConfigDir,
    },
    RemoveMarketplace {
        config_dir: ConfigDir,
    },
    /// Removes Tasket's `statusLine` entry of a `settings.json`: `old` is the entry the
    /// check saw, so one changed since then stays.
    RemoveStatusLine {
        settings: PathBuf,
        dirs: Vec<PathBuf>,
        old: Value,
    },
    /// Adds `rules` to the `permissions.allow` of a `settings.json`, so Claude Code reads
    /// attachments without asking.
    AllowReading {
        settings: PathBuf,
        dirs: Vec<PathBuf>,
        rules: Vec<String>,
    },
    /// Takes `rules` out of the `permissions.allow` again.
    RemoveReadRule {
        settings: PathBuf,
        dirs: Vec<PathBuf>,
        rules: Vec<String>,
    },
    /// Removes the marketplace dir with the plugin's files.
    RemovePluginFiles {
        dir: PathBuf,
    },
    /// Puts Tasket's MCP server and hooks in Codex's `config.toml`, calling `tasket`:
    /// `add` and `mend` are what the check found missing and what it found to differ.
    EditCodexConfig {
        config: PathBuf,
        tasket: PathBuf,
        add: Vec<Part>,
        mend: Vec<Part>,
    },
    /// Takes Tasket's MCP server and hooks out of Codex's `config.toml`.
    RemoveFromCodexConfig {
        config: PathBuf,
        parts: Vec<Part>,
    },
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Skip {
    /// No lasting `tasket` for the files to call: nothing is installed.
    NoTasket(TasketBinary),
    /// No `claude` to install or uninstall the plugin with.
    NoClaude,
    /// No Claude Code config dir: `claude` has not been run yet.
    NoConfigDir,
    /// The plugin's state in a config dir could not be read.
    Unknown {
        config_dir: ConfigDir,
        reason: String,
    },
    /// A marketplace named `tasket` comes from elsewhere; Install does not remove it.
    MarketplaceElsewhere {
        config_dir: ConfigDir,
        source: String,
    },
    /// The status line entry of an earlier install, in a `settings.json` that is
    /// read-only.
    StatusLineLeft {
        settings: PathBuf,
    },
    SettingsUnreadable {
        settings: PathBuf,
        reason: String,
    },
    /// The rule for the attachments is not added to a `settings.json`, or not taken out
    /// of it: its `permissions` are not what Claude Code reads there, or the file is
    /// read-only.
    ReadRuleLeft {
        settings: PathBuf,
        reason: String,
    },
    /// No Codex home: Codex has not run yet.
    NoCodexHome {
        home: PathBuf,
    },
    CodexConfigUnreadable {
        config: PathBuf,
        reason: String,
    },
    /// An MCP server named `tasket` that runs something else.
    CodexServerTaken {
        config: PathBuf,
        command: String,
    },
}

#[derive(Debug, thiserror::Error)]
#[error("{error}")]
pub struct ApplyError {
    /// How many changes were made before the failing one.
    pub done: usize,
    pub error: InstallError,
}

/// A change that failed and that Tasket is set up without: the plan's other changes were
/// made all the same, and the next plan holds it again.
#[derive(Debug, thiserror::Error)]
#[error("{what}: {error}")]
pub struct Unmade {
    /// Its place in [`Plan::changes`].
    pub at: usize,
    /// What was not done, and what that leaves.
    pub what: &'static str,
    pub error: InstallError,
}

pub fn plan(report: &Report) -> Plan {
    let mut plan = Plan::default();
    let Some(tasket) = report.tasket.path() else {
        plan.skipped.push(Skip::NoTasket(report.tasket.clone()));
        return plan;
    };
    let cc = &report.claude_code;
    if cc.claude.is_none() {
        plan.skipped.push(Skip::NoClaude);
    } else if cc.dirs.is_empty() {
        plan.skipped.push(Skip::NoConfigDir);
    } else {
        if cc.plugin_files != Some(FilesState::Current) {
            plan.changes.push(Change::WritePluginFiles {
                dir: cc.plugin_dir.clone(),
                tasket: tasket.to_path_buf(),
                version: report.version.clone(),
            });
        }
        for dir in &cc.dirs {
            plugin_changes(dir, report, tasket, &mut plan);
        }
    }
    // The plugin's module draws the line, so the entry an earlier install wrote goes:
    // only from a file whose config dirs all get the plugin, those outside this report
    // included, as without it nothing else would draw the line there.
    let plugin_goes_in = cc.claude.is_some() && !cc.dirs.is_empty();
    let skipped = plan.skipped.iter().filter_map(|skip| match skip {
        Skip::Unknown { config_dir, .. } | Skip::MarketplaceElsewhere { config_dir, .. } => {
            Some(config_dir.path().to_path_buf())
        }
        _ => None,
    });
    // A plugin whose entry cannot be read is one Install does not mend.
    let unreadable = cc.dirs.iter().filter_map(|dir| match &dir.plugin {
        PluginState::Installed(plugin) if plugin.tasket.is_none() => {
            Some(dir.dir.path().to_path_buf())
        }
        _ => None,
    });
    let left_out: Vec<PathBuf> = skipped.chain(unreadable).collect();
    for line in &cc.status_lines {
        let plugin_goes_in = plugin_goes_in
            && line.outside.is_empty()
            && !line.dirs.iter().any(|dir| left_out.contains(dir));
        match (&line.state, &line.entry) {
            (StatusLineState::Unreadable { reason }, _) => {
                plan.skipped.push(Skip::SettingsUnreadable {
                    settings: line.settings.clone(),
                    reason: reason.clone(),
                });
            }
            // The plugin leaves the entry's row out, so nothing is amiss while it stays.
            (StatusLineState::Old { .. }, Some(_)) if plugin_goes_in && line.read_only => {
                plan.skipped.push(Skip::StatusLineLeft {
                    settings: line.settings.clone(),
                });
            }
            (StatusLineState::Old { .. }, Some(entry)) if plugin_goes_in => {
                plan.changes.push(Change::RemoveStatusLine {
                    settings: line.settings.clone(),
                    dirs: line.dirs.clone(),
                    old: entry.clone(),
                });
            }
            _ => {}
        }
    }
    // After the status lines: Tasket works without the rules, so all else is done
    // before a write of theirs can fail.
    for rule in &cc.read_rules {
        if let ReadRuleState::Malformed { reason } = &rule.state {
            plan.skipped.push(Skip::ReadRuleLeft {
                settings: rule.settings.clone(),
                reason: reason.clone(),
            });
            continue;
        }
        // None also for a file that cannot be read: it is listed above, for its status line.
        let missing = rule.missing();
        if missing.is_empty() {
            continue;
        }
        if rule.read_only {
            // A write would fail at every install, with all else set up.
            plan.skipped.push(Skip::ReadRuleLeft {
                settings: rule.settings.clone(),
                reason: format!(
                    "the file is read-only; allow `{}` where it is made",
                    missing.join("`, `")
                ),
            });
            continue;
        }
        plan.changes.push(Change::AllowReading {
            settings: rule.settings.clone(),
            dirs: rule.dirs.clone(),
            rules: missing,
        });
    }
    plan
}

/// What takes Tasket out of Claude Code: the plugin and its marketplace from each config
/// dir, Tasket's status line, the rule for the attachments, and the plugin's files.
/// Another tool's status line and a marketplace named `tasket` from elsewhere are not
/// Tasket's and stay.
///
/// The report covers every config dir: they share the plugin's files, and may share a
/// `settings.json` through a symlink. The files stay while a dir is left alone.
pub fn removal(report: &Report) -> Plan {
    let mut plan = Plan {
        removes: true,
        ..Plan::default()
    };
    let cc = &report.claude_code;
    if cc.claude.is_none() {
        if !cc.dirs.is_empty() {
            plan.skipped.push(Skip::NoClaude);
        }
    } else {
        for dir in &cc.dirs {
            let config_dir = &dir.dir;
            let reason = match (&dir.marketplace, &dir.plugin) {
                (MarketplaceState::Elsewhere { .. }, _) => continue,
                (MarketplaceState::Unknown { reason }, _)
                | (_, PluginState::Unknown { reason }) => reason,
                (marketplace, plugin) => {
                    if matches!(plugin, PluginState::Installed(_)) {
                        plan.changes.push(Change::UninstallPlugin {
                            config_dir: config_dir.clone(),
                        });
                    }
                    if *marketplace == MarketplaceState::Added {
                        plan.changes.push(Change::RemoveMarketplace {
                            config_dir: config_dir.clone(),
                        });
                    }
                    continue;
                }
            };
            plan.skipped.push(Skip::Unknown {
                config_dir: config_dir.clone(),
                reason: reason.clone(),
            });
        }
    }
    for line in &cc.status_lines {
        match (&line.state, &line.entry) {
            (state, Some(entry)) if state.is_tasket() => {
                plan.changes.push(Change::RemoveStatusLine {
                    settings: line.settings.clone(),
                    dirs: line.dirs.clone(),
                    old: entry.clone(),
                });
            }
            (StatusLineState::Unreadable { reason }, _) => {
                plan.skipped.push(Skip::SettingsUnreadable {
                    settings: line.settings.clone(),
                    reason: reason.clone(),
                });
            }
            _ => {}
        }
    }
    let dir_left = plan
        .skipped
        .iter()
        .any(|skip| matches!(skip, Skip::NoClaude | Skip::Unknown { .. }));
    // The check compares the files only against a lasting tasket, so the dir is looked at.
    if !dir_left && cc.plugin_dir.exists() {
        plan.changes.push(Change::RemovePluginFiles {
            dir: cc.plugin_dir.clone(),
        });
    }
    // Last, as in the install: a rule that stays behind keeps nothing of Tasket running.
    for rule in &cc.read_rules {
        let there = match &rule.state {
            ReadRuleState::SetUp => rule.rules.clone(),
            ReadRuleState::Partly { there, .. } => vec![there.clone()],
            _ => continue,
        };
        if rule.read_only {
            plan.skipped.push(Skip::ReadRuleLeft {
                settings: rule.settings.clone(),
                reason: format!(
                    "the file is read-only; take `{}` out where it is made",
                    there.join("`, `")
                ),
            });
            continue;
        }
        plan.changes.push(Change::RemoveReadRule {
            settings: rule.settings.clone(),
            dirs: rule.dirs.clone(),
            rules: there,
        });
    }
    plan
}

/// What Install changes in Codex's config: one edit, which adds what is missing and mends
/// what differs.
pub fn codex_plan(report: &Report) -> Plan {
    let mut plan = Plan {
        integration: Integration::Codex,
        ..Plan::default()
    };
    let Some(tasket) = report.tasket.path() else {
        plan.skipped.push(Skip::NoTasket(report.tasket.clone()));
        return plan;
    };
    let codex = &report.codex;
    let config = codex.config_path();
    match &codex.config {
        ConfigState::NoHome => plan.skipped.push(Skip::NoCodexHome {
            home: codex.home.clone(),
        }),
        ConfigState::Unreadable { reason, .. } => plan.skipped.push(Skip::CodexConfigUnreadable {
            config,
            reason: reason.clone(),
        }),
        ConfigState::Read {
            server: ServerState::Taken { command },
            ..
        } => plan.skipped.push(Skip::CodexServerTaken {
            config,
            command: command.clone(),
        }),
        ConfigState::Read { .. } => {
            let (add, mend) = codex.install_parts(tasket);
            if !add.is_empty() || !mend.is_empty() {
                plan.changes.push(Change::EditCodexConfig {
                    config,
                    tasket: tasket.to_path_buf(),
                    add,
                    mend,
                });
            }
        }
    }
    plan
}

/// What takes Tasket out of Codex: its MCP server and hooks. An MCP server named
/// `tasket` that runs something else is not Tasket's and stays, and so does a config that
/// cannot be read, which holds part of Tasket only when it names it.
pub fn codex_removal(report: &Report) -> Plan {
    let mut plan = Plan {
        removes: true,
        integration: Integration::Codex,
        ..Plan::default()
    };
    let codex = &report.codex;
    let config = codex.config_path();
    if let ConfigState::Unreadable {
        reason,
        mentions_tasket,
    } = &codex.config
    {
        if *mentions_tasket {
            plan.skipped.push(Skip::CodexConfigUnreadable {
                config,
                reason: reason.clone(),
            });
        }
        return plan;
    }
    let parts = codex.removal_parts();
    if !parts.is_empty() {
        plan.changes
            .push(Change::RemoveFromCodexConfig { config, parts });
    }
    plan
}

fn plugin_changes(dir: &DirReport, report: &Report, tasket: &Path, plan: &mut Plan) {
    let config_dir = &dir.dir;
    let skip_unknown = |reason: &String| Skip::Unknown {
        config_dir: config_dir.clone(),
        reason: reason.clone(),
    };
    let add = match &dir.marketplace {
        MarketplaceState::Unknown { reason } => {
            plan.skipped.push(skip_unknown(reason));
            return;
        }
        MarketplaceState::Elsewhere { source } => {
            plan.skipped.push(Skip::MarketplaceElsewhere {
                config_dir: config_dir.clone(),
                source: source.clone(),
            });
            return;
        }
        MarketplaceState::Missing => true,
        MarketplaceState::Added => false,
    };
    let mut changes = Vec::new();
    if add {
        changes.push(Change::AddMarketplace {
            config_dir: config_dir.clone(),
            source: report.claude_code.plugin_dir.clone(),
        });
    }
    match &dir.plugin {
        PluginState::Unknown { reason } => {
            plan.skipped.push(skip_unknown(reason));
            return;
        }
        PluginState::Missing => changes.push(Change::InstallPlugin {
            config_dir: config_dir.clone(),
        }),
        PluginState::Installed(installed) => {
            // An entry that cannot be read is no reason to update: the update would not
            // make it readable, and every install would repeat it.
            let moved = installed
                .tasket
                .as_deref()
                .is_some_and(|called| called != tasket);
            if installed.version != report.version || moved {
                changes.push(Change::UpdatePlugin {
                    config_dir: config_dir.clone(),
                    from: installed.version.clone(),
                    to: report.version.clone(),
                });
            }
            if !installed.enabled {
                changes.push(Change::EnablePlugin {
                    config_dir: config_dir.clone(),
                });
            }
        }
    }
    plan.changes.extend(changes);
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// It adds or rewrites a Codex hook, which Codex runs only once the user trusts it.
    pub fn changes_codex_hooks(&self) -> bool {
        self.changes.iter().any(|change| {
            matches!(change, Change::EditCodexConfig { add, mend, .. }
                if add.iter().chain(mend).any(|part| matches!(part, Part::Hook(_))))
        })
    }

    /// Why Tasket stays not set up once the plan is applied, as far as can be told before:
    /// a part it leaves alone, or nothing to change while `report` finds it not set up.
    /// For a removal: why part of Tasket stays.
    pub fn shortfall(&self, report: &Report) -> Option<&'static str> {
        let blocked = self
            .skipped
            .iter()
            .any(|skip| skip.is_blocking(self.removes));
        if self.removes {
            return blocked.then_some("Tasket is not removed from what is left alone");
        }
        let set_up = match self.integration {
            Integration::ClaudeCode => report.claude_code.is_set_up(&report.version),
            Integration::Codex => report.codex.is_set_up(),
        };
        if blocked {
            Some("Tasket is not set up for what is left alone")
        } else if self
            .changes
            .iter()
            .all(|change| self.optional(change).is_some())
            && !set_up
        {
            // Such as a plugin whose MCP entry cannot be read: reinstalling does not mend it.
            Some("Tasket is not set up in a way Install does not mend; see tasket install --check")
        } else {
            None
        }
    }

    /// What a change of this plan leaves when it fails, if Tasket is set up without it.
    /// An earlier install's status line that stays while Tasket goes in is such a one:
    /// the plugin's module leaves its row out.
    fn optional(&self, change: &Change) -> Option<&'static str> {
        match change {
            Change::RemoveStatusLine { .. } if !self.removes => Some(
                "the status line entry of an earlier install was not removed; the plugin \
                 draws the line and leaves that entry's row out",
            ),
            _ => change.optional(),
        }
    }

    /// Applies the changes in order and stops at the first that fails, unless Tasket is
    /// set up without it: that one is returned as unmade, and the rest goes on.
    pub fn apply(
        &self,
        claude: Option<&dyn ClaudeCli>,
    ) -> std::result::Result<Vec<Unmade>, ApplyError> {
        let mut unmade = Vec::new();
        for (at, change) in self.changes.iter().enumerate() {
            let Err(error) = change.apply(claude) else {
                continue;
            };
            match self.optional(change) {
                Some(what) => unmade.push(Unmade { at, what, error }),
                None => {
                    return Err(ApplyError {
                        done: at - unmade.len(),
                        error,
                    });
                }
            }
        }
        Ok(unmade)
    }
}

impl Change {
    /// One line for the user to confirm, with the `claude` commands it runs as they
    /// would be typed, `CLAUDE_CONFIG_DIR` included.
    pub fn describe(&self, home: &Path) -> String {
        let commands = |config_dir: &ConfigDir| {
            self.claude_args()
                .iter()
                .map(|args| {
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    format!("`{}`", claude_cli::shown(config_dir, &args))
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        match self {
            Self::WritePluginFiles {
                dir,
                tasket,
                version,
            } => format!(
                "write the Claude Code plugin {version} to {}, calling {}",
                tilde(dir, home),
                tasket.display()
            ),
            Self::AddMarketplace { config_dir, .. } => format!(
                "{}: add the plugin's marketplace: {}",
                tilde(config_dir.path(), home),
                commands(config_dir)
            ),
            Self::InstallPlugin { config_dir } => format!(
                "{}: install the plugin: {}",
                tilde(config_dir.path(), home),
                commands(config_dir)
            ),
            Self::UpdatePlugin {
                config_dir,
                from,
                to,
            } => {
                let what = if from == to {
                    format!("refresh the plugin {to} for the new tasket path")
                } else {
                    format!("update the plugin {from} to {to}")
                };
                format!(
                    "{}: {what}: {}",
                    tilde(config_dir.path(), home),
                    commands(config_dir)
                )
            }
            Self::EnablePlugin { config_dir } => format!(
                "{}: enable the plugin: {}",
                tilde(config_dir.path(), home),
                commands(config_dir)
            ),
            Self::UninstallPlugin { config_dir } => format!(
                "{}: uninstall the plugin: {}",
                tilde(config_dir.path(), home),
                commands(config_dir)
            ),
            Self::RemoveMarketplace { config_dir } => format!(
                "{}: remove the plugin's marketplace: {}",
                tilde(config_dir.path(), home),
                commands(config_dir)
            ),
            Self::RemoveStatusLine { settings, dirs, .. } => {
                let dirs: Vec<String> = dirs.iter().map(|dir| tilde(dir, home)).collect();
                format!(
                    "{} ({}): remove Tasket's status line",
                    tilde(settings, home),
                    dirs.join(", ")
                )
            }
            Self::AllowReading {
                settings,
                dirs,
                rules,
            } => {
                let dirs: Vec<String> = dirs.iter().map(|dir| tilde(dir, home)).collect();
                format!(
                    "{} ({}): let Claude Code read attachments without asking: allow `{}`",
                    tilde(settings, home),
                    dirs.join(", "),
                    rules.join("`, `")
                )
            }
            Self::RemoveReadRule {
                settings,
                dirs,
                rules,
            } => {
                let dirs: Vec<String> = dirs.iter().map(|dir| tilde(dir, home)).collect();
                format!(
                    "{} ({}): remove the rule for reading attachments, `{}`",
                    tilde(settings, home),
                    dirs.join(", "),
                    rules.join("`, `")
                )
            }
            Self::RemovePluginFiles { dir } => {
                format!(
                    "remove the Claude Code plugin's files in {}",
                    tilde(dir, home)
                )
            }
            Self::EditCodexConfig {
                config,
                tasket,
                add,
                mend,
            } => format!(
                "{}: {}, calling {}",
                tilde(config, home),
                codex::describe_parts(&[("add", add), ("update", mend)]),
                tasket.display()
            ),
            Self::RemoveFromCodexConfig { config, parts } => format!(
                "{}: {}",
                tilde(config, home),
                codex::describe_parts(&[("remove", parts)])
            ),
        }
    }

    pub fn apply(&self, claude: Option<&dyn ClaudeCli>) -> Result<()> {
        match self {
            Self::WritePluginFiles {
                dir,
                tasket,
                version,
            } => plugin::write(dir, &plugin::render(tasket, version)),
            Self::RemoveStatusLine { settings, old, .. } => remove_status_line(settings, old),
            Self::AllowReading {
                settings, rules, ..
            } => rewrite(settings, |text| read_rule::add(text, rules)),
            Self::RemoveReadRule {
                settings, rules, ..
            } => rewrite(settings, |text| read_rule::remove(text, rules)),
            Self::RemovePluginFiles { dir } => match fs::remove_dir_all(dir) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => Err(crate::io_error(dir)(err)),
                _ => Ok(()),
            },
            Self::EditCodexConfig { config, tasket, .. } => {
                codex::edit(config, |doc| codex::install(doc, tasket))
            }
            Self::RemoveFromCodexConfig { config, .. } => codex::edit(config, codex::remove),
            Self::AddMarketplace { config_dir, .. }
            | Self::InstallPlugin { config_dir }
            | Self::UpdatePlugin { config_dir, .. }
            | Self::EnablePlugin { config_dir }
            | Self::UninstallPlugin { config_dir }
            | Self::RemoveMarketplace { config_dir } => {
                let claude = claude.ok_or(InstallError::NoClaude)?;
                for args in self.claude_args() {
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    claude.run(config_dir, &args)?;
                }
                Ok(())
            }
        }
    }

    /// For a change Tasket is set up without: what is not done when it fails. A plan of
    /// nothing else mends nothing, and its failure does not end an install.
    fn optional(&self) -> Option<&'static str> {
        match self {
            Self::AllowReading { .. } => Some(
                "the rule for reading attachments was not added, so Claude Code asks before \
                 it reads one",
            ),
            _ => None,
        }
    }

    /// The `claude` commands this change runs, without the program name. All target
    /// the user scope, where the check looks.
    fn claude_args(&self) -> Vec<Vec<String>> {
        let args = |args: &[&str]| args.iter().map(|arg| (*arg).to_owned()).collect();
        match self {
            Self::AddMarketplace { source, .. } => vec![{
                let mut add: Vec<String> = args(&["plugin", "marketplace", "add"]);
                add.push(source.to_string_lossy().into_owned());
                add.extend(args(&["--scope", "user"]));
                add
            }],
            Self::InstallPlugin { .. } => {
                vec![args(&["plugin", "install", PLUGIN_ID, "--scope", "user"])]
            }
            Self::UpdatePlugin { .. } => vec![
                args(&["plugin", "marketplace", "update", MARKETPLACE_NAME]),
                args(&["plugin", "update", PLUGIN_ID, "--scope", "user"]),
            ],
            Self::EnablePlugin { .. } => {
                vec![args(&["plugin", "enable", PLUGIN_ID, "--scope", "user"])]
            }
            Self::UninstallPlugin { .. } => {
                vec![args(&["plugin", "uninstall", PLUGIN_ID, "--scope", "user"])]
            }
            // With --scope it only drops the declaration and the marketplace stays known.
            Self::RemoveMarketplace { .. } => {
                vec![args(&["plugin", "marketplace", "remove", MARKETPLACE_NAME])]
            }
            Self::WritePluginFiles { .. }
            | Self::RemoveStatusLine { .. }
            | Self::AllowReading { .. }
            | Self::RemoveReadRule { .. }
            | Self::RemovePluginFiles { .. }
            | Self::EditCodexConfig { .. }
            | Self::RemoveFromCodexConfig { .. } => Vec::new(),
        }
    }
}

impl Skip {
    /// Whether it leaves part of Tasket not set up, or with `removes`, not taken out.
    /// Tasket works without the rule for the attachments and beside the status line entry
    /// of an earlier install, as in [`crate::ClaudeCodeReport::is_set_up`]; a
    /// `settings.json` that cannot be read holds only those two for an install, while a
    /// removal cannot tell what of Tasket's stays in it.
    pub fn is_blocking(&self, removes: bool) -> bool {
        match self {
            Self::StatusLineLeft { .. } | Self::ReadRuleLeft { .. } => false,
            Self::SettingsUnreadable { .. } => removes,
            _ => true,
        }
    }

    pub fn describe(&self, home: &Path) -> String {
        match self {
            Self::NoTasket(tasket) => format!("nothing installed: {}", tasket.describe()),
            Self::NoClaude => "plugin: claude was not found on PATH or in ~/.local/bin".to_owned(),
            Self::NoConfigDir => {
                "plugin: no Claude Code config dir; run claude once, or give one".to_owned()
            }
            Self::Unknown { config_dir, reason } => format!(
                "{}: plugin left alone, its state is unknown: {reason}",
                tilde(config_dir.path(), home)
            ),
            Self::MarketplaceElsewhere { config_dir, source } => format!(
                "{}: plugin left alone: a marketplace named {MARKETPLACE_NAME} is already added \
                 from {source}; remove it with `{}` and install again",
                tilde(config_dir.path(), home),
                claude_cli::shown(
                    config_dir,
                    &["plugin", "marketplace", "remove", MARKETPLACE_NAME]
                )
            ),
            Self::StatusLineLeft { settings } => format!(
                "{}: status line of an earlier install left alone: the file is read-only; \
                 take `statusLine` out where it is made",
                tilde(settings, home)
            ),
            Self::SettingsUnreadable { settings, reason } => {
                format!("{}: left alone: {reason}", tilde(settings, home))
            }
            Self::ReadRuleLeft { settings, reason } => format!(
                "{}: rule for reading attachments left alone: {reason}",
                tilde(settings, home)
            ),
            Self::NoCodexHome { home: dir } => format!(
                "Codex: no {}; run codex once, then install again",
                tilde(dir, home)
            ),
            Self::CodexConfigUnreadable { config, reason } => {
                format!("{}: left alone: {reason}", tilde(config, home))
            }
            Self::CodexServerTaken { config, command } => format!(
                "{}: left alone: its MCP server named tasket runs `{command}`; rename that one \
                 and install again",
                tilde(config, home)
            ),
        }
    }
}

/// Removes the entry, if it is still `old`.
fn remove_status_line(settings: &Path, old: &Value) -> Result<()> {
    rewrite(settings, |text| {
        if json_edit::member(text, status_line::KEY)?.as_ref() != Some(old) {
            return Err("the status line changed since the check; check again".into());
        }
        json_edit::remove_member(text, status_line::KEY)
    })
}

/// Writes the settings file as `edit` makes it from its text, which is empty when there
/// is no file yet. A file `edit` leaves as it is, is not written.
fn rewrite(
    settings: &Path,
    edit: impl FnOnce(&str) -> std::result::Result<String, String>,
) -> Result<()> {
    let text = match fs::read_to_string(settings) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(source) => {
            return Err(InstallError::Io {
                path: settings.to_path_buf(),
                source,
            });
        }
    };
    let edited = edit(&text).map_err(|reason| InstallError::Settings {
        path: settings.to_path_buf(),
        reason,
    })?;
    if edited == text {
        return Ok(());
    }
    write_atomic(settings, edited.as_bytes()).map_err(crate::io_error(settings))
}

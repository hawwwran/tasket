//! Codex: Tasket's MCP server and hooks in Codex's `config.toml` (plan section 10; Phase 0
//! results, spike 4). [`check`] reads what is there; [`install`] and [`remove`] edit the
//! document, keeping the user's comments, layout and entries.
//!
//! Codex keeps whether the user trusts a hook under the hook's place: its event, its
//! group's index and its own index. So Install adds Tasket's hook in a group after the
//! user's and mends one of Tasket's where it is, which leaves the user's hooks in their
//! places. Taking one of Tasket's out, a second one or on Uninstall, moves the hooks after
//! it up, and Codex asks the user to trust those again. Codex asks the user to trust a
//! hook that is new or changed before it runs it; Tasket never answers for the user.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, TableLike, Value};

use crate::binaries::{is_tasket, program_path, resolve_codex, shell_program_path};
use crate::files::write_atomic;
use crate::{InstallError, shell, tilde};

/// Points at Codex's home when it is not `~/.codex`.
pub const HOME_ENV: &str = "CODEX_HOME";
const CONFIG: &str = "config.toml";
/// The MCP server's name, under which Codex lists Tasket's tools.
const SERVER: &str = "tasket";
/// Above each table Install adds, for whoever reads the file.
const MARK: &str = "\n# Tasket's: `tasket uninstall codex` takes it out.\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEvent {
    SessionStart,
    UserPromptSubmit,
    Stop,
    SessionEnd,
}

impl HookEvent {
    pub const ALL: [Self; 4] = [
        Self::SessionStart,
        Self::UserPromptSubmit,
        Self::Stop,
        Self::SessionEnd,
    ];

    /// Its key under `[hooks]`.
    pub fn key(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::Stop => "Stop",
            Self::SessionEnd => "SessionEnd",
        }
    }

    /// The event as `tasket hook` names it.
    fn arg(self) -> &'static str {
        match self {
            Self::SessionStart => "session-start",
            Self::UserPromptSubmit => "user-prompt-submit",
            Self::Stop => "stop",
            Self::SessionEnd => "session-end",
        }
    }

    /// Seconds Codex waits for the hook; session start may have to start the server.
    fn timeout(self) -> i64 {
        match self {
            Self::SessionStart => 30,
            Self::UserPromptSubmit | Self::Stop | Self::SessionEnd => 10,
        }
    }
}

/// A part of Tasket in Codex's config, as a change names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Server,
    Hook(HookEvent),
}

impl Part {
    fn describe(self) -> String {
        match self {
            Self::Server => format!("the MCP server `{SERVER}`"),
            Self::Hook(event) => format!("the {} hook", event.key()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodexReport {
    /// `None` when `codex` was not found. Install does not need it, only its config.
    pub codex: Option<PathBuf>,
    /// `$CODEX_HOME`, by default `~/.codex`.
    pub home: PathBuf,
    pub config: ConfigState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConfigState {
    /// No Codex home: Codex has not run, and Install does not make one for it.
    NoHome,
    /// `config.toml` cannot be read, or not as Codex's config; Install leaves it alone.
    Unreadable {
        reason: String,
        /// Its text names `tasket`, or it could not be read at all: Tasket's entries may
        /// be in it. Uninstall leaves only such a config as part of Tasket left behind.
        mentions_tasket: bool,
    },
    Read {
        server: ServerState,
        /// One per [`HookEvent::ALL`], in that order.
        hooks: Vec<(HookEvent, HookState)>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ServerState {
    Missing,
    Tasket(Entry),
    /// An MCP server named `tasket` that runs something else; Install leaves it alone.
    Taken {
        command: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum HookState {
    Missing,
    /// Tasket's hooks for the event. More than one when it is there twice, which would
    /// hand over two tasks at one Stop.
    Tasket(Vec<Entry>),
}

/// One of Tasket's entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The `tasket` it runs.
    pub tasket: PathBuf,
    pub exists: bool,
    /// Set as Install writes it, the `tasket` path aside.
    pub as_written: bool,
    /// As written: the MCP server's program, a hook's command line. Install rewrites one
    /// that differs from its own, which for a hook means Codex asks to trust it again.
    pub command: String,
}

impl Entry {
    fn works(&self) -> bool {
        self.exists && self.as_written
    }

    fn describe(&self) -> String {
        let mut text = format!("calls {}", self.tasket.display());
        if !self.exists {
            text.push_str(", which does not exist");
        }
        if !self.as_written {
            text.push_str(", not as tasket install writes it");
        }
        text
    }
}

impl HookState {
    fn describe(&self) -> String {
        match self {
            Self::Missing => "not added".to_owned(),
            Self::Tasket(entries) => match entries.as_slice() {
                [entry] => entry.describe(),
                [first, ..] => {
                    format!("in {} times; the first {}", entries.len(), first.describe())
                }
                [] => "not added".to_owned(),
            },
        }
    }
}

impl CodexReport {
    pub fn config_path(&self) -> PathBuf {
        self.home.join(CONFIG)
    }

    /// Codex has run on this machine, so it has a home to install into and the app's
    /// banner covers it. A `codex` that never ran has none yet.
    pub fn is_present(&self) -> bool {
        self.config != ConfigState::NoHome
    }

    /// The MCP server and each hook are Tasket's, once, as Install writes them and calling
    /// a `tasket` that exists. Whether the user trusts the hooks only Codex knows.
    pub fn is_set_up(&self) -> bool {
        let ConfigState::Read { server, hooks } = &self.config else {
            return false;
        };
        matches!(server, ServerState::Tasket(entry) if entry.works())
            && hooks.iter().all(|(_, hook)| {
                matches!(hook, HookState::Tasket(entries)
                    if matches!(entries.as_slice(), [entry] if entry.works()))
            })
    }

    /// Not set up, while each part is Tasket's and calls a `tasket` that exists: what
    /// another `tasket` wrote, such as an older one. A part the user took out is missing,
    /// not outdated.
    pub fn is_outdated(&self) -> bool {
        let ConfigState::Read { server, hooks } = &self.config else {
            return false;
        };
        !self.is_set_up()
            && matches!(server, ServerState::Tasket(entry) if entry.exists)
            && hooks.iter().all(|(_, hook)| {
                matches!(hook, HookState::Tasket(entries) if entries.iter().all(|entry| entry.exists))
            })
    }

    /// What is set up, as lines of text.
    pub fn lines(&self, home: &Path) -> Vec<String> {
        let mut lines = vec![match &self.codex {
            Some(codex) => format!("codex: {}", codex.display()),
            None => "codex: not found on PATH or in ~/.local/bin".to_owned(),
        }];
        let config = tilde(&self.config_path(), home);
        match &self.config {
            ConfigState::NoHome => lines.push(format!(
                "no Codex home ({}): codex has not been run yet",
                tilde(&self.home, home)
            )),
            ConfigState::Unreadable { reason, .. } => {
                lines.push(format!("{config}: cannot be read: {reason}"));
            }
            ConfigState::Read { server, hooks } => {
                lines.push(format!("{config}:"));
                let server = match server {
                    ServerState::Missing => "not added".to_owned(),
                    ServerState::Tasket(entry) => entry.describe(),
                    ServerState::Taken { command } => format!("another's, runs `{command}`"),
                };
                lines.push(format!("  MCP server {SERVER}: {server}"));
                for (event, hook) in hooks {
                    lines.push(format!("  {} hook: {}", event.key(), hook.describe()));
                }
                if hooks
                    .iter()
                    .any(|(_, hook)| matches!(hook, HookState::Tasket(_)))
                {
                    lines.push(
                        "  Codex runs a hook that is new or changed once you trust it in its \
                         hook review"
                            .to_owned(),
                    );
                }
            }
        }
        lines
    }

    /// What Install adds and what it mends, for a config it can edit.
    pub(crate) fn install_parts(&self, tasket: &Path) -> (Vec<Part>, Vec<Part>) {
        let (mut add, mut mend) = (Vec::new(), Vec::new());
        let ConfigState::Read { server, hooks } = &self.config else {
            return (add, mend);
        };
        let off = |entry: &Entry, written: &str| !entry.as_written || entry.command != written;
        match server {
            ServerState::Missing => add.push(Part::Server),
            ServerState::Tasket(entry) if off(entry, &tasket.to_string_lossy()) => {
                mend.push(Part::Server);
            }
            ServerState::Tasket(_) | ServerState::Taken { .. } => {}
        }
        for (event, hook) in hooks {
            let written = hook_command(*event, tasket);
            match hook {
                HookState::Missing => add.push(Part::Hook(*event)),
                HookState::Tasket(entries)
                    if entries.len() > 1 || entries.iter().any(|entry| off(entry, &written)) =>
                {
                    mend.push(Part::Hook(*event));
                }
                HookState::Tasket(_) => {}
            }
        }
        (add, mend)
    }

    /// What Uninstall takes out: Tasket's parts, not an MCP server of another's.
    pub(crate) fn removal_parts(&self) -> Vec<Part> {
        let ConfigState::Read { server, hooks } = &self.config else {
            return Vec::new();
        };
        let server = matches!(server, ServerState::Tasket(_)).then_some(Part::Server);
        let hooks = hooks.iter().filter_map(|(event, hook)| {
            matches!(hook, HookState::Tasket(_)).then_some(Part::Hook(*event))
        });
        server.into_iter().chain(hooks).collect()
    }
}

/// "add the MCP server `tasket` and the Stop hook; update the SessionEnd hook".
pub(crate) fn describe_parts(groups: &[(&str, &[Part])]) -> String {
    groups
        .iter()
        .filter(|(_, parts)| !parts.is_empty())
        .map(|(verb, parts)| {
            let names: Vec<String> = parts.iter().map(|part| part.describe()).collect();
            let listed = match names.split_last() {
                Some((last, rest)) if !rest.is_empty() => {
                    format!("{} and {last}", rest.join(", "))
                }
                _ => names.concat(),
            };
            format!("{verb} {listed}")
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub(crate) fn check(
    home: &Path,
    codex_home: Option<&OsStr>,
    path_var: Option<&OsStr>,
    is_file: &dyn Fn(&Path) -> bool,
) -> CodexReport {
    let dir = home_dir(home, codex_home);
    let config = if !dir.is_dir() {
        ConfigState::NoHome
    } else {
        read_state(&dir.join(CONFIG), home, path_var, is_file)
    };
    CodexReport {
        codex: resolve_codex(path_var, home, is_file),
        home: dir,
        config,
    }
}

/// `$CODEX_HOME`, else `~/.codex`.
fn home_dir(home: &Path, codex_home: Option<&OsStr>) -> PathBuf {
    match codex_home.filter(|dir| !dir.is_empty()) {
        Some(dir) => std::path::absolute(dir).unwrap_or_else(|_| PathBuf::from(dir)),
        None => home.join(".codex"),
    }
}

/// What the config holds; none yet holds nothing.
fn read_state(
    config: &Path,
    home: &Path,
    path_var: Option<&OsStr>,
    is_file: &dyn Fn(&Path) -> bool,
) -> ConfigState {
    let text = match fs::read_to_string(config) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            return ConfigState::Unreadable {
                reason: err.to_string(),
                mentions_tasket: true,
            };
        }
    };
    match parse(&text).and_then(|doc| state(&doc, home, path_var, is_file)) {
        Ok((server, hooks)) => ConfigState::Read { server, hooks },
        Err(reason) => ConfigState::Unreadable {
            reason,
            mentions_tasket: names_tasket_entry(&text),
        },
    }
}

/// Whether text that is not TOML may hold Tasket's entries: the MCP server's key in any
/// spelling, or a hook running `tasket hook`. Codex's trust entry for a project at
/// `~/git/tasket` is neither.
fn names_tasket_entry(text: &str) -> bool {
    const FORMS: [&str; 8] = [
        "mcp_servers.tasket",
        "tasket =",
        "tasket=",
        "\"tasket\"",
        "tasket hook",
        "tasket' hook",
        "tasket\" hook",
        "tasket\\\" hook",
    ];
    text.lines()
        .any(|line| FORMS.iter().any(|form| line.contains(form)))
}

fn parse(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>().map_err(|err| {
        let before = err
            .span()
            .and_then(|span| text.get(..span.start))
            .unwrap_or_default();
        let line = before.matches('\n').count() + 1;
        format!("not TOML at line {line}: {}", err.message().trim())
    })
}

/// The server's state and each hook's, or why the config is not Codex's as Tasket reads
/// it.
fn state(
    doc: &DocumentMut,
    home: &Path,
    path_var: Option<&OsStr>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Result<(ServerState, Vec<(HookEvent, HookState)>), String> {
    let server = server_state(doc, path_var, is_file)?;
    let hooks = HookEvent::ALL
        .into_iter()
        .map(|event| {
            let Some(list) = event_list(doc, event)? else {
                return Ok((event, HookState::Missing));
            };
            let entries: Vec<Entry> = tasket_hooks(list, event)?
                .into_iter()
                .map(|found| found.entry(event, home, path_var, is_file))
                .collect();
            let hook = if entries.is_empty() {
                HookState::Missing
            } else {
                HookState::Tasket(entries)
            };
            Ok((event, hook))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((server, hooks))
}

fn server_state(
    doc: &DocumentMut,
    path_var: Option<&OsStr>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Result<ServerState, String> {
    let Some(entry) = server(doc)? else {
        return Ok(ServerState::Missing);
    };
    let command = entry.get("command").and_then(Item::as_str);
    let Some(program) = command.filter(|program| is_tasket(program)) else {
        let shown = command.or_else(|| entry.get("url").and_then(Item::as_str));
        return Ok(ServerState::Taken {
            command: shown.unwrap_or("?").to_owned(),
        });
    };
    // A bare name that is not on `PATH` runs nothing, whatever lies in the current dir.
    let found = program_path(program, path_var, is_file);
    let exists = found.as_deref().is_some_and(is_file);
    let tasket = found.unwrap_or_else(|| program.into());
    let args: Option<Vec<&str>> = entry
        .get("args")
        .and_then(Item::as_array)
        .and_then(|args| args.iter().map(Value::as_str).collect());
    let as_written = args.as_deref() == Some(&["mcp"][..])
        && entry
            .get("default_tools_approval_mode")
            .and_then(Item::as_str)
            == Some("approve")
        && entry.get("enabled").and_then(Item::as_bool) != Some(false);
    Ok(ServerState::Tasket(Entry {
        exists,
        tasket,
        as_written,
        command: program.to_owned(),
    }))
}

fn server(doc: &DocumentMut) -> Result<Option<&dyn TableLike>, String> {
    let Some(servers) = doc.get("mcp_servers") else {
        return Ok(None);
    };
    let servers = servers
        .as_table_like()
        .ok_or("mcp_servers is not a table")?;
    servers
        .get(SERVER)
        .map(|entry| {
            entry
                .as_table_like()
                .ok_or_else(|| format!("mcp_servers.{SERVER} is not a table"))
        })
        .transpose()
}

fn is_tasket_server(entry: &Item) -> bool {
    entry
        .as_table_like()
        .and_then(|entry| entry.get("command"))
        .and_then(Item::as_str)
        .is_some_and(is_tasket)
}

fn event_list(doc: &DocumentMut, event: HookEvent) -> Result<Option<&Item>, String> {
    let Some(hooks) = doc.get("hooks") else {
        return Ok(None);
    };
    let hooks = hooks.as_table_like().ok_or("hooks is not a table")?;
    Ok(hooks.get(event.key()))
}

/// One of Tasket's hooks in an event's list.
struct Found<'a> {
    group: usize,
    at: usize,
    handler: &'a dyn TableLike,
    program: String,
    args: Vec<String>,
}

impl Found<'_> {
    fn place(&self) -> (usize, usize) {
        (self.group, self.at)
    }

    fn entry(
        &self,
        event: HookEvent,
        home: &Path,
        path_var: Option<&OsStr>,
        is_file: &dyn Fn(&Path) -> bool,
    ) -> Entry {
        let command = self
            .handler
            .get("command")
            .and_then(Item::as_str)
            .unwrap_or_default();
        let found = shell_program_path(command, &self.program, home, path_var, is_file);
        let exists = found.as_deref().is_some_and(is_file);
        Entry {
            exists,
            tasket: found.unwrap_or_else(|| self.program.clone().into()),
            as_written: self.handler.get("type").and_then(Item::as_str) == Some("command")
                && self.args == ["hook", event.arg(), "--client", "codex"],
            command: command.to_owned(),
        }
    }
}

/// Tasket's hooks in an event's list: those whose command runs `tasket hook`.
fn tasket_hooks(list: &Item, event: HookEvent) -> Result<Vec<Found<'_>>, String> {
    let not_list = |what: String| format!("{what} is not a list of tables");
    let key = event.key();
    let groups = tables(list).ok_or_else(|| not_list(format!("hooks.{key}")))?;
    let mut found = Vec::new();
    for (group, table) in groups.into_iter().enumerate() {
        let Some(handlers) = table.get("hooks") else {
            continue;
        };
        let handlers =
            tables(handlers).ok_or_else(|| not_list(format!("hooks.{key}[{group}].hooks")))?;
        for (at, handler) in handlers.into_iter().enumerate() {
            // A command the splitter refuses, such as one with a redirect the user added,
            // is read word by word: still Tasket's, and not as Install writes it.
            let words = handler
                .get("command")
                .and_then(Item::as_str)
                .map(|command| {
                    shell::split(command).unwrap_or_else(|| {
                        command
                            .split_whitespace()
                            .map(|word| word.trim_matches(['\'', '"']).to_owned())
                            .collect()
                    })
                });
            let Some((program, args)) = words.as_deref().and_then(<[String]>::split_first) else {
                continue;
            };
            if is_tasket(program) && args.first().is_some_and(|word| word == "hook") {
                found.push(Found {
                    group,
                    at,
                    handler,
                    program: program.clone(),
                    args: args.to_vec(),
                });
            }
        }
    }
    Ok(found)
}

/// The tables of a list in either of its spellings: `[[...]]` tables or an array of
/// inline tables. `None` for anything else.
fn tables(list: &Item) -> Option<Vec<&dyn TableLike>> {
    if let Some(tables) = list.as_array_of_tables() {
        return Some(tables.iter().map(|table| table as &dyn TableLike).collect());
    }
    list.as_array()?
        .iter()
        .map(|value| value.as_inline_table().map(|table| table as &dyn TableLike))
        .collect()
}

fn table_mut(list: &mut Item, index: usize) -> Option<&mut dyn TableLike> {
    if list.is_array_of_tables() {
        let table = list.as_array_of_tables_mut()?.get_mut(index)?;
        return Some(table as &mut dyn TableLike);
    }
    let table = list.as_array_mut()?.get_mut(index)?.as_inline_table_mut()?;
    Some(table as &mut dyn TableLike)
}

fn remove_at(list: &mut Item, index: usize) {
    if let Some(tables) = list.as_array_of_tables_mut() {
        tables.remove(index);
    } else if let Some(values) = list.as_array_mut() {
        values.remove(index);
    }
}

fn push_group(list: &mut Item, group: Table) {
    if let Some(tables) = list.as_array_of_tables_mut() {
        tables.push(group);
    } else if let Some(values) = list.as_array_mut() {
        values.push(Value::InlineTable(group.into_inline_table()));
    }
}

/// Takes out the hooks at `places`, as (group, index) in the order found, and each group
/// that leaves empty.
fn remove_hooks(list: &mut Item, places: &[(usize, usize)]) {
    for &(group, at) in places.iter().rev() {
        let Some(handlers) = table_mut(list, group).and_then(|table| table.get_mut("hooks")) else {
            continue;
        };
        remove_at(handlers, at);
        if tables(handlers).is_some_and(|left| left.is_empty()) {
            remove_at(list, group);
        }
    }
}

/// Reads the config, edits it and writes it back when that changed it. The edit is made on
/// the file as it is now, so what the user changed since the check stays.
pub(crate) fn edit(
    config: &Path,
    change: impl FnOnce(&mut DocumentMut) -> Result<(), String>,
) -> crate::Result<()> {
    let text = match fs::read_to_string(config) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(crate::io_error(config)(err)),
    };
    let settings_error = |reason| InstallError::Settings {
        path: config.to_path_buf(),
        reason,
    };
    let mut doc = parse(&text).map_err(settings_error)?;
    change(&mut doc).map_err(settings_error)?;
    let mut edited = doc.to_string();
    if text.trim().is_empty() {
        edited = edited.trim_start().to_owned();
    }
    if edited == text {
        return Ok(());
    }
    write_atomic(config, edited.as_bytes()).map_err(crate::io_error(config))
}

/// Puts Tasket's MCP server and hooks in `doc`, calling `tasket`, as [`check`] finds them
/// set up.
pub(crate) fn install(doc: &mut DocumentMut, tasket: &Path) -> Result<(), String> {
    install_server(doc, tasket)?;
    let hooks = sub_table(doc, "hooks")?;
    let inline = hooks.is_inline_table();
    let hooks = hooks.as_table_like_mut().ok_or("hooks is not a table")?;
    for event in HookEvent::ALL {
        let handler = handler(event, tasket);
        let Some(list) = hooks.get_mut(event.key()) else {
            let group = group(handler, !inline);
            let list = if inline {
                let group = Value::InlineTable(group.into_inline_table());
                Item::Value(Value::Array(Array::from_iter([group])))
            } else {
                Item::ArrayOfTables(ArrayOfTables::from_iter([group]))
            };
            hooks.insert(event.key(), list);
            continue;
        };
        let places: Vec<(usize, usize)> = tasket_hooks(list, event)?
            .iter()
            .map(Found::place)
            .collect();
        let Some((&(group_at, at), others)) = places.split_first() else {
            let spelled_as_tables = list.is_array_of_tables();
            push_group(list, group(handler, spelled_as_tables));
            continue;
        };
        // The first stays where it is, mended; the others go.
        remove_hooks(list, others);
        let found = table_mut(list, group_at)
            .and_then(|group| group.get_mut("hooks"))
            .and_then(|handlers| table_mut(handlers, at))
            .ok_or("a hook moved while it was edited")?;
        for (key, value) in handler.iter() {
            if key != "timeout" || !found.contains_key(key) {
                set(found, key, value.clone());
            }
        }
    }
    Ok(())
}

fn install_server(doc: &mut DocumentMut, tasket: &Path) -> Result<(), String> {
    let servers = sub_table(doc, "mcp_servers")?;
    let inline = servers.is_inline_table();
    let servers = servers
        .as_table_like_mut()
        .ok_or("mcp_servers is not a table")?;
    match servers.get(SERVER) {
        Some(entry) if !is_tasket_server(entry) => {
            return Err(format!(
                "mcp_servers.{SERVER} runs something else now; check again"
            ));
        }
        Some(_) => {}
        None => {
            let mut table = Table::new();
            table.decor_mut().set_prefix(MARK);
            let entry = if inline {
                Item::Value(Value::InlineTable(table.into_inline_table()))
            } else {
                Item::Table(table)
            };
            servers.insert(SERVER, entry);
        }
    }
    let entry = servers
        .get_mut(SERVER)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| format!("mcp_servers.{SERVER} is not a table"))?;
    set(entry, "command", tasket.to_string_lossy().as_ref().into());
    set(entry, "args", Value::Array(Array::from_iter(["mcp"])));
    // Tasket's tools change only Tasket's queue; without it each call asks the user.
    set(entry, "default_tools_approval_mode", "approve".into());
    if entry.get("enabled").and_then(Item::as_bool) == Some(false) {
        entry.remove("enabled");
    }
    Ok(())
}

/// Takes Tasket's MCP server and hooks out of `doc`, and nothing else.
pub(crate) fn remove(doc: &mut DocumentMut) -> Result<(), String> {
    if let Some(servers) = doc.get_mut("mcp_servers").and_then(Item::as_table_like_mut)
        && servers.get(SERVER).is_some_and(is_tasket_server)
    {
        servers.remove(SERVER);
    }
    let Some(hooks) = doc.get_mut("hooks").and_then(Item::as_table_like_mut) else {
        return Ok(());
    };
    for event in HookEvent::ALL {
        let Some(list) = hooks.get_mut(event.key()) else {
            continue;
        };
        let places: Vec<(usize, usize)> = tasket_hooks(list, event)?
            .iter()
            .map(Found::place)
            .collect();
        remove_hooks(list, &places);
        if !places.is_empty() && tables(list).is_some_and(|left| left.is_empty()) {
            hooks.remove(event.key());
        }
    }
    Ok(())
}

/// The table under `key` at the top, made when there is none. It is implicit then: it
/// shows only through the tables in it.
fn sub_table<'a>(doc: &'a mut DocumentMut, key: &str) -> Result<&'a mut Item, String> {
    let item = doc.entry(key).or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    if item.is_table_like() {
        Ok(item)
    } else {
        Err(format!("{key} is not a table"))
    }
}

/// A group of hooks with one in it. `marked` for one spelled as a `[[...]]` table.
fn group(handler: InlineTable, marked: bool) -> Table {
    let mut group = Table::new();
    if marked {
        group.decor_mut().set_prefix(MARK);
    }
    let handlers = Array::from_iter([Value::InlineTable(handler)]);
    group.insert("hooks", Item::Value(Value::Array(handlers)));
    group
}

fn hook_command(event: HookEvent, tasket: &Path) -> String {
    format!(
        "{} hook {} --client codex",
        shell::quote(&tasket.to_string_lossy()),
        event.arg()
    )
}

fn handler(event: HookEvent, tasket: &Path) -> InlineTable {
    let mut handler = InlineTable::new();
    handler.insert("type", "command".into());
    handler.insert("command", hook_command(event, tasket).into());
    handler.insert("timeout", event.timeout().into());
    handler
}

/// Sets `key` unless it holds `value` already, keeping the spacing around the old value.
fn set(table: &mut dyn TableLike, key: &str, mut value: Value) {
    if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
        if !same(old, &value) {
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        return;
    }
    table.insert(key, Item::Value(value));
}

fn same(old: &Value, new: &Value) -> bool {
    match (old, new) {
        (Value::String(old), Value::String(new)) => old.value() == new.value(),
        (Value::Integer(old), Value::Integer(new)) => old.value() == new.value(),
        (Value::Array(old), Value::Array(new)) => {
            old.len() == new.len() && old.iter().zip(new.iter()).all(|(old, new)| same(old, new))
        }
        _ => false,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const TASKET: &str = "/opt/t/tasket";

    fn report(dir: &Path, text: Option<&str>, files: &[&str]) -> CodexReport {
        let home = dir.join("home");
        fs::create_dir_all(home.join(".codex")).unwrap();
        if let Some(text) = text {
            fs::write(home.join(".codex/config.toml"), text).unwrap();
        }
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        check(&home, None, None, &|path| {
            files.iter().any(|file| file == path)
        })
    }

    fn installed(text: &str) -> String {
        let mut doc = parse(text).unwrap();
        install(&mut doc, Path::new(TASKET)).unwrap();
        doc.to_string()
    }

    fn removed(text: &str) -> String {
        let mut doc = parse(text).unwrap();
        remove(&mut doc).unwrap();
        doc.to_string()
    }

    #[test]
    fn an_install_into_an_empty_config_is_set_up() {
        let dir = tempfile::tempdir().unwrap();
        let before = report(dir.path(), None, &[TASKET]);
        assert!(!before.is_set_up());
        assert!(!before.is_outdated());
        let (add, mend) = before.install_parts(Path::new(TASKET));
        assert_eq!(add.len(), 5);
        assert!(mend.is_empty());

        let text = installed("");
        let after = report(dir.path(), Some(&text), &[TASKET]);
        assert!(after.is_set_up(), "{text}");
        assert_eq!(after.install_parts(Path::new(TASKET)), (vec![], vec![]));
        assert!(
            text.contains("command = \"/opt/t/tasket hook stop --client codex\", timeout = 10")
        );
        assert!(text.contains("default_tools_approval_mode = \"approve\""));
        // Installing again changes nothing.
        assert_eq!(installed(&text), text);
        // As a tasket that knew no Codex client wrote it.
        let older = text.replace("hook stop --client codex", "hook stop");
        let older = report(dir.path(), Some(&older), &[TASKET]);
        assert!(!older.is_set_up() && older.is_outdated());
        // A bare name and a redirect still run Tasket's hook, but are not what Install
        // writes, so it lists them when it would rewrite them.
        let edited = text
            .replace("\"/opt/t/tasket hook stop", "\"tasket hook stop")
            .replace(
                "hook session-end --client codex",
                "hook session-end --client codex 2>/dev/null",
            );
        let home = dir.path().join("home");
        fs::write(home.join(".codex/config.toml"), &edited).unwrap();
        let on_path = std::env::join_paths(["/opt/t"]).unwrap();
        let found = check(&home, None, Some(&on_path), &|path| {
            path == Path::new(TASKET)
        });
        assert_eq!(
            found.install_parts(Path::new(TASKET)),
            (
                vec![],
                vec![
                    Part::Hook(HookEvent::Stop),
                    Part::Hook(HookEvent::SessionEnd)
                ]
            )
        );
        assert_eq!(installed(&edited), text);
        // Gone without its tasket.
        assert!(!report(dir.path(), Some(&text), &[]).is_set_up());
    }

    #[test]
    fn the_users_entries_and_comments_stay_and_keep_their_places() {
        let text = "# my settings\nmodel = \"o3\"\n\n[mcp_servers.docs]\ncommand = \"docs-mcp\"\n\n\
                    [[hooks.Stop]]\nhooks = [{ type = \"command\", command = \"notify-send done\" }]\n\n\
                    [hooks.state.\"x:stop:0:0\"]\ntrusted_hash = \"sha256:abc\"\n";
        let after = installed(text);
        assert!(
            after.starts_with("# my settings\nmodel = \"o3\"\n"),
            "{after}"
        );
        assert!(after.contains("[mcp_servers.docs]\ncommand = \"docs-mcp\""));
        assert!(after.contains("trusted_hash = \"sha256:abc\""));
        let doc = parse(&after).unwrap();
        let stop = tasket_hooks(
            event_list(&doc, HookEvent::Stop).unwrap().unwrap(),
            HookEvent::Stop,
        )
        .unwrap();
        // The user's Stop hook keeps index 0; Tasket's comes after it.
        assert_eq!(stop.iter().map(Found::place).collect::<Vec<_>>(), [(1, 0)]);
        assert_eq!(removed(&after), text);
    }

    #[test]
    fn a_moved_or_doubled_tasket_is_mended_in_place() {
        let text = "[mcp_servers.tasket]\ncommand = \"/old/tasket\"\nargs = [\"mcp\"]\nenabled = false\n\n\
                    [[hooks.Stop]]\nhooks = [{ type = \"command\", command = \"echo a\" }, \
                    { type = \"command\", command = \"/old/tasket hook stop --client codex\", timeout = 99 }]\n\n\
                    [[hooks.Stop]]\nhooks = [{ type = \"command\", command = \"tasket hook stop\" }]\n";
        let dir = tempfile::tempdir().unwrap();
        let before = report(dir.path(), Some(text), &[TASKET, "/old/tasket"]);
        // Three hooks are missing: not what another tasket would have written.
        assert!(!before.is_outdated());
        let (_, mend) = before.install_parts(Path::new(TASKET));
        assert_eq!(mend, [Part::Server, Part::Hook(HookEvent::Stop)]);

        let after = installed(text);
        assert!(!after.contains("enabled"), "{after}");
        assert!(after.contains(
            "{ type = \"command\", command = \"/opt/t/tasket hook stop --client codex\", timeout = 99 }"
        ));
        let doc = parse(&after).unwrap();
        let stop = tasket_hooks(
            event_list(&doc, HookEvent::Stop).unwrap().unwrap(),
            HookEvent::Stop,
        )
        .unwrap();
        assert_eq!(stop.iter().map(Found::place).collect::<Vec<_>>(), [(0, 1)]);
        assert!(report(dir.path(), Some(&after), &[TASKET]).is_set_up());
    }

    #[test]
    fn a_bare_tasket_runs_only_from_path() {
        let dir = tempfile::tempdir().unwrap();
        let text = "[mcp_servers.tasket]\ncommand = \"tasket\"\nargs = [\"mcp\"]\n";
        // A file named tasket in the current dir is no tasket for Codex to run.
        let found = report(dir.path(), Some(text), &["tasket"]);
        assert!(matches!(
            &found.config,
            ConfigState::Read { server: ServerState::Tasket(entry), .. } if !entry.exists
        ));
    }

    #[test]
    fn another_server_named_tasket_is_left_alone() {
        let text = "[mcp_servers.tasket]\nurl = \"https://example.org/mcp\"\n";
        let dir = tempfile::tempdir().unwrap();
        let found = report(dir.path(), Some(text), &[TASKET]);
        assert!(matches!(
            &found.config,
            ConfigState::Read { server: ServerState::Taken { command }, .. }
                if command == "https://example.org/mcp"
        ));
        assert!(found.removal_parts().is_empty());
        let mut doc = parse(text).unwrap();
        assert!(install(&mut doc, Path::new(TASKET)).is_err());
        assert_eq!(removed(text), text);
    }

    #[test]
    fn inline_lists_get_inline_entries() {
        let text =
            "hooks = { Stop = [{ hooks = [{ type = \"command\", command = \"echo\" }] }] }\n";
        let after = installed(text);
        let dir = tempfile::tempdir().unwrap();
        assert!(
            report(dir.path(), Some(&after), &[TASKET]).is_set_up(),
            "{after}"
        );
        assert_eq!(removed(&after), text);
    }

    #[test]
    fn a_config_that_is_not_toml_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let found = report(dir.path(), Some("model = \"o3\"\n[broken\n"), &[TASKET]);
        assert!(
            matches!(&found.config, ConfigState::Unreadable { reason, mentions_tasket: false }
                if reason.contains("line 2")),
            "{found:?}"
        );
        let found = report(dir.path(), Some("hooks = 3\n"), &[TASKET]);
        assert!(matches!(
            found.config,
            ConfigState::Unreadable {
                mentions_tasket: false,
                ..
            }
        ));
        let found = report(dir.path(), Some("[mcp_servers.tasket\n"), &[TASKET]);
        assert!(matches!(
            found.config,
            ConfigState::Unreadable {
                mentions_tasket: true,
                ..
            }
        ));
        let inline = "mcp_servers = { tasket = { command = \"/x/tasket\" } }\n[broken\n";
        let found = report(dir.path(), Some(inline), &[TASKET]);
        assert!(matches!(
            found.config,
            ConfigState::Unreadable {
                mentions_tasket: true,
                ..
            }
        ));
        let project = "[projects.\"/home/u/git/tasket\"]\ntrust_level = \"trusted\"\n[broken\n";
        let found = report(dir.path(), Some(project), &[TASKET]);
        assert!(matches!(
            found.config,
            ConfigState::Unreadable {
                mentions_tasket: false,
                ..
            }
        ));
    }

    #[test]
    fn parts_read_as_a_list() {
        let parts = [
            Part::Server,
            Part::Hook(HookEvent::Stop),
            Part::Hook(HookEvent::SessionEnd),
        ];
        assert_eq!(
            describe_parts(&[
                ("add", &parts[..2]),
                ("update", &parts[2..]),
                ("remove", &[])
            ]),
            "add the MCP server `tasket` and the Stop hook; update the SessionEnd hook"
        );
        assert_eq!(
            describe_parts(&[("remove", &parts)]),
            "remove the MCP server `tasket`, the Stop hook and the SessionEnd hook"
        );
    }
}

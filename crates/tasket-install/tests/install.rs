//! Check, plan and apply against a fake `claude` that keeps plugin state in memory,
//! with two config dirs sharing one `settings.json`, as on the user's machine; and for
//! Codex, against a `config.toml` in the throwaway home.

#![cfg(unix)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tasket_install::{
    Change, ClaudeCli, ConfigDir, FilesState, InstallError, PLUGIN_ID, Plan, PluginState,
    ReadRuleState, Report, Setup, Skip, StatusLineState, TasketBinary, check, codex_plan,
    codex_removal, detect_config_dirs, plan, removal,
};

const VERSION: &str = "0.1.0";

#[derive(Default, Clone)]
struct DirState {
    marketplace: Option<PathBuf>,
    /// Installed version and whether it is enabled.
    plugin: Option<(String, bool)>,
}

/// Plays `claude plugin` for a local-dir marketplace: the plugin loads in place, so
/// the list reports the version in the written files.
#[derive(Default)]
struct FakeClaude {
    dirs: RefCell<BTreeMap<PathBuf, DirState>>,
    log: RefCell<Vec<String>>,
    fail_for: Option<PathBuf>,
}

impl FakeClaude {
    fn source(&self, dir: &ConfigDir) -> Option<PathBuf> {
        self.dirs.borrow().get(dir.path())?.marketplace.clone()
    }

    fn folder_version(source: &Path) -> String {
        let text =
            fs::read_to_string(source.join("plugins/tasket/.claude-plugin/plugin.json")).unwrap();
        let manifest: Value = serde_json::from_str(&text).unwrap();
        manifest["version"].as_str().unwrap().to_owned()
    }
}

impl ClaudeCli for FakeClaude {
    fn program(&self) -> &Path {
        Path::new("/fake/claude")
    }

    fn run(&self, dir: &ConfigDir, args: &[&str]) -> tasket_install::Result<String> {
        let env = dir
            .config_env()
            .map_or("-".to_owned(), |path| path.display().to_string());
        self.log
            .borrow_mut()
            .push(format!("{env} {}", args.join(" ")));
        if self.fail_for.as_deref() == Some(dir.path()) {
            return Err(InstallError::ClaudeFailed {
                command: args.join(" "),
                status: "exit status: 1".into(),
                stderr: "not logged in".into(),
            });
        }
        let mut dirs = self.dirs.borrow_mut();
        let state = dirs.entry(dir.path().to_path_buf()).or_default();
        let out = match args {
            ["plugin", "list", "--json"] => {
                let listed: Vec<Value> = match (&state.plugin, &state.marketplace) {
                    (Some((version, enabled)), Some(source)) => vec![json!({
                        "id": PLUGIN_ID,
                        "version": version,
                        "scope": "user",
                        "enabled": enabled,
                        "installPath": dir.path().join("plugins/cache/tasket/tasket").join(version),
                        "readFromFolder": source.join("plugins/tasket"),
                        "folderVersion": Self::folder_version(source),
                    })],
                    _ => Vec::new(),
                };
                Value::from(listed).to_string()
            }
            ["plugin", "marketplace", "list", "--json"] => {
                let listed: Vec<Value> = state
                    .marketplace
                    .iter()
                    .map(|path| json!({"name": "tasket", "source": "directory", "path": path}))
                    .collect();
                Value::from(listed).to_string()
            }
            ["plugin", "marketplace", "add", source, "--scope", "user"] => {
                state.marketplace = Some(PathBuf::from(source));
                String::new()
            }
            ["plugin", "marketplace", "update", "tasket"] => String::new(),
            [
                "plugin",
                "install" | "update",
                "tasket@tasket",
                "--scope",
                "user",
            ] => {
                drop(dirs);
                let version = Self::folder_version(&self.source(dir).expect("marketplace added"));
                let mut dirs = self.dirs.borrow_mut();
                let state = dirs.get_mut(dir.path()).unwrap();
                let enabled = state.plugin.as_ref().is_none_or(|(_, enabled)| *enabled);
                state.plugin = Some((version, enabled));
                String::new()
            }
            ["plugin", "enable", "tasket@tasket", "--scope", "user"] => {
                state.plugin.as_mut().unwrap().1 = true;
                String::new()
            }
            ["plugin", "uninstall", "tasket@tasket", "--scope", "user"] => {
                state.plugin.take().expect("installed");
                String::new()
            }
            ["plugin", "marketplace", "remove", "tasket"] => {
                state.marketplace.take().expect("added");
                String::new()
            }
            other => panic!("unexpected claude command {other:?}"),
        };
        Ok(out)
    }
}

struct Machine {
    _temp: tempfile::TempDir,
    home: PathBuf,
    data: PathBuf,
    tasket: TasketBinary,
}

/// A home with `~/.claude` and `~/.claude-personal`, whose `settings.json` is a link
/// to the first one's, and an installed `tasket`.
fn machine(settings: &str) -> Machine {
    let temp = tempfile::tempdir().unwrap();
    // The temp dir as it is without links, so the data dir is reached through none.
    let home = temp.path().canonicalize().unwrap().join("home");
    let data = home.join(".local/share/tasket");
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir_all(home.join(".claude-personal")).unwrap();
    fs::write(home.join(".claude-personal/.claude.json"), "{}").unwrap();
    fs::write(home.join(".claude/settings.json"), settings).unwrap();
    symlink(
        home.join(".claude/settings.json"),
        home.join(".claude-personal/settings.json"),
    )
    .unwrap();
    let tasket = home.join(".cargo/bin/tasket");
    fs::create_dir_all(tasket.parent().unwrap()).unwrap();
    fs::write(&tasket, "").unwrap();
    Machine {
        home,
        data,
        tasket: TasketBinary::Found(tasket),
        _temp: temp,
    }
}

fn run_check(machine: &Machine, claude: &FakeClaude, version: &str) -> Report {
    let dirs = detect_config_dirs(&machine.home).unwrap();
    check(&Setup {
        home: &machine.home,
        data_dir: &machine.data,
        attachments: &machine.data.join("attachments"),
        version,
        tasket: &machine.tasket,
        dirs: &dirs,
        claude: Some(claude),
        path_var: None,
        codex_home: None,
    })
}

fn descriptions(plan: &Plan, home: &Path) -> Vec<String> {
    plan.changes
        .iter()
        .map(|change| change.describe(home))
        .collect()
}

const SETTINGS: &str = "{\n  \"model\": \"opus\",\n  \"theme\": \"dark\"\n}\n";

#[test]
fn installs_into_both_accounts_and_then_has_nothing_to_do() {
    let machine = machine(SETTINGS);
    let claude = FakeClaude::default();
    let report = run_check(&machine, &claude, VERSION);
    assert!(!report.claude_code.is_set_up(VERSION));
    assert_eq!(
        report.claude_code.status_lines.len(),
        1,
        "one shared settings file"
    );

    let planned = plan(&report);

    assert!(planned.skipped.is_empty(), "{:?}", planned.skipped);
    assert_eq!(planned.shortfall(&report), None);
    let home = machine.home.display();
    let add = |env: &str| {
        format!(
            "add the plugin's marketplace: `{env}claude plugin marketplace add \
             {home}/.local/share/tasket/integrations/claude-code --scope user`"
        )
    };
    let install = |env: &str| {
        format!("install the plugin: `{env}claude plugin install tasket@tasket --scope user`")
    };
    let personal_env = format!("CLAUDE_CONFIG_DIR={home}/.claude-personal ");
    assert_eq!(
        descriptions(&planned, &machine.home),
        [
            format!(
                "write the Claude Code plugin 0.1.0 to ~/.local/share/tasket/integrations/claude-code, \
                 calling {home}/.cargo/bin/tasket"
            ),
            format!("~/.claude: {}", add("")),
            format!("~/.claude: {}", install("")),
            format!("~/.claude-personal: {}", add(&personal_env)),
            format!("~/.claude-personal: {}", install(&personal_env)),
            format!(
                "~/.claude/settings.json (~/.claude, ~/.claude-personal): let Claude Code read \
                 attachments without asking: allow \
                 `Read(/{home}/.local/share/tasket/attachments/**)`"
            ),
        ]
    );

    planned.apply(Some(&claude)).unwrap();

    let personal = machine.home.join(".claude-personal");
    assert_eq!(
        claude.log.borrow()[4..6],
        [
            format!(
                "- plugin marketplace add {} --scope user",
                machine.data.join("integrations/claude-code").display()
            ),
            "- plugin install tasket@tasket --scope user".to_owned(),
        ],
        "~/.claude runs without CLAUDE_CONFIG_DIR"
    );
    assert!(claude.log.borrow().iter().any(|line| *line
        == format!(
            "{} plugin install tasket@tasket --scope user",
            personal.display()
        )));
    let link = personal.join("settings.json");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let settings: Value = serde_json::from_str(
        &fs::read_to_string(machine.home.join(".claude/settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(settings["model"], "opus");
    assert_eq!(
        settings.get("statusLine"),
        None,
        "the plugin draws the line"
    );
    let rule = format!("Read(/{home}/.local/share/tasket/attachments/**)");
    assert_eq!(settings["permissions"], json!({"allow": [rule]}));
    assert!(
        fs::read_to_string(&link)
            .unwrap()
            .starts_with("{\n  \"model\": \"opus\",\n  \"theme\": \"dark\",\n  \"permissions\": {")
    );

    let after = run_check(&machine, &claude, VERSION);
    assert!(after.claude_code.is_set_up(VERSION), "{:#?}", after.lines());
    assert!(
        after.lines().contains(
            &"~/.claude/settings.json (~/.claude, ~/.claude-personal): attachments: Claude Code \
          reads them without asking"
                .to_owned()
        )
    );
    assert!(
        after.lines().contains(&format!(
            "the plugin draws the agent's line; where Claude Code has no hooks modules (an \
             older one, or an organization's policy), set `{home}/.cargo/bin/tasket statusline \
             --keep` as the statusLine command by hand, with a `refreshInterval` to keep it \
             current: install leaves it alone"
        )),
        "{:#?}",
        after.lines()
    );
    let again = plan(&after);
    assert!(again.is_empty(), "{:?}", again.changes);
    assert!(again.skipped.is_empty());
    assert_eq!(again.shortfall(&after), None);
}

#[test]
fn a_new_tasket_version_updates_and_reenables_the_plugin() {
    let machine = machine(SETTINGS);
    let claude = FakeClaude::default();
    plan(&run_check(&machine, &claude, "0.0.9"))
        .apply(Some(&claude))
        .unwrap();
    // What an update of the app leaves: set up, by the tasket before it.
    let updated = run_check(&machine, &claude, VERSION).claude_code;
    assert!(updated.is_outdated(VERSION) && !updated.is_set_up(VERSION));
    claude
        .dirs
        .borrow_mut()
        .get_mut(&machine.home.join(".claude"))
        .unwrap()
        .plugin
        .as_mut()
        .unwrap()
        .1 = false;

    let report = run_check(&machine, &claude, VERSION);
    let PluginState::Installed(installed) = &report.claude_code.dirs[0].plugin else {
        panic!("installed");
    };
    assert_eq!(installed.version, "0.0.9");
    assert!(!installed.enabled);
    assert!(
        !report.claude_code.is_outdated(VERSION),
        "a plugin turned off is not only of another version"
    );
    let planned = plan(&report);
    let kinds: Vec<&str> = planned
        .changes
        .iter()
        .map(|change| match change {
            Change::WritePluginFiles { .. } => "write",
            Change::UpdatePlugin { .. } => "update",
            Change::EnablePlugin { .. } => "enable",
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(kinds, ["write", "update", "enable", "update"]);
    assert!(planned.changes[1].describe(&machine.home).contains(
        "update the plugin 0.0.9 to 0.1.0: `claude plugin marketplace update tasket`, \
             `claude plugin update tasket@tasket --scope user`"
    ));

    planned.apply(Some(&claude)).unwrap();
    let after = run_check(&machine, &claude, VERSION).claude_code;
    assert!(after.is_set_up(VERSION) && !after.is_outdated(VERSION));
}

fn with_status_line(command: &str) -> Machine {
    machine(&format!(
        "{{\"statusLine\": {{\"type\": \"command\", \"command\": \"{command}\", \"padding\": 1}}, \
         \"model\": \"opus\"}}"
    ))
}

fn status_line(machine: &Machine) -> Option<Value> {
    let settings = fs::read_to_string(machine.home.join(".claude/settings.json")).unwrap();
    serde_json::from_str::<Value>(&settings)
        .unwrap()
        .get("statusLine")
        .cloned()
}

fn removes_status_line(plan: &Plan) -> bool {
    plan.changes
        .iter()
        .any(|change| matches!(change, Change::RemoveStatusLine { .. }))
}

#[test]
fn the_status_line_of_an_earlier_install_is_taken_out() {
    let machine = with_status_line("/old/bin/tasket statusline");
    let claude = FakeClaude::default();
    let report = run_check(&machine, &claude, VERSION);
    assert_eq!(
        report.claude_code.status_lines[0].state,
        StatusLineState::Old {
            command: "/old/bin/tasket statusline".into()
        }
    );
    assert!(
        report.lines().contains(
            &"~/.claude/settings.json (~/.claude, ~/.claude-personal): status line: \
              `/old/bin/tasket statusline`, from an earlier install; the plugin draws the line \
              now, and install removes the entry once every config dir that reads the file \
              gets the plugin"
                .to_owned()
        ),
        "{:#?}",
        report.lines()
    );

    let planned = plan(&report);
    assert!(planned.skipped.is_empty(), "{:?}", planned.skipped);
    assert!(
        descriptions(&planned, &machine.home).contains(
            &"~/.claude/settings.json (~/.claude, ~/.claude-personal): remove Tasket's status line"
                .to_owned()
        )
    );
    assert!(
        matches!(planned.changes[0], Change::WritePluginFiles { .. }),
        "the plugin, whose module draws the line, goes in first"
    );
    planned.apply(Some(&claude)).unwrap();

    assert_eq!(status_line(&machine), None);
    let after = run_check(&machine, &claude, VERSION);
    assert!(after.claude_code.is_set_up(VERSION));
    assert!(plan(&after).is_empty());
}

#[test]
fn another_tools_status_line_and_one_kept_by_hand_stay_until_tasket_is_taken_out() {
    let claude = FakeClaude::default();
    for (command, is_tasket) in [
        ("npx ccstatusline", false),
        ("/usr/bin/tasket statusline --keep", true),
    ] {
        let machine = with_status_line(command);
        let before = status_line(&machine);
        let report = run_check(&machine, &claude, VERSION);
        assert_eq!(
            report.claude_code.status_lines[0].state.is_tasket(),
            is_tasket,
            "{command}"
        );

        let planned = plan(&report);
        assert!(!removes_status_line(&planned), "{command}");
        assert!(planned.skipped.is_empty(), "{:?}", planned.skipped);
        planned.apply(Some(&claude)).unwrap();
        assert_eq!(status_line(&machine), before, "{command}");
        let after = run_check(&machine, &claude, VERSION);
        assert!(after.claude_code.is_set_up(VERSION), "{command}");
        assert!(plan(&after).is_empty(), "{command}");

        let removing = removal(&after);
        assert_eq!(removes_status_line(&removing), is_tasket, "{command}");
        removing.apply(Some(&claude)).unwrap();
        assert_eq!(
            status_line(&machine),
            before.filter(|_| !is_tasket),
            "{command}"
        );
    }
}

#[test]
fn a_status_line_changed_after_the_check_stays_and_holds_nothing_else_up() {
    let machine = with_status_line("/old/bin/tasket statusline");
    let claude = FakeClaude::default();
    let planned = plan(&run_check(&machine, &claude, VERSION));
    let mine = "{\"statusLine\": {\"type\": \"command\", \"command\": \"mine\"}}";
    fs::write(machine.home.join(".claude/settings.json"), mine).unwrap();

    let unmade = planned.apply(Some(&claude)).unwrap();

    assert!(
        matches!(
            unmade.as_slice(),
            [left] if matches!(planned.changes[left.at], Change::RemoveStatusLine { .. })
                && left.to_string().contains("changed since the check")
        ),
        "{unmade:?}"
    );
    assert_eq!(status_line(&machine).unwrap()["command"], "mine");
    assert!(
        run_check(&machine, &claude, VERSION)
            .claude_code
            .is_set_up(VERSION)
    );
}

#[test]
fn the_status_line_of_an_earlier_install_stays_where_a_dir_gets_no_plugin() {
    let machine = with_status_line("/old/bin/tasket statusline");
    let claude = FakeClaude {
        fail_for: Some(machine.home.join(".claude-personal")),
        ..FakeClaude::default()
    };

    let planned = plan(&run_check(&machine, &claude, VERSION));

    // Both dirs read the one file, and nothing would draw the line in the one left out.
    assert!(matches!(planned.skipped.as_slice(), [Skip::Unknown { .. }]));
    assert!(!removes_status_line(&planned));
}

#[test]
fn the_status_line_stays_when_a_dir_outside_the_install_reads_the_file_too() {
    let machine = with_status_line("/old/bin/tasket statusline");
    let claude = FakeClaude::default();
    let personal = ConfigDir::new(machine.home.join(".claude-personal"), &machine.home);

    let report = check(&Setup {
        home: &machine.home,
        data_dir: &machine.data,
        attachments: &machine.data.join("attachments"),
        version: VERSION,
        tasket: &machine.tasket,
        dirs: &[personal],
        claude: Some(&claude),
        path_var: None,
        codex_home: None,
    });
    let planned = plan(&report);

    // ~/.claude reads the file through the link, and this install gives it no plugin.
    assert_eq!(
        report.claude_code.status_lines[0].outside,
        [machine.home.join(".claude")]
    );
    assert!(!planned.changes.is_empty());
    assert!(!removes_status_line(&planned));
}

#[test]
fn settings_that_cannot_be_read_hold_an_install_up_no_more_and_a_removal_still() {
    let machine = machine("{\"statusLine\": ");
    let claude = FakeClaude::default();
    let report = run_check(&machine, &claude, VERSION);

    let planned = plan(&report);

    assert!(matches!(
        planned.skipped.as_slice(),
        [Skip::SettingsUnreadable { .. }]
    ));
    assert_eq!(planned.shortfall(&report), None);
    assert!(!planned.summary(&report).skipped[0].blocking);
    planned.apply(Some(&claude)).unwrap();
    let after = run_check(&machine, &claude, VERSION);
    assert!(after.claude_code.is_set_up(VERSION));
    assert_eq!(plan(&after).shortfall(&after), None);

    // What of Tasket's the file holds cannot be told, so taking Tasket out is not done.
    let removing = removal(&after);
    assert!(
        removing
            .summary(&after)
            .skipped
            .iter()
            .any(|skip| skip.blocking)
    );
    assert!(removing.shortfall(&after).is_some());
}

#[test]
fn without_claude_the_status_line_of_an_earlier_install_stays() {
    let machine = with_status_line("/old/bin/tasket statusline");
    let dirs = detect_config_dirs(&machine.home).unwrap();
    let report = check(&Setup {
        home: &machine.home,
        data_dir: &machine.data,
        attachments: &machine.data.join("attachments"),
        version: VERSION,
        tasket: &machine.tasket,
        dirs: &dirs,
        claude: None,
        path_var: None,
        codex_home: None,
    });

    let planned = plan(&report);

    // No plugin goes in, so nothing else would draw the line.
    assert!(!removes_status_line(&planned));
    assert!(matches!(planned.skipped.as_slice(), [Skip::NoClaude, ..]));
}

#[test]
fn without_a_lasting_tasket_nothing_is_planned() {
    let mut machine = machine(SETTINGS);
    machine.tasket = TasketBinary::OnlyTemporary("/home/u/git/tasket/target/debug/tasket".into());
    let claude = FakeClaude::default();

    let planned = plan(&run_check(&machine, &claude, VERSION));

    assert!(planned.is_empty());
    assert!(matches!(planned.skipped.as_slice(), [Skip::NoTasket(_)]));
}

#[test]
fn before_claude_has_run_nothing_is_planned_or_set_up() {
    let machine = machine(SETTINGS);
    let claude = FakeClaude::default();
    plan(&run_check(&machine, &claude, VERSION))
        .apply(Some(&claude))
        .unwrap();
    fs::remove_dir_all(machine.home.join(".claude")).unwrap();
    fs::remove_dir_all(machine.home.join(".claude-personal")).unwrap();

    let report = run_check(&machine, &claude, VERSION);
    let planned = plan(&report);

    assert_eq!(report.claude_code.plugin_files, Some(FilesState::Current));
    assert!(!report.claude_code.is_set_up(VERSION));
    assert!(planned.is_empty());
    assert!(matches!(planned.skipped.as_slice(), [Skip::NoConfigDir]));
    assert!(planned.skipped[0].is_blocking(false));
}

#[test]
fn a_dir_claude_cannot_read_is_left_alone() {
    let machine = machine(SETTINGS);
    let claude = FakeClaude {
        fail_for: Some(machine.home.join(".claude-personal")),
        ..FakeClaude::default()
    };

    let report = run_check(&machine, &claude, VERSION);
    let planned = plan(&report);

    assert!(matches!(
        &report.claude_code.dirs[1].plugin,
        PluginState::Unknown { reason } if reason.contains("not logged in")
    ));
    assert!(matches!(
        planned.skipped.as_slice(),
        [Skip::Unknown { config_dir, .. }] if config_dir.path().ends_with(".claude-personal")
    ));
    assert!(planned.changes.iter().all(|change| {
        !change
            .describe(&machine.home)
            .starts_with("~/.claude-personal:")
    }));
    // The app shows why Apply does not finish the job, as the CLI says after applying.
    let summary = planned.summary(&report);
    assert!(!summary.changes.is_empty());
    assert!(summary.skipped[0].blocking);
    assert_eq!(
        summary.shortfall.as_deref(),
        Some("Tasket is not set up for what is left alone")
    );
}

#[test]
fn codex_gets_tasket_and_gives_it_back() {
    let machine = machine(SETTINGS);
    let claude = FakeClaude::default();
    let config = machine.home.join(".codex/config.toml");
    let before = run_check(&machine, &claude, VERSION);
    assert!(!before.codex.is_present());
    assert!(matches!(
        codex_plan(&before).skipped.as_slice(),
        [Skip::NoCodexHome { .. }]
    ));

    fs::create_dir_all(config.parent().unwrap()).unwrap();
    let mine = "model = \"o3\"\n";
    fs::write(&config, mine).unwrap();
    let report = run_check(&machine, &claude, VERSION);
    assert!(report.codex.is_present() && !report.codex.is_set_up());
    let planned = codex_plan(&report);
    assert_eq!(
        descriptions(&planned, &machine.home),
        [format!(
            "~/.codex/config.toml: add the MCP server `tasket`, the SessionStart hook, the \
             UserPromptSubmit hook, the Stop hook and the SessionEnd hook, calling {}",
            machine.tasket.path().unwrap().display()
        )]
    );
    planned.apply(None).unwrap();
    let after = run_check(&machine, &claude, VERSION);
    assert!(after.codex.is_set_up(), "{:#?}", after.lines());
    assert!(codex_plan(&after).is_empty());
    let summary = after.summary(None);
    assert!(summary.codex.present && summary.codex.set_up);
    // Claude Code is there too, and not set up.
    assert!(!summary.is_set_up());

    let removing = codex_removal(&after);
    assert_eq!(removing.changes.len(), 1);
    removing.apply(None).unwrap();
    assert_eq!(fs::read_to_string(&config).unwrap(), mine);
    assert!(codex_removal(&run_check(&machine, &claude, VERSION)).is_empty());

    // A config Codex's user broke keeps Tasket's removal from finishing only when Tasket
    // may be in it.
    fs::write(&config, "model = \"o3\n").unwrap();
    let broken = codex_removal(&run_check(&machine, &claude, VERSION));
    assert!(broken.is_empty() && broken.skipped.is_empty());
    fs::write(&config, "[mcp_servers.tasket\n").unwrap();
    let report = run_check(&machine, &claude, VERSION);
    let broken = codex_removal(&report);
    assert!(matches!(
        broken.skipped.as_slice(),
        [Skip::CodexConfigUnreadable { .. }]
    ));
    assert!(broken.shortfall(&report).is_some());
}

#[test]
fn a_moved_tasket_rewrites_the_files_and_refreshes_the_plugin() {
    let mut machine = machine(SETTINGS);
    let claude = FakeClaude::default();
    plan(&run_check(&machine, &claude, VERSION))
        .apply(Some(&claude))
        .unwrap();
    let moved = machine.home.join("bin/tasket");
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::write(&moved, "").unwrap();
    fs::remove_file(machine.tasket.path().unwrap()).unwrap();
    machine.tasket = TasketBinary::Found(moved.clone());

    let report = run_check(&machine, &claude, VERSION);
    assert!(
        report
            .lines()
            .iter()
            .any(|line| line.ends_with("/.cargo/bin/tasket, which no longer exists")),
        "{:#?}",
        report.lines()
    );
    let planned = plan(&report);
    let described = descriptions(&planned, &machine.home);
    assert!(described[0].starts_with("write the Claude Code plugin 0.1.0"));
    assert!(
        described[1].starts_with("~/.claude: refresh the plugin 0.1.0 for the new tasket path")
    );
    planned.apply(Some(&claude)).unwrap();
    assert!(
        run_check(&machine, &claude, VERSION)
            .claude_code
            .is_set_up(VERSION)
    );
}

#[test]
fn removal_takes_back_what_install_did() {
    let machine = machine(SETTINGS);
    let claude = FakeClaude::default();
    plan(&run_check(&machine, &claude, VERSION))
        .apply(Some(&claude))
        .unwrap();
    let report = run_check(&machine, &claude, VERSION);

    let removing = removal(&report);

    assert!(removing.skipped.is_empty(), "{:?}", removing.skipped);
    assert_eq!(removing.shortfall(&report), None);
    let home = machine.home.display();
    let uninstall = |env: &str| {
        format!("uninstall the plugin: `{env}claude plugin uninstall tasket@tasket --scope user`")
    };
    let remove = |env: &str| {
        format!("remove the plugin's marketplace: `{env}claude plugin marketplace remove tasket`")
    };
    let personal_env = format!("CLAUDE_CONFIG_DIR={home}/.claude-personal ");
    assert_eq!(
        descriptions(&removing, &machine.home),
        [
            format!("~/.claude: {}", uninstall("")),
            format!("~/.claude: {}", remove("")),
            format!("~/.claude-personal: {}", uninstall(&personal_env)),
            format!("~/.claude-personal: {}", remove(&personal_env)),
            "remove the Claude Code plugin's files in ~/.local/share/tasket/integrations/claude-code"
                .to_owned(),
            format!(
                "~/.claude/settings.json (~/.claude, ~/.claude-personal): remove the rule for \
                 reading attachments, `Read(/{home}/.local/share/tasket/attachments/**)`"
            ),
        ]
    );

    removing.apply(Some(&claude)).unwrap();

    assert_eq!(
        fs::read_to_string(machine.home.join(".claude/settings.json")).unwrap(),
        SETTINGS,
        "the settings are as before the install"
    );
    let link = machine.home.join(".claude-personal/settings.json");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!machine.data.join("integrations/claude-code").exists());
    let after = run_check(&machine, &claude, VERSION);
    assert!(
        after
            .claude_code
            .dirs
            .iter()
            .all(|dir| dir.plugin == PluginState::Missing)
    );
    assert!(removal(&after).is_empty());
}

#[test]
fn the_rule_for_the_attachments_joins_the_users_own_rules_and_leaves_again() {
    let own = "{\n  \"permissions\": {\n    \"defaultMode\": \"plan\",\n    \"allow\": [\n      \"Bash(ls:*)\"\n    ],\n    \"deny\": [\"Read(./.env)\"]\n  },\n  \"model\": \"opus\"\n}\n";
    let machine = machine(own);
    let claude = FakeClaude::default();
    let report = run_check(&machine, &claude, VERSION);
    let rule = format!(
        "Read(/{}/.local/share/tasket/attachments/**)",
        machine.home.display()
    );
    assert!(matches!(
        &report.claude_code.read_rules[..],
        [found] if found.state == ReadRuleState::Missing && found.rules == [rule.clone()]
    ));
    assert!(
        report.lines().contains(
            &"~/.claude/settings.json (~/.claude, ~/.claude-personal): attachments: Claude Code \
          asks before it reads one"
                .to_owned()
        )
    );

    plan(&report).apply(Some(&claude)).unwrap();

    let settings = machine.home.join(".claude/settings.json");
    assert_eq!(
        fs::read_to_string(&settings).unwrap(),
        format!(
            "{{\n  \"permissions\": {{\n    \"defaultMode\": \"plan\",\n    \"allow\": [\n      \"Bash(ls:*)\",\n      \"{rule}\"\n    ],\n    \"deny\": [\"Read(./.env)\"]\n  }},\n  \"model\": \"opus\"\n}}\n"
        )
    );
    let after = run_check(&machine, &claude, VERSION);
    assert_eq!(after.claude_code.read_rules[0].state, ReadRuleState::SetUp);

    removal(&after).apply(Some(&claude)).unwrap();
    assert_eq!(fs::read_to_string(&settings).unwrap(), own);
}

#[test]
fn a_data_dir_behind_a_link_gets_a_rule_for_each_of_its_paths() {
    let machine = machine(SETTINGS);
    let real = machine.home.join("disk/tasket");
    fs::create_dir_all(&real).unwrap();
    fs::create_dir_all(machine.data.parent().unwrap()).unwrap();
    symlink(&real, &machine.data).unwrap();
    let claude = FakeClaude::default();
    let report = run_check(&machine, &claude, VERSION);
    let home = machine.home.display();
    let rules = [
        format!("Read(/{home}/.local/share/tasket/attachments/**)"),
        format!("Read(/{home}/disk/tasket/attachments/**)"),
    ];
    assert_eq!(report.claude_code.read_rules[0].rules, rules);

    // One of the two is not enough, and install adds the other.
    let settings = machine.home.join(".claude/settings.json");
    fs::write(
        &settings,
        json!({"permissions": {"allow": [rules[0]]}}).to_string(),
    )
    .unwrap();
    let report = run_check(&machine, &claude, VERSION);
    assert!(matches!(
        &report.claude_code.read_rules[0].state,
        ReadRuleState::Partly { there, missing } if *there == rules[0] && *missing == rules[1]
    ));
    let planned = plan(&report);
    // The change names what it adds, not the rule that is there.
    let adding = planned.changes.last().unwrap().describe(&machine.home);
    assert!(adding.ends_with(&format!(
        "let Claude Code read attachments without asking: allow `{}`",
        rules[1]
    )));
    planned.apply(Some(&claude)).unwrap();
    let written: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(written["permissions"]["allow"], json!(rules));
    let after = run_check(&machine, &claude, VERSION);
    assert_eq!(after.claude_code.read_rules[0].state, ReadRuleState::SetUp);

    removal(&after).apply(Some(&claude)).unwrap();
    let left: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(left.get("permissions"), None);
}

#[test]
fn permissions_of_another_shape_are_left_alone_and_hold_nothing_else_up() {
    let machine = machine("{\n  \"permissions\": {\"allow\": \"everything\"}\n}\n");
    let claude = FakeClaude::default();
    let report = run_check(&machine, &claude, VERSION);

    let planned = plan(&report);

    assert!(matches!(
        &planned.skipped[..],
        [Skip::ReadRuleLeft { reason, .. }] if reason == "`permissions.allow` is not a list"
    ));
    assert!(!planned.skipped[0].is_blocking(false));
    assert_eq!(
        planned.skipped[0].describe(&machine.home),
        "~/.claude/settings.json: rule for reading attachments left alone: \
         `permissions.allow` is not a list"
    );
    assert_eq!(planned.shortfall(&report), None);
    planned.apply(Some(&claude)).unwrap();
    let after = run_check(&machine, &claude, VERSION);
    assert!(after.claude_code.is_set_up(VERSION));
    assert!(removal(&after).skipped.is_empty());
}

#[test]
fn a_rule_that_cannot_be_written_holds_nothing_up_and_is_planned_again() {
    let machine = machine("{}");
    let claude = FakeClaude::default();
    let report = run_check(&machine, &claude, VERSION);
    assert!(report.claude_code.lacks_read_rule());
    let planned = plan(&report);
    // Since the check, the file's permissions took a shape the rule does not join.
    let settings = machine.home.join(".claude/settings.json");
    fs::write(&settings, "{\"permissions\": {\"allow\": \"everything\"}}").unwrap();

    let unmade = planned.apply(Some(&claude)).unwrap();

    assert_eq!(unmade.len(), 1);
    assert_eq!(unmade[0].at, planned.changes.len() - 1);
    let said = unmade[0].to_string();
    assert!(
        said.starts_with(
            "the rule for reading attachments was not added, so Claude Code asks before it \
             reads one: "
        ) && said.ends_with("settings.json: `permissions.allow` is not a list"),
        "{said}"
    );
    let after = run_check(&machine, &claude, VERSION);
    assert!(after.claude_code.is_set_up(VERSION));

    // Once the file takes the rule, the next install adds it and has nothing else to do.
    let mut mended: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    mended.as_object_mut().unwrap().remove("permissions");
    fs::write(&settings, mended.to_string()).unwrap();
    let report = run_check(&machine, &claude, VERSION);
    assert!(report.claude_code.lacks_read_rule());
    let again = plan(&report);
    assert!(matches!(&again.changes[..], [Change::AllowReading { .. }]));
    assert!(again.apply(Some(&claude)).unwrap().is_empty());
    let after = run_check(&machine, &claude, VERSION);
    assert!(!after.claude_code.lacks_read_rule());
    assert_eq!(after.claude_code.read_rules[0].state, ReadRuleState::SetUp);
}

#[test]
fn read_only_settings_are_told_of_the_rule_and_not_written() {
    // As a configuration manager keeps them, with the status line of an earlier install.
    let machine = machine("{}");
    let home = machine.home.display().to_string();
    let settings = machine.home.join(".claude/settings.json");
    let kept = json!({"statusLine": {
        "type": "command",
        "command": format!("{home}/.cargo/bin/tasket statusline"),
        "refreshInterval": 5,
    }})
    .to_string();
    fs::write(&settings, &kept).unwrap();
    let mut mode = fs::metadata(&settings).unwrap().permissions();
    mode.set_readonly(true);
    fs::set_permissions(&settings, mode).unwrap();
    let claude = FakeClaude::default();
    let report = run_check(&machine, &claude, VERSION);
    let found = &report.claude_code.read_rules[0];
    assert!(found.read_only && found.state == ReadRuleState::Missing);
    assert_eq!(
        found.describe(),
        "attachments: Claude Code asks before it reads one, and settings.json is read-only"
    );

    let planned = plan(&report);

    let left: Vec<String> = planned
        .skipped
        .iter()
        .map(|skip| skip.describe(&machine.home))
        .collect();
    assert_eq!(
        left,
        [
            "~/.claude/settings.json: status line of an earlier install left alone: the file \
             is read-only; take `statusLine` out where it is made"
                .to_owned(),
            format!(
                "~/.claude/settings.json: rule for reading attachments left alone: the file is \
                 read-only; allow `Read(/{home}/.local/share/tasket/attachments/**)` where it \
                 is made"
            ),
        ]
    );
    assert!(planned.skipped.iter().all(|skip| !skip.is_blocking(false)));
    assert_eq!(planned.shortfall(&report), None);
    assert!(!report.claude_code.lacks_read_rule());
    planned.apply(Some(&claude)).unwrap();
    assert_eq!(fs::read_to_string(&settings).unwrap(), kept);
    let after = run_check(&machine, &claude, VERSION);
    assert!(after.claude_code.is_set_up(VERSION));
    assert!(plan(&after).is_empty());

    // With the rule added where the file is made, Uninstall leaves it to that place too.
    let rule = format!("Read(/{home}/.local/share/tasket/attachments/**)");
    let with_rule = json!({
        "statusLine": {"type": "command", "command": "ccline"},
        "permissions": {"allow": [rule]},
    })
    .to_string();
    fs::remove_file(&settings).unwrap();
    fs::write(&settings, &with_rule).unwrap();
    let mut mode = fs::metadata(&settings).unwrap().permissions();
    mode.set_readonly(true);
    fs::set_permissions(&settings, mode).unwrap();
    let report = run_check(&machine, &claude, VERSION);
    let removing = removal(&report);
    assert!(
        removing
            .skipped
            .iter()
            .any(|skip| skip.describe(&machine.home)
                == format!(
                    "~/.claude/settings.json: rule for reading attachments left alone: the \
                     file is read-only; take `{rule}` out where it is made"
                ))
    );
    assert_eq!(removing.shortfall(&report), None);
    removing.apply(Some(&claude)).unwrap();
    assert_eq!(fs::read_to_string(&settings).unwrap(), with_rule);
}

#[test]
fn removal_leaves_what_is_not_tasket_s_and_what_cannot_be_read() {
    let other = "{\n  \"statusLine\": {\"type\": \"command\", \"command\": \"ccline\"}\n}\n";
    let machine = machine(other);
    let claude = FakeClaude {
        fail_for: Some(machine.home.join(".claude-personal")),
        ..FakeClaude::default()
    };
    // A checkout's marketplace, as while developing Tasket.
    claude.dirs.borrow_mut().insert(
        machine.home.join(".claude"),
        DirState {
            marketplace: Some(PathBuf::from("/src/tasket/integrations/claude-code")),
            plugin: None,
        },
    );
    let report = run_check(&machine, &claude, VERSION);

    let removing = removal(&report);

    assert!(removing.is_empty(), "{:?}", removing.changes);
    assert!(matches!(
        &removing.skipped[..],
        [Skip::Unknown { config_dir, .. }] if config_dir.path().ends_with(".claude-personal")
    ));
    assert_eq!(
        removing.shortfall(&report),
        Some("Tasket is not removed from what is left alone")
    );
}

#[test]
fn the_plugin_files_stay_while_a_config_dir_is_left_alone() {
    let machine = machine(SETTINGS);
    let claude = FakeClaude::default();
    plan(&run_check(&machine, &claude, VERSION))
        .apply(Some(&claude))
        .unwrap();
    let is_file_removal = |change: &Change| matches!(change, Change::RemovePluginFiles { .. });

    // A dir whose plugin state cannot be read.
    let failing = FakeClaude {
        dirs: RefCell::new(claude.dirs.borrow().clone()),
        fail_for: Some(machine.home.join(".claude-personal")),
        ..FakeClaude::default()
    };
    let left = removal(&run_check(&machine, &failing, VERSION));
    assert!(
        !left.changes.iter().any(is_file_removal),
        "{:?}",
        left.changes
    );
}

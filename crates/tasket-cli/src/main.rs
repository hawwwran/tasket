//! The `tasket` command (plan section 8, CLI).

mod bridge;
mod extension;
mod hooks;
mod install;
mod open;
mod output;
mod process;
mod project;
mod remove;
mod service;
mod statusline;
mod user;
mod watch;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use clap::{Parser, Subcommand};
use tasket_client::Client;
use tasket_types::paths::DataDir;
use tasket_types::{AutoTake, DEFAULT_PORT, TaskId};

use crate::output::say;

#[derive(Parser)]
#[command(
    name = "tasket",
    version,
    about = "A task queue between you and your coding agents"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server. Other commands start one in the background when none runs.
    Serve {
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        /// No desktop notifications, as for a server run by tests.
        #[arg(long)]
        no_notifications: bool,
    },
    /// Queue a task; without TEXT, the task is read from standard input.
    Add(user::Add),
    /// List tasks: the open ones unless told otherwise.
    Ls(user::Ls),
    /// Show a task with its discussion.
    Show { id: TaskId },
    /// Comment on a task. On a task with a question, the comment answers it.
    Comment {
        id: TaskId,
        /// The comment of the task this one answers, as `tasket show` names it: c31.
        #[arg(long, value_name = "COMMENT")]
        reply_to: Option<String>,
        /// Attach a file, such as a screenshot or a log. Give it once per file. With one,
        /// the comment needs no text.
        #[arg(long, value_name = "FILE")]
        attach: Vec<PathBuf>,
        #[arg(required_unless_present = "attach")]
        text: Vec<String>,
    },
    /// Delete a task for good, with its comments and its files.
    Rm {
        id: TaskId,
        /// Delete without asking first.
        #[arg(long)]
        yes: bool,
    },
    /// List the questions agents wait on you for.
    Questions,
    /// List the agents.
    Agents {
        /// Also agents whose session ended.
        #[arg(long)]
        all: bool,
    },
    /// Bring the desktop app's window forward, or start the app.
    Open,
    /// Pause an agent's queue: it finishes the tasks it holds and takes nothing new.
    Pause { name: String },
    /// Resume an agent's queue.
    Resume { name: String },
    /// Set what an agent takes by itself: `named` (tasks for it) or
    /// `named_and_project` (also its project's unassigned tasks).
    Auto { name: String, scope: AutoTake },
    /// List the projects and the pages that belong to them.
    Projects,
    /// Pair the browser extension: prints the port and a code to enter in its options.
    Pair(user::Pair),
    /// The MCP server an agent's client runs over standard input and output.
    Mcp,
    /// A Claude Code or Codex hook, with the hook's JSON on standard input.
    Hook {
        event: hooks::Event,
        /// The client that runs the hook; their answers differ.
        #[arg(long, value_enum, default_value_t = hooks::HookClient::ClaudeCode)]
        client: hooks::HookClient,
    },
    /// The agent's line, with Claude Code's JSON on standard input: for the plugin's
    /// module, or as the statusLine command where Claude Code has no hooks modules.
    Statusline {
        /// Print the name and what follows it as JSON, for the plugin's module.
        #[arg(long)]
        json: bool,
        /// Changes nothing here: it marks a statusLine entry as set by hand, which
        /// tasket install leaves alone.
        #[arg(long)]
        keep: bool,
    },
    /// Claude Code's plugin monitor: prints a line when the session's agent sits idle
    /// with a task to take, or gets a comment in the middle of a turn.
    Watch {
        /// Each line as JSON, `{"text", "in_turn"}`, for the plugin's hooks module, which
        /// hands news of a turn into that turn.
        #[arg(long)]
        json: bool,
    },
    /// Set up Tasket in Claude Code (the plugin), or check what is
    /// set up where.
    Install(install::Install),
    /// Take Tasket out of Claude Code (the plugin and a status line that runs tasket), or with
    /// `everything` off this computer.
    Uninstall(install::Uninstall),
    /// Start the server at login, with a systemd user unit.
    Service(service::Service),
    /// Have Chrome and Brave install the browser extension and keep it up to date.
    Extension(extension::Extension),
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let outcome = match cli.command {
        // These need no server and have exit codes of their own.
        Command::Install(install) => install::run(install),
        Command::Uninstall(uninstall) => install::uninstall(uninstall),
        Command::Service(service) => service::run(service),
        Command::Extension(extension) => extension::run(extension),
        Command::Serve {
            port,
            no_notifications,
        } => data_dir().and_then(|data| serve(data, port, !no_notifications)),
        command => run(command).map(|()| ExitCode::SUCCESS),
    };
    match outcome {
        Ok(code) => code,
        Err(err) => {
            eprintln!("tasket: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> anyhow::Result<()> {
    match command {
        // These two run inside the user's Claude Code or Codex session, which a failure
        // here must not disturb: the hook reports it, the status line says it is offline.
        Command::Hook { event, client } => {
            if let Err(err) = hook(event, client) {
                eprintln!("tasket hook: {err:#}");
            }
            Ok(())
        }
        Command::Statusline { json, keep: _ } => {
            let seen = DataDir::locate()
                .zip(runtime().ok())
                .map_or(statusline::Seen::Offline, |(data, runtime)| {
                    runtime.block_on(statusline::seen(&data, json))
                });
            say!("{}", if json { seen.json() } else { seen.line() });
            Ok(())
        }
        Command::Watch { json } => {
            let data = data_dir()?;
            runtime()?.block_on(watch::run(&data, json))
        }
        command => runtime()?.block_on(connected(command, data_dir()?, current_exe()?)),
    }
}

fn data_dir() -> anyhow::Result<DataDir> {
    DataDir::locate().context("no home directory to keep Tasket's data in")
}

fn current_exe() -> anyhow::Result<PathBuf> {
    std::env::current_exe().context("finding the tasket binary")
}

fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

fn hook(event: hooks::Event, client: hooks::HookClient) -> anyhow::Result<()> {
    let (data, exe) = (data_dir()?, current_exe()?);
    runtime()?.block_on(hooks::run(&data, &exe, event, client))
}

/// The commands that need the server, which they start when none runs.
async fn connected(command: Command, data: DataDir, exe: PathBuf) -> anyhow::Result<()> {
    let client = Client::connect_or_start(&data, &exe).await?;
    match command {
        Command::Add(add) => user::add(&client, add).await,
        Command::Ls(ls) => user::ls(&client, ls).await,
        Command::Show { id } => user::show(&client, id, &data.attachments()).await,
        Command::Comment {
            id,
            reply_to,
            attach,
            text,
        } => {
            let text = text.join(" ");
            user::comment(&client, id, reply_to.as_deref(), &text, &attach).await
        }
        Command::Rm { id, yes } => user::rm(&client, id, yes).await,
        Command::Questions => user::questions(&client).await,
        Command::Agents { all } => user::agents(&client, all).await,
        Command::Pause { name } => user::set_paused(&client, &name, true).await,
        Command::Resume { name } => user::set_paused(&client, &name, false).await,
        Command::Auto { name, scope } => user::auto(&client, &name, scope).await,
        Command::Projects => user::projects(&client).await,
        Command::Open => open::run(&client, &exe).await,
        Command::Pair(pair) => user::pair(&client, pair).await,
        Command::Mcp => bridge::run(client, data, exe).await,
        Command::Serve { .. }
        | Command::Hook { .. }
        | Command::Statusline { .. }
        | Command::Watch { .. }
        | Command::Install(_)
        | Command::Uninstall(_)
        | Command::Service(_)
        | Command::Extension(_) => unreachable!("main and run handle these"),
    }
}

fn serve(data: DataDir, port: u16, notifications: bool) -> anyhow::Result<ExitCode> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing_subscriber::filter::LevelFilter::INFO)
        .init();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let config = tasket_server::Config {
        data,
        port,
        notifications,
    };
    match runtime.block_on(tasket_server::serve(config)) {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(err @ tasket_server::ServeError::AlreadyRunning(_)) => {
            eprintln!("tasket: {err}");
            Ok(ExitCode::from(service::ALREADY_RUNNING))
        }
        Err(err) => Err(err.into()),
    }
}

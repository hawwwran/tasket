//! The `tasket` command (plan section 8, CLI).

mod bridge;
mod process;
mod project;
mod user;

use std::process::ExitCode;

use anyhow::Context;
use clap::{Parser, Subcommand};
use tasket_client::Client;
use tasket_types::paths::DataDir;
use tasket_types::{AutoTake, DEFAULT_PORT, TaskId};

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
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// List the agents.
    Agents {
        /// Also agents whose session ended.
        #[arg(long)]
        all: bool,
    },
    /// Pause an agent's queue: it finishes its current task and takes nothing new.
    Pause { name: String },
    /// Resume an agent's queue.
    Resume { name: String },
    /// Set what an agent takes by itself: `named` (tasks for it) or
    /// `named_and_project` (also its project's unassigned tasks).
    Auto { name: String, scope: AutoTake },
    /// The MCP server an agent's client runs over standard input and output.
    Mcp,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tasket: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> anyhow::Result<()> {
    let data = DataDir::locate().context("no home directory to keep Tasket's data in")?;
    if let Command::Serve { port } = command {
        return serve(data, port);
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let exe = std::env::current_exe().context("finding the tasket binary")?;
        let client = Client::connect_or_start(&data, &exe).await?;
        match command {
            Command::Serve { .. } => unreachable!("handled above"),
            Command::Add(add) => user::add(&client, add).await,
            Command::Ls(ls) => user::ls(&client, ls).await,
            Command::Show { id } => user::show(&client, id).await,
            Command::Comment { id, text } => user::comment(&client, id, &text.join(" ")).await,
            Command::Agents { all } => user::agents(&client, all).await,
            Command::Pause { name } => user::set_paused(&client, &name, true).await,
            Command::Resume { name } => user::set_paused(&client, &name, false).await,
            Command::Auto { name, scope } => user::auto(&client, &name, scope).await,
            Command::Mcp => bridge::run(client, data.clone(), exe.clone()).await,
        }
    })
}

fn serve(data: DataDir, port: u16) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing_subscriber::filter::LevelFilter::INFO)
        .init();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let config = tasket_server::Config { data, port };
    runtime.block_on(tasket_server::serve(config))?;
    Ok(())
}

//! `tasket open`: brings the desktop app's window forward, or starts the app when none
//! runs (plan section 10, One instance).

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::Context;
use tasket_client::Client;
use tasket_types::paths;

pub(crate) async fn run(client: &Client, exe: &Path) -> anyhow::Result<()> {
    if client.focus_app().await?.running {
        return Ok(());
    }
    let app = paths::sibling_or_on_path(exe, "tasket-app")
        .context("tasket-app is neither next to tasket nor on PATH")?;
    let mut command = Command::new(&app);
    // Nothing of the terminal: the app outlives this command.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
        .spawn()
        .with_context(|| format!("starting {}", app.display()))?;
    Ok(())
}

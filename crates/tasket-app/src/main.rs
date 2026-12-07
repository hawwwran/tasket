//! `tasket-app`: the Tasket desktop app (plan section 10). A client of the server like any
//! other: it reads the token from the data dir and follows the event stream, so every
//! view is live. One runs per user; a second start brings the first one's window forward.

mod agents;
mod app;
mod host;
mod integrations;
mod link;
mod model;
mod queue;
mod target;
mod task;
mod ui;
#[cfg(test)]
mod view_tests;

use std::fs::{File, OpenOptions, TryLockError};
use std::time::{Duration, Instant};

use anyhow::Context;

use tasket_client::Client;
use tasket_types::paths::DataDir;

use crate::app::App;
use crate::host::Host;

/// How long a second start keeps asking a first app that is still starting.
const FORWARD_WAIT: Duration = Duration::from_secs(10);
const FORWARD_POLL: Duration = Duration::from_millis(200);

fn main() -> anyhow::Result<()> {
    let data = DataDir::locate().context("no home directory to keep Tasket's data in")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let host = Host::find(&data);
    // When no server can be reached the window opens anyway, says so and keeps trying.
    let client = runtime.block_on(start_server(&data, host.as_ref().ok()));
    // Held while the app runs.
    let _lock = match lock(&data) {
        Lock::Held(file) => Some(file),
        Lock::Taken => {
            if let Some(client) = client {
                runtime.block_on(bring_forward(&client));
            }
            return Ok(());
        }
        Lock::Failed(err) => {
            eprintln!("tasket-app: {err}; a second start may open a second window");
            None
        }
    };
    drop(runtime);
    iced::daemon(
        move || App::boot(data.clone(), host.clone()),
        App::update,
        App::view,
    )
    .title(App::title)
    .theme(App::theme)
    .subscription(App::subscription)
    .run()?;
    Ok(())
}

/// Starts the server with the host's `tasket` when none runs.
async fn start_server(data: &DataDir, host: Option<&Host>) -> Option<Client> {
    match host {
        Some(host) => Client::connect_or_start_with(data, host.server_launcher())
            .await
            .ok(),
        None => Client::connect(data).await.ok(),
    }
}

enum Lock {
    Held(File),
    /// Another app runs, or is starting.
    Taken,
    Failed(String),
}

/// One app per user (plan section 10, One instance). A lock rather than the server
/// decides, as an app that started a moment ago does not follow the event stream yet.
fn lock(data: &DataDir) -> Lock {
    let path = data.app_lock();
    let opened = data.create().and_then(|()| {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
    });
    let file = match opened {
        Ok(file) => file,
        Err(err) => return Lock::Failed(format!("opening {}: {err}", path.display())),
    };
    match file.try_lock() {
        Ok(()) => Lock::Held(file),
        Err(TryLockError::WouldBlock) => Lock::Taken,
        Err(TryLockError::Error(err)) => Lock::Failed(format!("locking {}: {err}", path.display())),
    }
}

/// Asks the app holding the lock to bring its window forward, waiting for one that is
/// still starting to follow the event stream.
async fn bring_forward(client: &Client) {
    let deadline = Instant::now() + FORWARD_WAIT;
    while Instant::now() < deadline {
        if client.focus_app().await.is_ok_and(|focus| focus.running) {
            return;
        }
        tokio::time::sleep(FORWARD_POLL).await;
    }
}

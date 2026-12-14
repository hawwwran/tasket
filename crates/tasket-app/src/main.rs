//! `tasket-app`: the Tasket desktop app (plan section 10). A client of the server like any
//! other: it reads the token from the data dir and follows the event stream, so every
//! view is live. One runs per user; a second start brings the first one's window forward.

mod agents;
mod app;
mod apps;
mod attach;
mod chat;
mod choices;
mod clip;
mod desktop;
mod host;
mod integrations;
mod lanes;
mod link;
mod model;
mod portal;
mod prefs;
mod queue;
mod roll;
mod session;
mod settings;
mod target;
mod task;
mod theme;
mod ui;
mod update;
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
/// How often a second start asks, and a restarted one tries the lock.
const FORWARD_POLL: Duration = Duration::from_millis(200);
/// How long a restarted app waits for the old one, which ends once its requests (10 s
/// at most each) and an install under way (300 s at most) are through.
const RESTART_WAIT: Duration = Duration::from_secs(600);

/// Given by the app that restarts itself after an update (update module): the new one waits
/// for the old one to end instead of bringing its window forward.
pub(crate) const RESTARTED: &str = "--restarted";

fn main() -> anyhow::Result<()> {
    session::prefer_x11();
    let data = DataDir::locate().context("no home directory to keep Tasket's data in")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let host = Host::find(&data);
    // When no server can be reached the window opens anyway, says so and keeps trying.
    let client = runtime.block_on(start_server(&data, host.as_ref().ok()));
    let restarted = std::env::args_os().skip(1).any(|arg| arg == RESTARTED);
    // Held while the app runs.
    let _lock = match lock(&data, restarted.then_some(RESTART_WAIT)) {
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
    .settings(theme::settings())
    .title(App::title)
    .theme(App::theme)
    .subscription(App::subscription)
    .run()
    .context(session::way_out())?;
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
/// `wait`, for a restarted app: the app that holds it is ending, so it is waited for.
fn lock(data: &DataDir, wait: Option<Duration>) -> Lock {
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
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Lock::Held(file),
            Err(TryLockError::WouldBlock) if let Some(wait) = wait => {
                // The old app ignores a forward, being on its way out: this one opens.
                if started.elapsed() >= wait {
                    return Lock::Failed(format!(
                        "the app before the update did not end within {} s",
                        wait.as_secs()
                    ));
                }
                std::thread::sleep(FORWARD_POLL);
            }
            Err(TryLockError::WouldBlock) => return Lock::Taken,
            Err(TryLockError::Error(err)) => {
                return Lock::Failed(format!("locking {}: {err}", path.display()));
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restarted_app_waits_for_the_one_that_ends() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::at(dir.path().join("data"));
        let Lock::Held(first) = lock(&data, None) else {
            panic!("the first app gets the lock");
        };
        assert!(matches!(lock(&data, None), Lock::Taken));
        let ending = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(first);
        });
        assert!(matches!(
            lock(&data, Some(Duration::from_secs(5))),
            Lock::Held(_)
        ));
        ending.join().unwrap();
    }
}

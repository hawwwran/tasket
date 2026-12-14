//! `tasket serve`: the one process that owns the database (plan section 4).
//!
//! It listens on 127.0.0.1 only, checks the `Host` header against DNS rebinding,
//! refuses requests from any `Origin` but a paired extension's, and wants a bearer
//! token (the data dir's, or a paired extension's own) on everything but `/health`,
//! the page at `/` and `/pair`.

mod apps;
mod attachments;
mod extract;
mod files;
mod folders;
mod guard;
mod notify;
mod pairing;
mod routes;
mod secret;
mod state;
mod stream;

use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use tasket_core::{Store, now};
use tasket_types::paths::DataDir;
use tasket_types::{PROBE_CALLS, ServerEntry, ServerInfo};
use tokio::net::TcpListener;
use tokio::sync::watch;

pub use state::AppState;

#[derive(Debug, Clone)]
pub struct Config {
    pub data: DataDir,
    pub port: u16,
    /// Desktop notifications of agents' questions and finished tasks.
    pub notifications: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error("a Tasket server already runs for {0}")]
    AlreadyRunning(String),
    #[error("port {0} is taken; set another one with --port")]
    PortTaken(u16),
    #[error("{what}: {source}")]
    Io {
        what: String,
        #[source]
        source: io::Error,
    },
    #[error("database: {0}")]
    Store(#[from] tasket_core::CoreError),
}

pub(crate) fn io_error(what: impl Into<String>) -> impl FnOnce(io::Error) -> ServeError {
    let what = what.into();
    move |source| ServeError::Io { what, source }
}

/// Runs until Ctrl+C or SIGTERM.
pub async fn serve(config: Config) -> Result<(), ServeError> {
    config.data.create().map_err(io_error(format!(
        "creating {}",
        config.data.path().display()
    )))?;
    let _lock = files::lock(&config.data)?;
    let token = files::load_or_create_token(&config.data)?;
    let listener = TcpListener::bind(("127.0.0.1", config.port))
        .await
        .map_err(|err| match err.kind() {
            io::ErrorKind::AddrInUse => ServeError::PortTaken(config.port),
            _ => io_error("binding the port")(err),
        })?;
    // Differs from the configured one for port 0, which lets the OS pick.
    let port = listener
        .local_addr()
        .map_err(io_error("reading the bound port"))?
        .port();
    files::private_database(&config.data)?;
    let mut store = Store::open(&config.data.database())?;
    attachments::housekeeping(&mut store, &config.data.attachments(), true, now())?;
    // Nobody follows the stream yet; the next store call would broadcast them late.
    store.take_events();
    let (stop_tx, stop_rx) = watch::channel(false);
    let mut state = AppState::new(store, token, port, stop_rx, config.data.attachments())?;
    state.notifications = config.notifications;
    tokio::spawn(housekeeping(state.clone()));
    tokio::spawn(apps::sweep(state.clone()));

    let info = ServerInfo {
        port,
        pid: std::process::id(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    files::write_server_info(&config.data, &info)?;
    let entry = ServerEntry {
        data_dir: std::fs::canonicalize(config.data.path())
            .unwrap_or_else(|_| config.data.path().to_owned()),
        port,
        pid: info.pid,
        version: info.version.clone(),
        probe: PROBE_CALLS,
    };
    let listed = files::list(&entry);
    tracing::info!(port, data = %config.data.path().display(), "Tasket server ready");

    let served = axum::serve(listener, router(state))
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            // Ends the event streams, which would otherwise keep the shutdown waiting.
            let _ = stop_tx.send(true);
        })
        .await
        .map_err(io_error("serving"));
    files::remove_server_info(&config.data, &info);
    if let Some(folder) = &listed {
        files::unlist(folder, &entry);
    }
    served
}

pub fn router(state: AppState) -> Router {
    routes::routes()
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            guard::guard,
        ))
        .with_state(state)
}

async fn housekeeping(state: AppState) {
    // Hourly, so an upload no task takes goes soon after its day is up.
    let mut hourly = tokio::time::interval(Duration::from_secs(60 * 60));
    hourly.tick().await;
    loop {
        hourly.tick().await;
        let dir = Arc::clone(&state.attachments);
        let tidied = state
            .run(move |store| attachments::housekeeping(store, &dir, false, now()))
            .await;
        if let Err(err) = tidied {
            tracing::warn!("housekeeping failed: {err}");
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

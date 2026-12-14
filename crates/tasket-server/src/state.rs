use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tasket_core::{CoreError, Store};
use tasket_types::{ApiError, ConnectedApp, Event, NewCapture};
use tokio::sync::{broadcast, watch};

use crate::apps::Apps;
use crate::pairing::Pairings;

/// Events a slow stream may fall behind by before it is told to reload.
const EVENT_BUFFER: usize = 1024;
/// Signals a desktop app's stream may fall behind by. A lagging one gets the apps as they
/// are then; a focus request or a pick it missed is lost.
const SIGNAL_BUFFER: usize = 16;

/// What only the desktop app's event stream brings, with no id and never stored.
#[derive(Debug, Clone)]
pub(crate) enum AppSignal {
    /// Bring the window forward: another start of the app asked for it.
    Focus,
    /// The apps with tasket-probe that wait for requests, after one came or went.
    Apps(Vec<ConnectedApp>),
    /// What the user picked in such an app, to be filed.
    Picked(Box<NewCapture>),
}

#[derive(Clone)]
pub struct AppState {
    store: Arc<Mutex<Store>>,
    events: broadcast::Sender<Event>,
    pub(crate) token: Arc<str>,
    pub(crate) port: u16,
    pub(crate) pairing: Arc<Pairings>,
    /// Created at the first upload.
    pub(crate) attachments: Arc<Path>,
    /// Turns true when the server shuts down.
    pub(crate) stopping: watch::Receiver<bool>,
    /// Off unless `serve` turns it on, so tests show nothing on the desktop.
    pub(crate) notifications: bool,
    /// To the desktop app. Each app's event stream holds a receiver, so the receivers tell
    /// whether an app runs.
    pub(crate) app_signals: broadcast::Sender<AppSignal>,
    pub(crate) apps: Arc<Apps>,
}

impl AppState {
    pub fn new(
        store: Store,
        token: String,
        port: u16,
        stopping: watch::Receiver<bool>,
        attachments: PathBuf,
    ) -> Result<Self, CoreError> {
        let extensions = store.pairing_tokens()?;
        Ok(Self {
            pairing: Arc::new(Pairings::new(extensions)),
            attachments: attachments.into(),
            store: Arc::new(Mutex::new(store)),
            events: broadcast::channel(EVENT_BUFFER).0,
            token: token.into(),
            port,
            stopping,
            notifications: false,
            app_signals: broadcast::channel(SIGNAL_BUFFER).0,
            apps: Arc::default(),
        })
    }

    /// Runs `work` on the store off the async threads, then broadcasts the events it
    /// committed. Broadcasting under the lock keeps the stream in commit order.
    pub(crate) async fn run<T, F>(&self, work: F) -> Result<T, Failure>
    where
        T: Send + 'static,
        F: FnOnce(&mut Store) -> Result<T, CoreError> + Send + 'static,
    {
        let store = Arc::clone(&self.store);
        let events = self.events.clone();
        tokio::task::spawn_blocking(move || {
            let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
            let outcome = work(&mut store);
            for event in store.take_events() {
                // No subscriber is fine: nobody follows the stream right now.
                let _ = events.send(event);
            }
            outcome
        })
        .await
        .map_err(|err| Failure::internal(format!("store task: {err}")))?
        .map_err(Failure::from)
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }
}

/// An error answer: status code and `ApiError` body.
#[derive(Debug)]
pub struct Failure {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl Failure {
    pub(crate) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid", message)
    }

    /// A request axum's extractors turned away, with the status they chose.
    pub(crate) fn rejected(status: StatusCode, message: String) -> Self {
        let code = if status.is_server_error() {
            "internal"
        } else {
            "invalid"
        };
        Self::new(status, code, message)
    }

    pub(crate) fn internal(message: String) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }
}

impl From<CoreError> for Failure {
    fn from(err: CoreError) -> Self {
        match err {
            CoreError::NotFound(_) => Self::not_found(err.to_string()),
            CoreError::Invalid(_) => Self::invalid(err.to_string()),
            CoreError::Conflict(_) => Self::new(StatusCode::CONFLICT, "conflict", err.to_string()),
            CoreError::Db(_) => {
                tracing::error!("{err}");
                Self::internal(err.to_string())
            }
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let body = ApiError {
            code: self.code.to_owned(),
            error: self.message,
        };
        (self.status, Json(body)).into_response()
    }
}

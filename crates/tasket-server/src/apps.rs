//! Apps with tasket-probe built in (plan, Phase 8). An app registers, waits for Tasket's
//! requests and sends what the user picked, which goes on to the desktop app to be filed.
//!
//! An app is known while it waits: each `GET /apps/{id}/requests` holds on until a request
//! comes or `APP_WAIT_SECS` pass, and the app asks again at once. An app whose wait was cut
//! off, as when it quits, is forgotten at once; one that stopped asking, after `LEASE`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use tasket_core::CoreError;
use tasket_types::{
    APP_WAIT_SECS, AppFocus, AppId, AppInfo, AppPick, AppRequests, ConnectedApp, NewCapture,
};
use tokio::sync::{Notify, watch};

use crate::extract::{Body, Segments};
use crate::state::{AppSignal, AppState, Failure};

/// How long an app that stopped asking for requests stays listed.
const LEASE: Duration = Duration::from_secs(60);
const SWEEP_EVERY: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(crate) struct Apps(Mutex<Registry>);

#[derive(Default)]
struct Registry {
    last: AppId,
    apps: BTreeMap<AppId, Known>,
}

struct Known {
    app: AppInfo,
    /// Asked for and not yet handed over.
    pick: bool,
    /// Holds a permit when a request came while the app was not waiting.
    wake: Arc<Notify>,
    waiting: usize,
    seen: Instant,
}

impl Apps {
    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn list(&self) -> Vec<ConnectedApp> {
        self.registry()
            .apps
            .iter()
            .map(|(&id, known)| ConnectedApp {
                id,
                app: known.app.clone(),
            })
            .collect()
    }

    fn register(&self, app: AppInfo) -> ConnectedApp {
        let mut registry = self.registry();
        registry.last += 1;
        let id = registry.last;
        registry.apps.insert(
            id,
            Known {
                app: app.clone(),
                pick: false,
                wake: Arc::new(Notify::new()),
                waiting: 0,
                seen: Instant::now(),
            },
        );
        ConnectedApp { id, app }
    }

    fn connected(&self, id: AppId) -> Option<ConnectedApp> {
        let registry = self.registry();
        let known = registry.apps.get(&id)?;
        Some(ConnectedApp {
            id,
            app: known.app.clone(),
        })
    }

    fn wait_start(&self, id: AppId) -> Option<Arc<Notify>> {
        let mut registry = self.registry();
        let known = registry.apps.get_mut(&id)?;
        known.waiting += 1;
        known.seen = Instant::now();
        Some(Arc::clone(&known.wake))
    }

    /// What was asked of the app while it waited.
    fn wait_end(&self, id: AppId) -> Option<AppRequests> {
        let mut registry = self.registry();
        let known = registry.apps.get_mut(&id)?;
        known.waiting -= 1;
        known.seen = Instant::now();
        Some(AppRequests {
            pick: std::mem::take(&mut known.pick),
        })
    }

    fn ask_pick(&self, id: AppId) -> Option<ConnectedApp> {
        let mut registry = self.registry();
        let known = registry.apps.get_mut(&id)?;
        known.pick = true;
        known.wake.notify_one();
        Some(ConnectedApp {
            id,
            app: known.app.clone(),
        })
    }

    fn forget(&self, id: AppId) -> bool {
        self.registry().apps.remove(&id).is_some()
    }

    /// Forgets the apps that stopped asking; whether there were any.
    fn sweep(&self, now: Instant) -> bool {
        let mut registry = self.registry();
        let before = registry.apps.len();
        registry
            .apps
            .retain(|_, known| known.waiting > 0 || now.duration_since(known.seen) < LEASE);
        registry.apps.len() != before
    }
}

/// Tells the desktop app the apps as they are now.
fn changed(state: &AppState) {
    // No desktop app follows the stream right now: it gets the list when it connects.
    let _ = state.app_signals.send(AppSignal::Apps(state.apps.list()));
}

fn unknown() -> Failure {
    Failure::new(
        axum::http::StatusCode::NOT_FOUND,
        "unknown_app",
        "no app has this id; it was forgotten, so register again",
    )
}

pub(crate) async fn register(
    State(state): State<AppState>,
    Body(app): Body<AppInfo>,
) -> Json<ConnectedApp> {
    let connected = state.apps.register(app);
    changed(&state);
    Json(connected)
}

pub(crate) async fn list(State(state): State<AppState>) -> Json<Vec<ConnectedApp>> {
    Json(state.apps.list())
}

pub(crate) async fn requests(
    State(state): State<AppState>,
    Segments(id): Segments<AppId>,
) -> Result<Json<AppRequests>, Failure> {
    let wake = state.apps.wait_start(id).ok_or_else(unknown)?;
    let mut cut_off = CutOff {
        state: Some(state.clone()),
        id,
    };
    let mut stopping = state.stopping.clone();
    tokio::select! {
        () = wake.notified() => {}
        () = tokio::time::sleep(Duration::from_secs(APP_WAIT_SECS)) => {}
        // The server waits for every request before it stops.
        () = shutdown(&mut stopping) => {}
    }
    cut_off.state = None;
    state.apps.wait_end(id).map(Json).ok_or_else(unknown)
}

/// Forgets the app when its wait is dropped before it ends: the app closed the connection.
struct CutOff {
    state: Option<AppState>,
    id: AppId,
}

impl Drop for CutOff {
    fn drop(&mut self) {
        if let Some(state) = self.state.take()
            && state.apps.forget(self.id)
        {
            changed(&state);
        }
    }
}

async fn shutdown(stopping: &mut watch::Receiver<bool>) {
    if stopping.wait_for(|stopping| *stopping).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// The desktop app asks the app to start picking.
pub(crate) async fn pick(
    State(state): State<AppState>,
    Segments(id): Segments<AppId>,
) -> Result<Json<ConnectedApp>, Failure> {
    state.apps.ask_pick(id).map(Json).ok_or_else(unknown)
}

/// Hands what the user picked to the desktop app, which brings its window forward with it.
/// The uploads go with their records, for the app to show them waiting under the box of
/// the new task, which takes them.
pub(crate) async fn capture(
    State(state): State<AppState>,
    Segments(id): Segments<AppId>,
    Body(NewCapture {
        capture,
        attachments,
    }): Body<NewCapture>,
) -> Result<Json<AppFocus>, Failure> {
    state.apps.connected(id).ok_or_else(unknown)?;
    let attachments = state
        .run(move |store| {
            let records = attachments.into_iter().map(|id| store.attachment(id));
            let records = records.collect::<Result<Vec<_>, _>>()?;
            match records.iter().find(|record| record.task.is_some()) {
                Some(taken) => Err(CoreError::Conflict(format!(
                    "attachment {} is a task's already",
                    taken.id
                ))),
                None => Ok(records),
            }
        })
        .await?;
    let pick = AppPick {
        capture,
        attachments,
    };
    let running = state
        .app_signals
        .send(AppSignal::Picked(Box::new(pick)))
        .is_ok();
    Ok(Json(AppFocus { running }))
}

pub(crate) async fn sweep(state: AppState) {
    let mut every = tokio::time::interval(SWEEP_EVERY);
    loop {
        every.tick().await;
        if state.apps.sweep(Instant::now()) {
            changed(&state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> AppInfo {
        AppInfo {
            name: "bakkit".into(),
            pid: 7,
            toolkit: "iced 0.14".into(),
            title: None,
        }
    }

    #[test]
    fn an_app_that_stopped_asking_is_forgotten_after_its_lease() {
        let apps = Apps::default();
        let waiting = apps.register(app()).id;
        let idle = apps.register(app()).id;
        apps.wait_start(waiting).unwrap();
        let later = Instant::now() + LEASE + Duration::from_secs(1);
        assert!(apps.sweep(later));
        let left: Vec<AppId> = apps.list().iter().map(|app| app.id).collect();
        assert_eq!(left, [waiting]);
        assert!(apps.wait_end(idle).is_none());
        assert!(!apps.sweep(Instant::now()));
    }

    #[test]
    fn a_pick_asked_between_two_waits_is_handed_over_once() {
        let apps = Apps::default();
        let id = apps.register(app()).id;
        apps.ask_pick(id).unwrap();
        apps.wait_start(id).unwrap();
        assert!(apps.wait_end(id).unwrap().pick);
        apps.wait_start(id).unwrap();
        assert!(!apps.wait_end(id).unwrap().pick);
    }
}

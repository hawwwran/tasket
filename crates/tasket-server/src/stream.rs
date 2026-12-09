//! `GET /events`: the server-sent stream of changes.
//!
//! A client connects, waits for `ready`, then loads what it shows and applies every
//! `change` after that, in order. Each change carries the whole entity, so one older
//! than what the client loaded is overwritten by a later one. A client that lost the
//! connection resumes with `Last-Event-ID` (or `?after=`); `reload` tells it that
//! events it missed are gone, so it loads everything again.
//!
//! The desktop app follows it with `?app=true`, which also brings it `focus`, with no id
//! and never stored: another start of the app asks it to bring its window forward.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::time::Duration;

use axum::Extension;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::sse::{self, KeepAlive, Sse};
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use tasket_core::Replay;
use tasket_types::{Event, EventId, PairingId};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::watch;

use crate::extract::Params;
use crate::guard::Caller;
use crate::state::{AppState, Failure};

const KEEP_ALIVE: Duration = Duration::from_secs(15);

#[derive(Deserialize)]
pub(crate) struct Resume {
    after: Option<EventId>,
    #[serde(default)]
    app: bool,
}

/// Data of `ready` and `reload`: the id the client is now up to date with.
#[derive(Serialize)]
struct Mark {
    last: EventId,
}

pub(crate) async fn events(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Params(resume): Params<Resume>,
) -> Result<Sse<impl Stream<Item = Result<sse::Event, Infallible>>>, Failure> {
    let after = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse().ok())
        .or(resume.after);
    // Subscribed before the store is read, so nothing committed in between is lost;
    // what arrives both ways is dropped by its id.
    let live = state.subscribe();
    let (mut queue, last) = catch_up(&state, after).await?;
    if !matches!(queue.back(), Some(Out::Reload(_))) {
        queue.push_back(Out::Ready(last));
    }
    let is_app = resume.app && matches!(caller, Caller::User);
    let feed = Feed {
        paired: match caller {
            Caller::Paired(id) => Some(id),
            Caller::Open | Caller::User => None,
        },
        focus: is_app.then(|| state.app_focus.subscribe()),
        stopping: state.stopping.clone(),
        state,
        live,
        queue,
        last,
    };
    let stream = futures_util::stream::unfold(feed, next);
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(KEEP_ALIVE)))
}

enum Out {
    Ready(EventId),
    Change(Event),
    Reload(EventId),
    Focus,
}

impl Out {
    fn to_sse(&self) -> sse::Event {
        let (name, id, data) = match self {
            Self::Ready(last) => ("ready", *last, json(&Mark { last: *last })),
            Self::Change(event) => (event.change.stream_name(), event.id, json(event)),
            Self::Reload(last) => ("reload", *last, json(&Mark { last: *last })),
            // No id: a client resuming after it must not skip a change.
            Self::Focus => return sse::Event::default().event("focus").data("{}"),
        };
        sse::Event::default()
            .event(name)
            .id(id.to_string())
            .data(data)
    }
}

fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("events serialize")
}

struct Feed {
    state: AppState,
    /// The pairing whose extension opened the stream. The guard checks a token only when
    /// a request arrives, so the stream checks before each event it sends.
    paired: Option<PairingId>,
    /// The app's stream only.
    focus: Option<broadcast::Receiver<()>>,
    live: broadcast::Receiver<Event>,
    stopping: watch::Receiver<bool>,
    queue: VecDeque<Out>,
    last: EventId,
}

async fn next(mut feed: Feed) -> Option<(Result<sse::Event, Infallible>, Feed)> {
    loop {
        if feed.paired.is_some_and(|id| !feed.state.pairing.has(id)) {
            return None;
        }
        if let Some(out) = feed.queue.pop_front() {
            return Some((Ok(out.to_sse()), feed));
        }
        tokio::select! {
            () = shutdown(&mut feed.stopping) => return None,
            () = focus_asked(&mut feed.focus) => feed.queue.push_back(Out::Focus),
            received = feed.live.recv() => match received {
                Ok(event) if event.id <= feed.last => {}
                Ok(event) => {
                    feed.last = event.id;
                    feed.queue.push_back(Out::Change(event));
                }
                // Fell behind the buffer: the database still has what it missed.
                Err(RecvError::Lagged(_)) => {
                    let (queue, last) = catch_up(&feed.state, Some(feed.last)).await.ok()?;
                    feed.queue = queue;
                    feed.last = last;
                }
                Err(RecvError::Closed) => return None,
            },
        }
    }
}

async fn focus_asked(focus: &mut Option<broadcast::Receiver<()>>) {
    match focus {
        // Lagged is a focus request too; the sender lives as long as the server.
        Some(focus) => {
            if let Err(RecvError::Closed) = focus.recv().await {
                std::future::pending::<()>().await;
            }
        }
        None => std::future::pending::<()>().await,
    }
}

async fn shutdown(stopping: &mut watch::Receiver<bool>) {
    // A dropped sender means nobody will ever stop the server this way.
    if stopping.wait_for(|stopping| *stopping).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// What a client after `after` has missed, and the id that brings it up to.
async fn catch_up(
    state: &AppState,
    after: Option<EventId>,
) -> Result<(VecDeque<Out>, EventId), Failure> {
    let (replay, last) = state
        .run(move |store| {
            let replay = after.map(|after| store.events_since(after)).transpose()?;
            Ok((replay, store.last_event_id()?))
        })
        .await?;
    let queue = match replay {
        None => VecDeque::new(),
        Some(Replay::Events(events)) => events.into_iter().map(Out::Change).collect(),
        Some(Replay::Gap) => VecDeque::from([Out::Reload(last)]),
    };
    Ok((queue, last))
}

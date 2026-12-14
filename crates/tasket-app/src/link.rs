//! The app's side of the server: the event stream as an Iced subscription, and the
//! requests the views make. Each request connects afresh, through the data dir's
//! discovery file, so a server that restarted on another port is found again.

use std::time::Duration;

use iced::Subscription;
use iced::futures::SinkExt;
use tasket_client::{Client, StreamItem};
use tasket_types::paths::DataDir;
use tasket_types::{
    AgentQuery, Comment, CommentKind, EventId, PairCode, Pairing, ProjectQuery, TaskQuery,
    TaskStatus,
};

use crate::model::Snapshot;

/// How long the stream waits before it tries the server again.
const RETRY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub(crate) enum Signal {
    Item(StreamItem),
    /// The stream broke off, or no server answers; it tries again by itself.
    Lost(String),
}

/// Follows `GET /events` as the desktop app, which also brings the `focus` requests of
/// a second start, the apps with tasket-probe and what was picked in them.
pub(crate) fn events(data: &DataDir) -> Subscription<Signal> {
    Subscription::run_with(data.clone(), follow)
}

fn follow(data: &DataDir) -> impl iced::futures::Stream<Item = Signal> + use<> {
    let data = data.clone();
    iced::stream::channel(64, async move |mut out| {
        let mut after: Option<EventId> = None;
        loop {
            let lost = match stream_once(&data, &mut after, &mut out).await {
                Ok(()) => "the Tasket server ended the event stream".to_owned(),
                Err(err) => err,
            };
            if out.send(Signal::Lost(lost)).await.is_err() {
                return;
            }
            tokio::time::sleep(RETRY).await;
        }
    })
}

async fn stream_once(
    data: &DataDir,
    after: &mut Option<EventId>,
    out: &mut iced::futures::channel::mpsc::Sender<Signal>,
) -> Result<(), String> {
    let client = Client::connect(data).await.map_err(text)?;
    let mut stream = client.events(*after, true).await.map_err(text)?;
    while let Some(item) = stream.next().await.map_err(text)? {
        match &item {
            StreamItem::Ready(last) | StreamItem::Reload(last) => *after = Some(*last),
            StreamItem::Change(event) => *after = Some(event.id),
            StreamItem::Focus | StreamItem::Apps(_) | StreamItem::Picked(_) => {}
        }
        if out.send(Signal::Item(item)).await.is_err() {
            return Ok(());
        }
    }
    Ok(())
}

pub(crate) async fn connect(data: &DataDir) -> Result<Client, String> {
    Client::connect(data).await.map_err(text)
}

/// Everything the views show, read after the stream said it is ready.
pub(crate) async fn load(data: DataDir) -> Result<Snapshot, String> {
    let client = connect(&data).await?;
    let tasks = client.tasks(&TaskQuery::default()).await.map_err(text)?;
    let agents = client
        .agents(&AgentQuery { ended: true })
        .await
        .map_err(text)?;
    let projects = client
        .projects(&ProjectQuery::default())
        .await
        .map_err(text)?;
    // The lists show what a task waits on, which only its discussion holds.
    let mut questions = Vec::new();
    for task in tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Blocked)
    {
        let detail = client.task(task.id).await.map_err(text)?;
        let asked = |comment: &Comment| comment.kind == CommentKind::Question;
        questions.extend(detail.comments.into_iter().rfind(asked));
    }
    Ok(Snapshot {
        tasks,
        agents,
        projects,
        questions,
    })
}

/// A code that pairs the browser extension, as `tasket pair` shows it.
pub(crate) async fn pair_code(data: DataDir) -> Result<PairCode, String> {
    connect(&data).await?.pair_code().await.map_err(text)
}

/// The extensions paired with the server, as `tasket pair --list` shows them.
pub(crate) async fn pairings(data: DataDir) -> Result<Vec<Pairing>, String> {
    connect(&data).await?.pairings().await.map_err(text)
}

pub(crate) fn text(err: impl std::fmt::Display) -> String {
    err.to_string()
}

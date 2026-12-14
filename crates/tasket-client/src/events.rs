//! Following `GET /events`. The server's `stream` module says what it sends and in
//! which order.

use std::time::Duration;

use reqwest::Method;
use serde::Deserialize;
use tasket_types::{AppPick, CHANGE_EVENT, ConnectedApp, Event, EventId, TASK_DELETED_EVENT};

use crate::{Client, ClientError, Result, failure};

/// The server sends a keep-alive every 15 s; this long without a byte, the connection is
/// dead even if no error says so.
const SILENCE: Duration = Duration::from_secs(45);

#[derive(Debug, Clone, PartialEq)]
pub enum StreamItem {
    /// Up to date with this id: load what to show, then apply the changes that follow.
    Ready(EventId),
    Change(Event),
    /// The events after the id asked for are gone: load everything again.
    Reload(EventId),
    /// Another start of the app asks this one to bring its window forward.
    Focus,
    /// The apps with tasket-probe that Tasket can ask to pick, after one came or went.
    Apps(Vec<ConnectedApp>),
    /// What the user picked in such an app, for a new task.
    Picked(Box<AppPick>),
}

/// Data of `ready` and `reload`.
#[derive(Deserialize)]
struct Mark {
    last: EventId,
}

pub struct EventStream {
    response: reqwest::Response,
    /// Bytes of a frame that has not ended yet.
    pending: Vec<u8>,
}

impl Client {
    /// Opens the stream, resuming after `after` when given. `app` marks it as the
    /// desktop app's, which also brings it `Focus`, `Apps` and `Picked`.
    pub async fn events(&self, after: Option<EventId>, app: bool) -> Result<EventStream> {
        // Not the shared client: its request timeout would cut the stream off.
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(1))
            .build()?;
        let mut request = http
            .request(Method::GET, self.url(&["events"]))
            .bearer_auth(&self.token);
        if let Some(after) = after {
            request = request.query(&[("after", after)]);
        }
        if app {
            request = request.query(&[("app", "true")]);
        }
        let response = request.send().await?;
        if !response.status().is_success() {
            return Err(failure(response).await);
        }
        Ok(EventStream {
            response,
            pending: Vec::new(),
        })
    }
}

impl EventStream {
    /// The next item; `None` once the server has ended the stream, as it does when it
    /// stops.
    pub async fn next(&mut self) -> Result<Option<StreamItem>> {
        loop {
            if let Some(end) = self.pending.windows(2).position(|pair| pair == b"\n\n") {
                let frame: Vec<u8> = self.pending.drain(..end + 2).collect();
                if let Some(item) = parse(&String::from_utf8_lossy(&frame))? {
                    return Ok(Some(item));
                }
                continue;
            }
            let chunk = tokio::time::timeout(SILENCE, self.response.chunk())
                .await
                .map_err(|_| ClientError::Stream("the event stream went silent".into()))??;
            match chunk {
                Some(chunk) => self.pending.extend_from_slice(&chunk),
                None => return Ok(None),
            }
        }
    }
}

/// One frame; `None` for a keep-alive and for an event this client does not know.
fn parse(frame: &str) -> Result<Option<StreamItem>> {
    let mut name = None;
    let mut data = String::new();
    for line in frame.lines() {
        if let Some(value) = line.strip_prefix("event:") {
            name = Some(value.trim());
        } else if let Some(value) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    let decode = |what: &str, err: serde_json::Error| {
        ClientError::Stream(format!("a {what} event this tasket cannot read: {err}"))
    };
    Ok(match name {
        Some("ready") => Some(StreamItem::Ready(
            serde_json::from_str::<Mark>(&data)
                .map_err(|err| decode("ready", err))?
                .last,
        )),
        Some("reload") => Some(StreamItem::Reload(
            serde_json::from_str::<Mark>(&data)
                .map_err(|err| decode("reload", err))?
                .last,
        )),
        Some(CHANGE_EVENT | TASK_DELETED_EVENT) => Some(StreamItem::Change(
            serde_json::from_str(&data).map_err(|err| decode("change", err))?,
        )),
        Some("focus") => Some(StreamItem::Focus),
        Some("apps") => Some(StreamItem::Apps(
            serde_json::from_str(&data).map_err(|err| decode("apps", err))?,
        )),
        Some("picked") => Some(StreamItem::Picked(
            serde_json::from_str(&data).map_err(|err| decode("picked", err))?,
        )),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use tasket_types::Change;

    use super::*;

    #[test]
    fn frames_become_items() {
        assert_eq!(
            parse("event: ready\nid: 4\ndata: {\"last\":4}\n\n").unwrap(),
            Some(StreamItem::Ready(4))
        );
        assert_eq!(
            parse("event: reload\nid: 9\ndata: {\"last\":9}\n\n").unwrap(),
            Some(StreamItem::Reload(9))
        );
        assert_eq!(
            parse("event: focus\ndata: {}\n\n").unwrap(),
            Some(StreamItem::Focus)
        );
        let change =
            parse("event: change\nid: 5\ndata: {\"id\":5,\"at\":1,\"kind\":\"agent_forgotten\",\"agent\":3}\n\n")
                .unwrap();
        assert_eq!(
            change,
            Some(StreamItem::Change(Event {
                id: 5,
                at: 1,
                change: Change::AgentForgotten { agent: 3 },
            }))
        );
        // A kind from after v0.3.0 comes under a name of its own.
        let deleted = parse(
            "event: task_deleted\nid: 6\ndata: {\"id\":6,\"at\":1,\"kind\":\"task_deleted\",\"task\":14}\n\n",
        )
        .unwrap();
        assert_eq!(
            deleted,
            Some(StreamItem::Change(Event {
                id: 6,
                at: 1,
                change: Change::TaskDeleted { task: 14 },
            }))
        );
    }

    #[test]
    fn the_apps_and_what_was_picked_in_one_come_to_the_desktop_app() {
        let apps = parse(
            "event: apps\ndata: [{\"id\":2,\"app\":{\"name\":\"bakkit\",\"pid\":7,\"toolkit\":\"iced 0.14\"}}]\n\n",
        )
        .unwrap();
        let Some(StreamItem::Apps(apps)) = apps else {
            panic!("{apps:?}");
        };
        assert_eq!((apps[0].id, apps[0].app.name.as_str()), (2, "bakkit"));
        let capture = include_str!("../../tasket-probe/src/capture-sample.json");
        let shot = r#"{"id":12,"task":null,"name":"widget.png","mime":"image/png","size":2048,"created_at":1}"#;
        let frame = format!(
            "event: picked\ndata: {{\"capture\":{},\"attachments\":[{shot}]}}\n\n",
            capture.replace('\n', "")
        );
        let Some(StreamItem::Picked(pick)) = parse(&frame).unwrap() else {
            panic!("{frame}");
        };
        assert_eq!(pick.capture.widget.id.as_deref(), Some("new-task"));
        assert_eq!(pick.attachments[0].name.as_deref(), Some("widget.png"));
    }

    #[test]
    fn keep_alives_and_unknown_events_are_skipped() {
        assert_eq!(parse(":\n\n").unwrap(), None);
        assert_eq!(parse("event: later\ndata: {}\n\n").unwrap(), None);
        assert!(parse("event: change\ndata: {\"kind\":\"task\"}\n\n").is_err());
    }
}

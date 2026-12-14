//! The crate's links to the Tasket servers it finds. For each, a thread registers the app,
//! waits for the server's requests and passes them on to the app; what the user picked is
//! sent through the link of the server that asked. Threads need no timer from the app's
//! executor, which the app chose.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::capture::App;
use crate::http::{Reply, Request};
use crate::servers::{Found, Search, Server};

const LOOK_EVERY: Duration = Duration::from_secs(2);
/// Longer than the server waits for a request (Tasket's `APP_WAIT_SECS`, 25 s), so that
/// the server answers first and does not take the app for gone.
const WAIT_TIMEOUT: Duration = Duration::from_secs(40);
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// After a call failed, as when the server stops or restarts.
const RETRY_AFTER: Duration = Duration::from_secs(2);

/// What the watcher and the links tell the app.
#[derive(Debug, Clone)]
pub(crate) enum Note {
    Found(Found),
    Linked(Link),
    /// The last a link's thread tells, so that no `Linked` of it comes after.
    Unlinked {
        serial: u64,
    },
    /// The server of that link asks the app to pick.
    Pick {
        serial: u64,
    },
}

/// Where the notes go.
pub(crate) trait Tell: Clone + Send + 'static {
    /// False once the app has stopped listening.
    fn tell(&self, note: Note) -> bool;
    fn deaf(&self) -> bool;
}

/// The app registered with a server: what it takes to send there.
#[derive(Clone)]
pub(crate) struct Link {
    /// Which of the crate's link threads made it. The app tells links apart by it: a
    /// server that restarts on the same port gets a thread of its own.
    pub(crate) serial: u64,
    pub(crate) port: u16,
    pub(crate) data_dir: PathBuf,
    id: u64,
    token: String,
}

/// Leaves the token out.
impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link")
            .field("serial", &self.serial)
            .field("port", &self.port)
            .field("data_dir", &self.data_dir)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Looks for servers, links to each one that comes and unlinks from each that goes,
/// until the app stops listening.
pub(crate) fn watch(search: &Search, app: &App, tell: &impl Tell) {
    let mut told = None;
    let mut links: Vec<(Server, Arc<AtomicBool>)> = Vec::new();
    let mut serial = 0;
    while !tell.deaf() {
        let found = search.look();
        if told.as_ref() != Some(&found) {
            let servers = found.servers();
            links.retain(|(server, stop)| {
                let stays = servers.contains(server);
                if !stays {
                    stop.store(true, Ordering::Relaxed);
                }
                stays
            });
            for server in servers {
                if links.iter().any(|(linked, _)| linked == server) {
                    continue;
                }
                let stop = Arc::new(AtomicBool::new(false));
                let (server_, app, tell, stop_) =
                    (server.clone(), app.clone(), tell.clone(), Arc::clone(&stop));
                serial += 1;
                let spawned = std::thread::Builder::new()
                    .name(format!("tasket-probe {}", server.port))
                    .spawn(move || keep_linked(&server_, &app, &tell, &stop_, serial));
                match spawned {
                    Ok(_) => links.push((server.clone(), stop)),
                    Err(err) => eprintln!("tasket-probe: cannot link to {}: {err}", server.port),
                }
            }
            if !tell.tell(Note::Found(found.clone())) {
                break;
            }
            told = Some(found);
        }
        std::thread::sleep(LOOK_EVERY);
    }
    for (_, stop) in links {
        stop.store(true, Ordering::Relaxed);
    }
}

/// Registers the app with `server` and passes its requests on, registering again when the
/// server forgot the app, until told to stop.
fn keep_linked(server: &Server, app: &App, tell: &impl Tell, stop: &AtomicBool, serial: u64) {
    let mut linked: Option<Link> = None;
    let mut last_error = None;
    let mut failed = |err: String| {
        // Once, not at every retry.
        if last_error.as_ref() != Some(&err) {
            eprintln!("tasket-probe: {err}");
            last_error = Some(err);
        }
        std::thread::sleep(RETRY_AFTER);
    };
    while !stop.load(Ordering::Relaxed) && !tell.deaf() {
        let link = match &linked {
            Some(link) => link.clone(),
            None => match register(server, app, serial) {
                Ok(link) => {
                    tell.tell(Note::Linked(link.clone()));
                    linked = Some(link.clone());
                    link
                }
                Err(err) => {
                    failed(err);
                    continue;
                }
            },
        };
        match link.wait() {
            Ok(Some(true)) if !stop.load(Ordering::Relaxed) => {
                tell.tell(Note::Pick { serial });
            }
            Ok(Some(_)) => {}
            // Forgotten: the app registers again.
            Ok(None) => linked = None,
            Err(err) => {
                linked = None;
                failed(err);
            }
        }
    }
    tell.tell(Note::Unlinked { serial });
}

fn register(server: &Server, app: &App, serial: u64) -> Result<Link, String> {
    listed(server)?;
    let path = server.data_dir.join("token");
    let token = std::fs::read_to_string(&path)
        .map_err(|err| format!("reading the token in {}: {err}", path.display()))?
        .trim()
        .to_owned();
    #[derive(Deserialize)]
    struct Registered {
        id: u64,
    }
    let body = serde_json::to_vec(app).map_err(|err| err.to_string())?;
    let reply = Request {
        method: "POST",
        path: "/apps",
        token: Some(&token),
        body: Some(("application/json", &body)),
        timeout: CALL_TIMEOUT,
    }
    .send(server.port);
    let registered: Registered = answer(reply, server.port, 200)?;
    Ok(Link {
        serial,
        port: server.port,
        data_dir: server.data_dir.clone(),
        id: registered.id,
        token,
    })
}

/// Whether the server listed answers on its port, as Tasket's own clients check before
/// they send a token there: the port of a server that was killed may be another
/// program's now.
fn listed(server: &Server) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Health {
        name: String,
        pid: u32,
    }
    let reply = Request {
        method: "GET",
        path: "/health",
        token: None,
        body: None,
        timeout: CALL_TIMEOUT,
    }
    .send(server.port);
    let health: Health = answer(reply, server.port, 200)?;
    if health.name == "tasket" && health.pid == server.pid {
        Ok(())
    } else {
        Err(format!(
            "port {} is not the Tasket server listed for {}: it gets no token",
            server.port,
            server.data_dir.display()
        ))
    }
}

/// A link to no server, for tests of the app's side.
#[cfg(test)]
impl Link {
    pub(crate) fn stand_in(serial: u64, port: u16, data_dir: &str) -> Self {
        Self {
            serial,
            port,
            data_dir: data_dir.into(),
            id: serial,
            token: String::new(),
        }
    }
}

impl Link {
    /// Whether the server asks the app to pick; None when it forgot the app.
    fn wait(&self) -> Result<Option<bool>, String> {
        #[derive(Deserialize)]
        struct Requests {
            pick: bool,
        }
        let reply = self
            .request(
                "GET",
                &format!("/apps/{}/requests", self.id),
                None,
                WAIT_TIMEOUT,
            )
            .send(self.port);
        if matches!(&reply, Ok(reply) if reply.status == 404) {
            return Ok(None);
        }
        let requests: Requests = answer(reply, self.port, 200)?;
        Ok(Some(requests.pick))
    }

    /// Uploads the screenshot, then sends the capture with it. What to tell the user.
    pub(crate) fn send(&self, capture: &serde_json::Value, png: &[u8]) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Uploaded {
            id: i64,
        }
        #[derive(Deserialize)]
        struct Taken {
            running: bool,
        }
        let reply = self
            .request(
                "POST",
                "/attachments?name=widget.png",
                Some(("image/png", png)),
                CALL_TIMEOUT,
            )
            .send(self.port);
        let uploaded: Uploaded = answer(reply, self.port, 201)?;
        let body = serde_json::json!({"capture": capture, "attachments": [uploaded.id]});
        let body = serde_json::to_vec(&body).map_err(|err| err.to_string())?;
        let reply = self
            .request(
                "POST",
                &format!("/apps/{}/captures", self.id),
                Some(("application/json", &body)),
                CALL_TIMEOUT,
            )
            .send(self.port);
        let taken: Taken = answer(reply, self.port, 200)?;
        Ok(if taken.running {
            format!("the pick went to Tasket at {}", self.data_dir.display())
        } else {
            format!(
                "Tasket at {} took the pick, but no Tasket desktop app is open to file it",
                self.data_dir.display()
            )
        })
    }

    fn request<'a>(
        &'a self,
        method: &'a str,
        path: &'a str,
        body: Option<(&'a str, &'a [u8])>,
        timeout: Duration,
    ) -> Request<'a> {
        Request {
            method,
            path,
            token: Some(&self.token),
            body,
            timeout,
        }
    }
}

/// The reply's JSON when its status is `expected`, else what went wrong.
fn answer<T: DeserializeOwned>(
    reply: std::io::Result<Reply>,
    port: u16,
    expected: u16,
) -> Result<T, String> {
    let reply = reply.map_err(|err| format!("Tasket on port {port}: {err}"))?;
    if reply.status != expected {
        return Err(format!(
            "Tasket on port {port} answered {}: {}",
            reply.status,
            String::from_utf8_lossy(&reply.body)
        ));
    }
    serde_json::from_slice(&reply.body)
        .map_err(|err| format!("Tasket on port {port} answered what the crate cannot read: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::read_request;
    use std::io::Write;
    use std::net::TcpListener;
    use std::path::Path;
    use std::sync::Mutex;

    #[derive(Clone, Default)]
    struct Heard(Arc<Mutex<Vec<String>>>);

    impl Tell for Heard {
        fn tell(&self, note: Note) -> bool {
            self.0.lock().unwrap().push(format!("{note:?}"));
            true
        }
        fn deaf(&self) -> bool {
            false
        }
    }

    /// A server that answers each request with the next of `answers`, and hands back the
    /// requests it was sent.
    fn server(answers: Vec<&'static str>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = std::thread::spawn(move || {
            let mut sent = Vec::new();
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                sent.push(read_request(&mut stream));
                stream.write_all(answer.as_bytes()).unwrap();
            }
            sent
        });
        (port, served)
    }

    const PID: u32 = 4242;

    fn health() -> &'static str {
        let body = format!(r#"{{"name":"tasket","version":"0.5.0","pid":{PID}}}"#);
        json("200 OK", &body)
    }

    fn listed_as(data_dir: &Path, port: u16) -> Server {
        Server {
            data_dir: data_dir.to_owned(),
            port,
            pid: PID,
            version: "0.5.0".into(),
        }
    }

    fn json(status: &str, body: &str) -> &'static str {
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        )
        .leak()
    }

    #[test]
    fn the_app_registers_with_the_token_and_passes_a_pick_on() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("token"), "t0k\n").unwrap();
        let (port, served) = server(vec![
            health(),
            json("200 OK", r#"{"id":4,"app":{}}"#),
            json("200 OK", r#"{"pick":true}"#),
            // The server forgot the app, as after it lost track of a wait.
            json(
                "404 Not Found",
                r#"{"code":"unknown_app","error":"register again"}"#,
            ),
            health(),
            json("200 OK", r#"{"id":1,"app":{}}"#),
        ]);
        let server_ = listed_as(dir.path(), port);
        let heard = Heard::default();
        let stop = Arc::new(AtomicBool::new(false));
        let linked = {
            let (heard, stop) = (heard.clone(), Arc::clone(&stop));
            std::thread::spawn(move || {
                keep_linked(&server_, &App::this("iced 0.14"), &heard, &stop, 7)
            })
        };
        let sent = served.join().unwrap();
        stop.store(true, Ordering::Relaxed);
        // Its next wait finds the test server gone, and it stops.
        linked.join().unwrap();

        assert!(sent[0].starts_with("GET /health "), "{}", sent[0]);
        assert!(
            sent[1].starts_with("POST /apps HTTP/1.1\r\n"),
            "{}",
            sent[1]
        );
        assert!(
            sent[1].contains("Authorization: Bearer t0k\r\n"),
            "{}",
            sent[1]
        );
        assert!(sent[1].contains(r#""toolkit":"iced 0.14""#), "{}", sent[1]);
        assert!(sent[2].starts_with("GET /apps/4/requests "), "{}", sent[2]);
        assert!(sent[4].starts_with("GET /health "), "{}", sent[4]);
        assert!(sent[5].starts_with("POST /apps "), "{}", sent[5]);
        let heard = heard.0.lock().unwrap().clone();
        assert_eq!(
            heard
                .iter()
                .filter(|note| note.starts_with("Linked"))
                .count(),
            2
        );
        assert!(
            heard.contains(&"Pick { serial: 7 }".to_owned()),
            "{heard:?}"
        );
        assert_eq!(heard.last().unwrap(), "Unlinked { serial: 7 }");
        let heard = heard.join("\n");
        assert!(
            !heard.contains("t0k"),
            "the token is in a note's Debug: {heard}"
        );
    }

    #[test]
    fn a_port_taken_by_another_program_gets_no_token() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("token"), "t0k\n").unwrap();
        let (port, served) = server(vec![json(
            "200 OK",
            r#"{"name":"tasket","version":"0.5.0","pid":1}"#,
        )]);
        let listed = listed_as(dir.path(), port);
        let refused = register(&listed, &App::this("iced 0.14"), 1).unwrap_err();
        assert!(refused.contains("gets no token"), "{refused}");
        let sent = served.join().unwrap();
        assert_eq!(sent.len(), 1);
        assert!(!sent[0].contains("Authorization"), "{}", sent[0]);
    }

    #[test]
    fn a_pick_goes_with_its_screenshot() {
        let (port, served) = server(vec![
            json("201 Created", r#"{"id":12,"name":"widget.png"}"#),
            json("200 OK", r#"{"running":true}"#),
        ]);
        let link = Link {
            serial: 1,
            port,
            data_dir: "/data".into(),
            id: 4,
            token: "t0k".into(),
        };
        let told = link.send(&serde_json::json!({"app": {}}), b"PNG").unwrap();
        assert_eq!(told, "the pick went to Tasket at /data");
        let sent = served.join().unwrap();
        assert!(
            sent[0].starts_with("POST /attachments?name=widget.png "),
            "{}",
            sent[0]
        );
        assert!(sent[0].ends_with("\r\n\r\nPNG"), "{}", sent[0]);
        assert!(sent[1].starts_with("POST /apps/4/captures "), "{}", sent[1]);
        let (_, body) = sent[1].split_once("\r\n\r\n").unwrap();
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"capture": {"app": {}}, "attachments": [12]})
        );
    }
}

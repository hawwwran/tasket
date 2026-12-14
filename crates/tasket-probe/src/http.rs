//! The little HTTP the crate speaks with a Tasket server on this computer: HTTP/1.1 to
//! `127.0.0.1`, one request per connection, which the server closes after its answer. A
//! client library would bring an async runtime or a dozen crates into every app's dev
//! build for this.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::time::Duration;

/// Tasket's server answers 127.0.0.1 only.
const HOST: Ipv4Addr = Ipv4Addr::LOCALHOST;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// The most of an answer read: a JSON reply is small.
const MOST: u64 = 1 << 20;

pub(crate) struct Request<'a> {
    pub(crate) method: &'a str,
    /// With its query, already encoded.
    pub(crate) path: &'a str,
    /// None for the one call that needs none, `/health`.
    pub(crate) token: Option<&'a str>,
    /// Its type and bytes.
    pub(crate) body: Option<(&'a str, &'a [u8])>,
    /// For the whole answer, as a wait for requests takes long.
    pub(crate) timeout: Duration,
}

#[derive(Debug)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

impl Request<'_> {
    pub(crate) fn send(&self, port: u16) -> io::Result<Reply> {
        let address = SocketAddrV4::new(HOST, port).into();
        let mut stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)?;
        stream.set_read_timeout(Some(self.timeout))?;
        stream.set_write_timeout(Some(self.timeout))?;
        let mut request = self.head(port);
        if let Some((_, bytes)) = self.body {
            request.extend_from_slice(bytes);
        }
        stream.write_all(&request)?;
        let mut answer = Vec::new();
        stream.take(MOST).read_to_end(&mut answer)?;
        parse(&answer)
    }

    fn head(&self, port: u16) -> Vec<u8> {
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {HOST}:{port}\r\nConnection: close\r\n",
            self.method, self.path
        );
        if let Some(token) = self.token {
            head.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        let (kind, length) = self
            .body
            .map_or(("", 0), |(kind, bytes)| (kind, bytes.len()));
        if !kind.is_empty() {
            head.push_str(&format!("Content-Type: {kind}\r\n"));
        }
        head.push_str(&format!("Content-Length: {length}\r\n\r\n"));
        head.into_bytes()
    }
}

fn parse(answer: &[u8]) -> io::Result<Reply> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
    let split = answer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| bad("the answer ended in its head"))?;
    let head = std::str::from_utf8(&answer[..split]).map_err(|_| bad("a head not in UTF-8"))?;
    let rest = &answer[split + 4..];
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| bad("no status in the answer"))?;
    let mut chunked = false;
    let mut length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.eq_ignore_ascii_case("chunked");
        } else if name.eq_ignore_ascii_case("content-length") {
            length = value.parse::<usize>().ok();
        }
    }
    let body = if chunked {
        unchunk(rest).ok_or_else(|| bad("a broken chunked body"))?
    } else {
        let length = length.unwrap_or(rest.len());
        rest.get(..length)
            .ok_or_else(|| bad("the answer ended in its body"))?
            .to_vec()
    };
    Ok(Reply { status, body })
}

fn unchunk(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let end = rest.windows(2).position(|window| window == b"\r\n")?;
        let size = std::str::from_utf8(&rest[..end]).ok()?;
        // A chunk's size may carry extensions after a semicolon.
        let size = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        rest = &rest[end + 2..];
        if size == 0 {
            return Some(body);
        }
        body.extend_from_slice(rest.get(..size)?);
        rest = rest.get(size + 2..)?;
    }
}

/// A request as a test server reads it: the head, then as much body as it says.
#[cfg(test)]
pub(crate) fn read_request(stream: &mut TcpStream) -> String {
    let mut sent = Vec::new();
    let mut byte = [0];
    while !sent.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        sent.push(byte[0]);
    }
    let head = String::from_utf8(sent.clone()).unwrap();
    let length: usize = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    sent.extend(body);
    String::from_utf8_lossy(&sent).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A server that answers one request with `answer` and hands back what it was sent.
    fn answering(answer: &'static [u8]) -> (u16, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind((HOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let sent = read_request(&mut stream);
            stream.write_all(answer).unwrap();
            sent
        });
        (port, served)
    }

    #[test]
    fn a_request_carries_the_token_and_its_body_and_reads_the_answer() {
        let (port, served) =
            answering(b"HTTP/1.1 201 Created\r\ncontent-length: 8\r\n\r\n{\"id\":3}");
        let reply = Request {
            method: "POST",
            path: "/attachments?name=widget.png",
            token: Some("t0k"),
            body: Some(("image/png", b"PNG")),
            timeout: Duration::from_secs(5),
        }
        .send(port)
        .unwrap();
        assert_eq!(reply.status, 201);
        assert_eq!(reply.body, b"{\"id\":3}");
        let sent = served.join().unwrap();
        assert!(
            sent.starts_with("POST /attachments?name=widget.png HTTP/1.1\r\n"),
            "{sent}"
        );
        assert!(
            sent.contains(&format!("\r\nHost: 127.0.0.1:{port}\r\n")),
            "{sent}"
        );
        assert!(sent.contains("\r\nAuthorization: Bearer t0k\r\n"), "{sent}");
        assert!(sent.contains("\r\nContent-Type: image/png\r\n"), "{sent}");
        assert!(sent.ends_with("\r\nContent-Length: 3\r\n\r\nPNG"), "{sent}");
    }

    #[test]
    fn a_chunked_answer_is_put_together() {
        let reply = parse(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"pi\r\n9;x=1\r\nck\":true}\r\n0\r\n\r\n",
        )
        .unwrap();
        assert_eq!(reply.body, b"{\"pick\":true}");
    }

    #[test]
    fn a_cut_answer_is_an_error() {
        assert!(parse(b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\n{}").is_err());
        assert!(parse(b"HTTP/1.1 200 OK\r\n").is_err());
        assert!(parse(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{}").is_err());
    }
}

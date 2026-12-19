//! The small HTTP/1.1 server half that the local API and the setup page
//! share: one request per connection, with fixed limits.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use vita_log::warn;

const IO_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_HEAD: usize = 4096;
const MAX_BODY: usize = 1024;
const MAX_HEADERS: usize = 32;
const STACK: usize = 64 * 1024;
/// Requests handled at once. One more waits for the accept thread.
const MAX_THREADS: usize = 3;

#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub host: Option<String>,
    pub bearer: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Bad(pub u16, pub &'static str);

pub fn read_request(stream: &mut TcpStream) -> Result<Request, Bad> {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 512];
    let head_len = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > MAX_HEAD {
            return Err(Bad(431, "request head too large"));
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(Bad(400, "incomplete request")),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let (mut req, content_length) = parse_head(&buf[..head_len])?;
    if content_length > MAX_BODY {
        return Err(Bad(413, "body too large"));
    }
    let mut body = buf[head_len..].to_vec();
    while body.len() < content_length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(Bad(400, "incomplete body")),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    body.truncate(content_length);
    req.body = body;
    Ok(req)
}

fn parse_head(head: &[u8]) -> Result<(Request, usize), Bad> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut r = httparse::Request::new(&mut headers);
    match r.parse(head) {
        Ok(httparse::Status::Complete(_)) => {}
        _ => return Err(Bad(400, "malformed request")),
    }
    let target = r.path.unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut req = Request {
        method: r.method.unwrap_or("").to_string(),
        path: path.to_string(),
        query: query.to_string(),
        ..Request::default()
    };
    let mut content_length = 0usize;
    for h in r.headers.iter() {
        let value = std::str::from_utf8(h.value).unwrap_or("").trim();
        if h.name.eq_ignore_ascii_case("authorization") {
            let mut parts = value.splitn(2, ' ');
            if parts.next().is_some_and(|s| s.eq_ignore_ascii_case("bearer")) {
                req.bearer = parts.next().map(|t| t.trim().to_string());
            }
        } else if h.name.eq_ignore_ascii_case("host") {
            req.host = Some(value.to_string());
        } else if h.name.eq_ignore_ascii_case("content-length") {
            content_length = value.parse().map_err(|_| Bad(400, "bad Content-Length"))?;
        }
    }
    Ok((req, content_length))
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        502 => "Bad Gateway",
        _ => "Internal Server Error",
    }
}

/// `extra` is complete header lines, each with its `\r\n`.
pub fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    extra: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
        reason(status),
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

/// Accept until `is_over`, with each request on a thread of its own, so a
/// slow one (a sign-out waits for Tailscale) doesn't hold up the others.
pub fn serve<H>(listener: TcpListener, name: &str, is_over: impl Fn() -> bool, handler: H)
where
    H: Fn(TcpStream) + Send + Sync + 'static,
{
    if let Err(e) = listener.set_nonblocking(true) {
        warn!(name, error = %e, "http.set_nonblocking_failed");
    }
    let handler = Arc::new(handler);
    let busy = Arc::new(AtomicUsize::new(0));
    while !is_over() {
        let stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(e) => {
                warn!(name, error = %e, "http.accept.error");
                thread::sleep(Duration::from_millis(500));
                continue;
            }
        };
        let _ = stream.set_nonblocking(false);
        while busy.load(Ordering::Acquire) >= MAX_THREADS {
            thread::sleep(Duration::from_millis(20));
        }
        busy.fetch_add(1, Ordering::AcqRel);
        let guard = Busy(Arc::clone(&busy));
        let h = Arc::clone(&handler);
        let spawned = thread::Builder::new().name(name.into()).stack_size(STACK).spawn(move || {
            let _guard = guard;
            h(stream);
        });
        if let Err(e) = spawned {
            warn!(name, error = %e, "http.spawn_failed");
        }
    }
}

struct Busy(Arc<AtomicUsize>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

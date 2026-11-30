//! The listener's local HTTP API on `127.0.0.1:41112`, for apps on the Vita
//! (VitDirStat first). It reports the Vita's tailnet state and address, and
//! adds and removes tailnet forwards at run time.
//!
//! Every request must come from loopback and carry the token that the
//! listener writes to `TOKEN_PATH` at start-up, as `Authorization: Bearer
//! <token>`. The token changes on every start. Requests are handled one at a
//! time on one thread. The protocol is documented in `tailnet/API.md`.
//!
//! The port is upstream's LocalAPI port. The listener turns upstream's
//! LocalAPI off (see `config.rs`), because its unauthenticated `logout`,
//! `down` and `up` let any app on the Vita take it off the tailnet.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use vita_log::{error, info, warn};

use crate::forwards::{AddError, Added, Registry, State, MAX_FORWARDS, MIN_PORT};

pub const API_PORT: u16 = 41112;
/// Its own folder: never the one that holds the tailscale-vita config.
pub const TOKEN_DIR: &str = "ux0:data/tailscale-vita-api";
pub const TOKEN_PATH: &str = "ux0:data/tailscale-vita-api/token";

const API_STACK: usize = 64 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(2);
/// How long `POST /forward` waits for the accept thread to bind the port.
const BIND_WAIT: Duration = Duration::from_secs(3);
const MAX_HEAD: usize = 4096;
const MAX_BODY: usize = 1024;
const MAX_HEADERS: usize = 24;

/// The Vita on the tailnet, as `GET /node` reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Node {
    pub up: bool,
    pub ip: Option<Ipv4Addr>,
    /// MagicDNS name without the trailing dot.
    pub name: Option<String>,
}

/// Turns the `Name` control sends for our node into a MagicDNS name: drops
/// the trailing dot, and gives `None` for a bare host name.
pub fn magicdns_name(raw: &str) -> Option<String> {
    let name = raw.trim().trim_end_matches('.');
    (name.contains('.') && !name.starts_with('.')).then(|| name.to_string())
}

pub struct Api {
    pub token: String,
    /// Ports an app may not take: config.toml forwards, this API's port and
    /// the single-instance lock.
    pub reserved: Vec<u16>,
    pub registry: &'static Registry,
    pub bind_wait: Duration,
    pub node: fn() -> Node,
}

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub bearer: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: serde_json::Value,
}

fn reply(status: u16, body: serde_json::Value) -> Response {
    Response { status, body }
}

fn error_reply(status: u16, msg: &str) -> Response {
    reply(status, json!({ "error": msg }))
}

/// 32 random bytes as 64 lowercase hex digits.
pub fn new_token() -> Result<String, getrandom::Error> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Compares in time that doesn't depend on where the strings differ.
fn token_matches(given: &str, want: &str) -> bool {
    let (a, b) = (given.as_bytes(), want.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Bind the API, write a fresh token and serve on a thread of its own. A
/// failure leaves the API off and the forwarding running.
pub fn start(reserved: Vec<u16>, registry: &'static Registry, node: fn() -> Node) -> bool {
    // An old token must not outlive the process that issued it.
    let _ = vita_fs::remove_file(Path::new(TOKEN_PATH));
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, API_PORT)) {
        Ok(l) => l,
        Err(e) => {
            error!(port = API_PORT, error = %e, "api.bind_failed");
            return false;
        }
    };
    let token = match new_token() {
        Ok(t) => t,
        Err(e) => {
            error!(error = %e, "api.token.random_failed");
            return false;
        }
    };
    let _ = vita_fs::create_dir_all(Path::new(TOKEN_DIR));
    if let Err(e) = vita_fs::write(Path::new(TOKEN_PATH), token.as_bytes()) {
        error!(path = TOKEN_PATH, error = %e, "api.token.write_failed");
        return false;
    }
    let api = Api { token, reserved, registry, bind_wait: BIND_WAIT, node };
    match thread::Builder::new().name("api".into()).stack_size(API_STACK).spawn(move || serve(listener, api)) {
        Ok(_) => {
            info!(port = API_PORT, token_path = TOKEN_PATH, "api.listen");
            true
        }
        Err(e) => {
            error!(error = %e, "api.spawn_failed");
            let _ = vita_fs::remove_file(Path::new(TOKEN_PATH));
            false
        }
    }
}

pub fn serve(listener: TcpListener, api: Api) {
    for conn in listener.incoming() {
        match conn {
            Ok(stream) => serve_one(stream, &api),
            Err(e) => {
                warn!(error = %e, "api.accept.error");
                thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

fn serve_one(mut stream: TcpStream, api: &Api) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let peer = stream.peer_addr().ok();
    let resp = match peer {
        // Bound to 127.0.0.1, so this holds already; checked again in case
        // the bind address ever changes.
        Some(p) if p.ip().is_loopback() => match read_request(&mut stream) {
            Ok(req) => {
                let resp = handle(&req, api);
                info!(peer = ?p, method = %req.method, path = %req.path, status = resp.status, "api.request");
                resp
            }
            Err(r) => r,
        },
        _ => {
            warn!(peer = ?peer, "api.refused.not_loopback");
            error_reply(403, "loopback only")
        }
    };
    let _ = write_response(&mut stream, &resp);
}

fn read_request(stream: &mut TcpStream) -> Result<Request, Response> {
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 512];
    let head_len = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > MAX_HEAD {
            return Err(error_reply(431, "request head too large"));
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(error_reply(400, "incomplete request")),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let (mut req, content_length) = parse_head(&buf[..head_len])?;
    if content_length > MAX_BODY {
        return Err(error_reply(413, "body too large"));
    }
    let mut body = buf[head_len..].to_vec();
    while body.len() < content_length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(error_reply(400, "incomplete body")),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    body.truncate(content_length);
    req.body = body;
    Ok(req)
}

fn parse_head(head: &[u8]) -> Result<(Request, usize), Response> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut r = httparse::Request::new(&mut headers);
    match r.parse(head) {
        Ok(httparse::Status::Complete(_)) => {}
        _ => return Err(error_reply(400, "malformed request")),
    }
    let target = r.path.unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut bearer = None;
    let mut content_length = 0usize;
    for h in r.headers.iter() {
        let value = std::str::from_utf8(h.value).unwrap_or("").trim();
        if h.name.eq_ignore_ascii_case("authorization") {
            let mut parts = value.splitn(2, ' ');
            if parts.next().is_some_and(|s| s.eq_ignore_ascii_case("bearer")) {
                bearer = parts.next().map(|t| t.trim().to_string());
            }
        } else if h.name.eq_ignore_ascii_case("content-length") {
            content_length = value.parse().map_err(|_| error_reply(400, "bad Content-Length"))?;
        }
    }
    let req = Request {
        method: r.method.unwrap_or("").to_string(),
        path: path.to_string(),
        query: query.to_string(),
        bearer,
        body: Vec::new(),
    };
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
        _ => "Internal Server Error",
    }
}

fn write_response(stream: &mut TcpStream, resp: &Response) -> std::io::Result<()> {
    let body = resp.body.to_string();
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        resp.status,
        reason(resp.status),
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

#[derive(Deserialize)]
struct ForwardBody {
    port: u16,
    #[serde(default = "default_kind")]
    kind: String,
}

fn default_kind() -> String {
    "ftp".into()
}

fn query_port(query: &str) -> Option<u16> {
    query.split('&').find_map(|kv| kv.strip_prefix("port=")).and_then(|v| v.parse().ok())
}

fn entry_json(port: u16, state: &State) -> serde_json::Value {
    let mut v = json!({ "port": port, "kind": "ftp", "state": state.name() });
    if let State::Failed(e) = state {
        v["error"] = json!(e);
    }
    v
}

pub fn handle(req: &Request, api: &Api) -> Response {
    let authorized = req.bearer.as_deref().is_some_and(|t| token_matches(t, &api.token));
    if !authorized {
        return error_reply(401, "missing or wrong token");
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/node") => {
            let n = (api.node)();
            reply(
                200,
                json!({
                    "tailnet": if n.up { "up" } else { "down" },
                    "ip": n.ip.map(|ip| ip.to_string()),
                    "name": n.name,
                }),
            )
        }
        (_, "/node") => error_reply(405, "use GET"),
        ("GET", "/forward") => {
            let list: Vec<_> = api.registry.list().iter().map(|e| entry_json(e.port, &e.state)).collect();
            reply(200, json!({ "forwards": list }))
        }
        ("POST", "/forward") => add_forward(req, api),
        ("DELETE", "/forward") => match query_port(&req.query) {
            None => error_reply(400, "need ?port=<n>"),
            Some(port) if api.registry.remove(port) => reply(200, json!({ "port": port, "removed": true })),
            Some(_) => error_reply(404, "no such forward"),
        },
        (_, "/forward") => error_reply(405, "use GET, POST or DELETE"),
        _ => error_reply(404, "no such endpoint"),
    }
}

fn add_forward(req: &Request, api: &Api) -> Response {
    let body: ForwardBody = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(_) => return error_reply(400, "body must be JSON like {\"port\":2121,\"kind\":\"ftp\"}"),
    };
    if body.kind != "ftp" {
        return error_reply(400, "kind must be \"ftp\"");
    }
    let added = match api.registry.add(body.port, &api.reserved) {
        Ok(a) => a,
        Err(AddError::PortTooLow) => return error_reply(400, &format!("port must be {MIN_PORT} or higher")),
        Err(AddError::Reserved) => return error_reply(409, "port is in use by the listener"),
        Err(AddError::Full) => return error_reply(409, &format!("at most {MAX_FORWARDS} forwards")),
    };
    match api.registry.wait_settled(body.port, api.bind_wait) {
        // Removed by another request while waiting.
        None => error_reply(409, "forward was removed"),
        Some(State::Failed(e)) => {
            api.registry.remove(body.port);
            reply(500, json!({ "error": format!("tailnet bind failed: {e}"), "port": body.port }))
        }
        Some(state) => {
            let status = match (&state, added) {
                (State::Pending, _) => 202,
                (_, Added::Existing) => 200,
                _ => 201,
            };
            reply(status, entry_json(body.port, &state))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    /// An API on an ephemeral loopback port.
    fn spawn_test_server(api: Api) -> SocketAddr {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = l.local_addr().unwrap();
        thread::spawn(move || serve(l, api));
        addr
    }

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn api() -> Api {
        Api {
            token: TOKEN.into(),
            reserved: vec![1337, 1338, 1339, API_PORT, 41338],
            registry: Box::leak(Box::new(Registry::new())),
            bind_wait: Duration::from_millis(20),
            node: Node::default,
        }
    }

    // Made-up values only: the repo is public.
    fn node_up() -> Node {
        Node { up: true, ip: Some(Ipv4Addr::new(100, 64, 0, 7)), name: Some("vita.example.ts.net".into()) }
    }

    #[test]
    fn node_reports_the_tailnet_state_and_address() {
        let r = handle(&req("GET", "/node", Some(TOKEN), ""), &api());
        assert_eq!(r, reply(200, json!({ "tailnet": "down", "ip": null, "name": null })));

        let up = Api { node: node_up, ..api() };
        let r = handle(&req("GET", "/node", Some(TOKEN), ""), &up);
        assert_eq!(r, reply(200, json!({ "tailnet": "up", "ip": "100.64.0.7", "name": "vita.example.ts.net" })));

        assert_eq!(handle(&req("POST", "/node", Some(TOKEN), ""), &up).status, 405);
    }

    #[test]
    fn magicdns_names_lose_the_trailing_dot_and_bare_names_are_none() {
        assert_eq!(magicdns_name("vita.example.ts.net.").as_deref(), Some("vita.example.ts.net"));
        assert_eq!(magicdns_name("vita.example.ts.net").as_deref(), Some("vita.example.ts.net"));
        assert_eq!(magicdns_name("vita"), None);
        assert_eq!(magicdns_name("vita."), None);
        assert_eq!(magicdns_name(""), None);
        assert_eq!(magicdns_name("."), None);
    }

    fn req(method: &str, target: &str, bearer: Option<&str>, body: &str) -> Request {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        Request {
            method: method.into(),
            path: path.into(),
            query: query.into(),
            bearer: bearer.map(Into::into),
            body: body.as_bytes().to_vec(),
        }
    }

    #[test]
    fn tokens_are_64_hex_digits_and_differ() {
        let a = new_token().unwrap();
        let b = new_token().unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_ne!(a, b);
    }

    #[test]
    fn every_endpoint_needs_the_token() {
        let api = api();
        for (m, p) in [
            ("GET", "/node"),
            ("GET", "/forward"),
            ("POST", "/forward"),
            ("DELETE", "/forward?port=2121"),
            ("POST", "/logout"),
        ] {
            assert_eq!(handle(&req(m, p, None, ""), &api).status, 401, "{m} {p} without a token");
            assert_eq!(handle(&req(m, p, Some("nope"), ""), &api).status, 401, "{m} {p} with a wrong token");
            let near = format!("{}0", &TOKEN[..63]);
            assert_eq!(handle(&req(m, p, Some(&near), ""), &api).status, 401);
        }
        assert!(api.registry.list().is_empty());
    }

    #[test]
    fn logout_and_the_upstream_paths_are_gone() {
        let api = api();
        for p in ["/logout", "/localapi/v0/logout", "/localapi/v0/down", "/localapi/v0/status"] {
            assert_eq!(handle(&req("POST", p, Some(TOKEN), ""), &api).status, 404, "{p}");
        }
    }

    #[test]
    fn add_list_and_remove_a_forward() {
        let api = api();
        let r = handle(&req("POST", "/forward", Some(TOKEN), r#"{"port":2121,"kind":"ftp"}"#), &api);
        // No accept thread in this test, so the forward stays pending.
        assert_eq!(r, reply(202, json!({ "port": 2121, "kind": "ftp", "state": "pending" })));

        api.registry.set_state(2121, State::Listening);
        let r = handle(&req("POST", "/forward", Some(TOKEN), r#"{"port":2121}"#), &api);
        assert_eq!(r, reply(200, json!({ "port": 2121, "kind": "ftp", "state": "listening" })));

        let r = handle(&req("GET", "/forward", Some(TOKEN), ""), &api);
        assert_eq!(r.body, json!({ "forwards": [{ "port": 2121, "kind": "ftp", "state": "listening" }] }));

        let r = handle(&req("DELETE", "/forward?port=2121", Some(TOKEN), ""), &api);
        assert_eq!(r, reply(200, json!({ "port": 2121, "removed": true })));
        assert_eq!(handle(&req("DELETE", "/forward?port=2121", Some(TOKEN), ""), &api).status, 404);
        assert_eq!(handle(&req("DELETE", "/forward", Some(TOKEN), ""), &api).status, 400);
    }

    #[test]
    fn a_bound_forward_answers_201_and_a_failed_bind_500() {
        let api = api();
        let reg = api.registry;
        reg.session_started();
        let t = thread::spawn(move || {
            while reg.list().is_empty() {
                thread::sleep(Duration::from_millis(1));
            }
            reg.set_state(2121, State::Listening);
        });
        let api = Api { bind_wait: Duration::from_secs(5), ..api };
        let r = handle(&req("POST", "/forward", Some(TOKEN), r#"{"port":2121,"kind":"ftp"}"#), &api);
        t.join().unwrap();
        assert_eq!(r.status, 201);

        let t = thread::spawn(move || {
            while reg.list().len() < 2 {
                thread::sleep(Duration::from_millis(1));
            }
            reg.set_state(4000, State::Failed("address in use".into()));
        });
        let r = handle(&req("POST", "/forward", Some(TOKEN), r#"{"port":4000}"#), &api);
        t.join().unwrap();
        assert_eq!(r.status, 500);
        assert_eq!(reg.list().len(), 1, "a failed forward is removed");
    }

    #[test]
    fn bad_requests_are_refused() {
        let api = api();
        let post = |body: &str| handle(&req("POST", "/forward", Some(TOKEN), body), &api).status;
        assert_eq!(post(""), 400);
        assert_eq!(post("{\"port\":\"x\"}"), 400);
        assert_eq!(post("{\"port\":70000}"), 400);
        assert_eq!(post(r#"{"port":2121,"kind":"tcp"}"#), 400);
        assert_eq!(post(r#"{"port":80}"#), 400);
        for reserved in [1337, 1338, 1339, API_PORT, 41338] {
            assert_eq!(post(&format!("{{\"port\":{reserved}}}")), 409, "port {reserved}");
        }
        assert_eq!(post(r#"{"port":2121}"#), 202);
        assert_eq!(post(r#"{"port":2122}"#), 202);
        assert_eq!(post(r#"{"port":2123}"#), 409, "limit reached");
        assert_eq!(handle(&req("PUT", "/forward", Some(TOKEN), ""), &api).status, 405);
    }

    fn roundtrip(addr: SocketAddr, raw: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn serves_http_over_loopback() {
        let addr = spawn_test_server(api());
        let body = r#"{"port":2121,"kind":"ftp"}"#;
        let out = roundtrip(
            addr,
            &format!(
                "POST /forward HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(out.starts_with("HTTP/1.1 202 Accepted\r\n"), "{out}");
        let body: serde_json::Value = serde_json::from_str(out.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body, json!({ "port": 2121, "kind": "ftp", "state": "pending" }));

        let out = roundtrip(addr, "GET /forward HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(out.starts_with("HTTP/1.1 401 Unauthorized\r\n"), "{out}");

        let out = roundtrip(addr, "GET /node HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(out.starts_with("HTTP/1.1 401 Unauthorized\r\n"), "{out}");
        let out = roundtrip(addr, &format!("GET /node HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\r\n"));
        assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");

        let out = roundtrip(addr, &format!("DELETE /forward?port=2121 HTTP/1.1\r\nauthorization: bearer {TOKEN}\r\n\r\n"));
        assert!(out.starts_with("HTTP/1.1 200 OK\r\n"), "{out}");

        let out = roundtrip(addr, "this is not http\r\n\r\n");
        assert!(out.starts_with("HTTP/1.1 400 "), "{out}");

        let out = roundtrip(addr, "POST /forward HTTP/1.1\r\nContent-Length: 999999\r\n\r\n");
        assert!(out.starts_with("HTTP/1.1 413 "), "{out}");
    }
}

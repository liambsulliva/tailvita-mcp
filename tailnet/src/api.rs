//! The listener's local HTTP API on `127.0.0.1:41112`, for apps on the Vita:
//! Tailvita MCP's own screen and VitDirStat. It reports the tailnet's state,
//! drives the sign-in, the VitaCompanion switch and its setup, and adds and
//! removes tailnet forwards.
//!
//! Every request must come from loopback and carry the token that the
//! listener writes to `TOKEN_PATH` at start-up, as `Authorization: Bearer
//! <token>`. The token changes on every start. The protocol is documented in
//! `tailnet/API.md`.
//!
//! The port is upstream's LocalAPI port. The listener turns upstream's
//! LocalAPI off (see `config.rs`), because its unauthenticated `logout`,
//! `down` and `up` let any app on the Vita take it off the tailnet.

use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use vita_log::{error, info, warn};

use crate::forwards::{AddError, Added, Registry, State, MAX_FORWARDS, MIN_PORT};
use crate::http::{self, Bad, Request};
use crate::hub::{is_title_id, Hub, StartInstall};
use crate::signin::{Login, Logout, SignInState, View};

pub const API_PORT: u16 = 41112;
/// Goes up when a client has to change.
pub const API_VERSION: u32 = 2;
/// Its own folder: never the one that holds the tailscale-vita config.
pub const TOKEN_DIR: &str = "ux0:data/tailscale-vita-api";
pub const TOKEN_PATH: &str = "ux0:data/tailscale-vita-api/token";

const API_STACK: usize = 64 * 1024;
/// How long a request waits for the accept thread to bind a port.
const BIND_WAIT: Duration = Duration::from_secs(3);
const PAGE_WAIT: Duration = Duration::from_secs(2);
const LOGOUT_WAIT: Duration = Duration::from_secs(25);

pub struct Api {
    pub token: String,
    /// Ports an app may not take: config.toml forwards, this API's port and
    /// the single-instance lock.
    pub reserved: Vec<u16>,
    pub registry: &'static Registry,
    pub hub: &'static Hub,
    pub signin: &'static SignInState,
    pub bind_wait: Duration,
    pub now: fn() -> u64,
    pub lan_ip: fn() -> Option<Ipv4Addr>,
    /// Puts the "Connect a computer" page up.
    pub start_page: fn(&'static Hub, &'static SignInState),
    /// Starts the VitaCompanion 1.12 installer worker.
    pub start_install: fn(&'static Hub),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Value,
}

fn reply(status: u16, body: Value) -> Response {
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
pub fn start(reserved: Vec<u16>, registry: &'static Registry, hub: &'static Hub, signin: &'static SignInState) -> bool {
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
    let api = Api {
        token,
        reserved,
        registry,
        hub,
        signin,
        bind_wait: BIND_WAIT,
        now: crate::uptime_ms,
        lan_ip: crate::hub::lan_ip,
        start_page: crate::page::start,
        start_install: crate::install::start,
    };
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
    http::serve(listener, "api-req", || false, move |stream| serve_one(stream, &api));
}

fn serve_one(mut stream: TcpStream, api: &Api) {
    let peer = stream.peer_addr().ok();
    let resp = match peer {
        // Bound to 127.0.0.1, so this holds already; checked again in case
        // the bind address ever changes.
        Some(p) if p.ip().is_loopback() => match http::read_request(&mut stream) {
            Ok(req) => {
                let resp = handle(&req, api);
                // A screen polls GET /state every second.
                if req.method != "GET" || resp.status >= 400 {
                    info!(method = %req.method, path = %req.path, status = resp.status, "api.request");
                }
                resp
            }
            Err(Bad(status, text)) => error_reply(status, text),
        },
        _ => {
            warn!(peer = ?peer, "api.refused.not_loopback");
            error_reply(403, "loopback only")
        }
    };
    let _ = http::write_response(&mut stream, resp.status, "application/json", "", resp.body.to_string().as_bytes());
}

#[derive(Deserialize)]
struct ForwardBody {
    port: u16,
    #[serde(default = "default_kind")]
    kind: String,
    #[serde(default)]
    app: Option<String>,
}

fn default_kind() -> String {
    "ftp".into()
}

#[derive(Deserialize)]
struct CompanionBody {
    shared: bool,
}

#[derive(Deserialize)]
struct AppBody {
    app: String,
}

fn query<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='))
}

fn entry_json(port: u16, state: &State) -> Value {
    let mut v = json!({ "port": port, "kind": "ftp", "state": state.name() });
    if let State::Failed(e) = state {
        v["error"] = json!(e);
    }
    v
}

fn users(api: &Api) -> Vec<String> {
    let ftp: Vec<_> = api.registry.list().into_iter().map(|e| e.app).collect();
    api.hub.users(&ftp)
}

fn tailnet(api: &Api) -> View {
    api.signin.view((api.lan_ip)().is_some())
}

/// Wait until `is_done` or `timeout`.
fn wait(timeout: Duration, is_done: impl Fn() -> bool) {
    let deadline = Instant::now() + timeout;
    while !is_done() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn handle(req: &Request, api: &Api) -> Response {
    let authorized = req.bearer.as_deref().is_some_and(|t| token_matches(t, &api.token));
    if !authorized {
        return error_reply(401, "missing or wrong token");
    }
    let now = (api.now)();
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/state") => {
            let t = tailnet(api);
            let companion = api.hub.companion_json(now);
            reply(
                200,
                json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "api": API_VERSION,
                    "tailnet": {
                        "state": t.state,
                        "ip": t.ip.map(|ip| ip.to_string()),
                        "name": t.name,
                        "login_url": t.login_url,
                        "expired": t.expired,
                        "error": t.error,
                    },
                    "companion": companion,
                    "setup": api.hub.setup_json(now),
                    "users": users(api),
                }),
            )
        }
        (_, "/state") => error_reply(405, "use GET"),
        ("GET", "/node") => {
            let t = tailnet(api);
            reply(
                200,
                json!({
                    "tailnet": if t.is_up() { "up" } else { "down" },
                    "ip": t.ip.map(|ip| ip.to_string()),
                    "name": t.name,
                }),
            )
        }
        (_, "/node") => error_reply(405, "use GET"),
        ("POST", "/login") => match api.signin.login() {
            Login::Started => reply(202, json!({ "state": "signing_in" })),
            Login::Already => reply(200, json!({ "state": tailnet(api).state })),
        },
        ("DELETE", "/login") => {
            api.signin.cancel();
            reply(200, json!({ "state": tailnet(api).state }))
        }
        (_, "/login") => error_reply(405, "use POST or DELETE"),
        ("POST", "/logout") => match api.signin.logout((api.lan_ip)().is_some(), LOGOUT_WAIT) {
            Logout::Done => {
                api.hub.set_shared(false);
                api.registry.clear();
                reply(200, json!({ "state": "signed_out" }))
            }
            Logout::NotUp => error_reply(409, "the tailnet isn't up"),
            Logout::Failed => error_reply(502, "Tailscale didn't confirm the sign-out"),
        },
        (_, "/logout") => error_reply(405, "use POST"),
        ("PUT", "/companion") => share(req, api, now),
        (_, "/companion") => error_reply(405, "use PUT"),
        ("POST", "/setup") => {
            if (api.lan_ip)().is_none() {
                return error_reply(409, "no Wi-Fi");
            }
            api.hub.begin_setup(now);
            (api.start_page)(api.hub, api.signin);
            wait(PAGE_WAIT.min(api.bind_wait), || api.hub.page_url().is_some());
            reply(200, api.hub.setup_json(now))
        }
        ("DELETE", "/setup") => {
            if api.hub.end_setup(now) {
                reply(200, api.hub.setup_json(now))
            } else {
                error_reply(409, "install is running")
            }
        }
        (_, "/setup") => error_reply(405, "use POST or DELETE"),
        ("POST", "/setup/install") => {
            if (api.lan_ip)().is_none() {
                return error_reply(409, "no Wi-Fi");
            }
            match api.hub.begin_install(now) {
                StartInstall::AlreadyRunning => reply(200, api.hub.setup_json(now)),
                StartInstall::InProgress => reply(202, api.hub.setup_json(now)),
                StartInstall::Started => {
                    (api.start_install)(api.hub);
                    reply(202, api.hub.setup_json(now))
                }
            }
        }
        (_, "/setup/install") => error_reply(405, "use POST"),
        ("POST", "/setup/restart") => match api.hub.begin_restart(now) {
            Ok(missing) if missing.is_empty() => reply(200, api.hub.setup_json(now)),
            Ok(missing) => reply(409, json!({ "error": "VitaCompanion isn't ready", "missing": missing })),
            Err(()) => error_reply(500, "the progress couldn't be saved"),
        },
        (_, "/setup/restart") => error_reply(405, "use POST"),
        ("POST", "/app") => match serde_json::from_slice::<AppBody>(&req.body) {
            Ok(b) if is_title_id(&b.app) => {
                api.hub.add_app(&b.app);
                reply(200, json!({ "users": users(api) }))
            }
            _ => error_reply(400, "body must be JSON like {\"app\":\"ABCD00001\"}"),
        },
        ("DELETE", "/app") => match query(&req.query, "app") {
            None => error_reply(400, "need ?app=<title id>"),
            Some(app) if api.hub.remove_app(app) => reply(200, json!({ "users": users(api) })),
            Some(_) => error_reply(404, "no such app"),
        },
        (_, "/app") => error_reply(405, "use POST or DELETE"),
        ("POST", "/stop") => {
            let users = users(api);
            api.hub.request_stop();
            reply(200, json!({ "users": users }))
        }
        (_, "/stop") => error_reply(405, "use POST"),
        ("GET", "/forward") => {
            let list: Vec<_> = api.registry.list().iter().map(|e| entry_json(e.port, &e.state)).collect();
            reply(200, json!({ "forwards": list }))
        }
        ("POST", "/forward") => add_forward(req, api),
        ("DELETE", "/forward") => match query(&req.query, "port").and_then(|p| p.parse().ok()) {
            None => error_reply(400, "need ?port=<n>"),
            Some(port) if api.registry.remove(port) => reply(200, json!({ "port": port, "removed": true })),
            Some(_) => error_reply(404, "no such forward"),
        },
        (_, "/forward") => error_reply(405, "use GET, POST or DELETE"),
        _ => error_reply(404, "no such endpoint"),
    }
}

fn share(req: &Request, api: &Api, now: u64) -> Response {
    let Ok(body) = serde_json::from_slice::<CompanionBody>(&req.body) else {
        return error_reply(400, "body must be JSON like {\"shared\":true}");
    };
    if body.shared && !api.hub.probe(now).running {
        return error_reply(409, "VitaCompanion isn't running");
    }
    if !api.hub.set_shared(body.shared) {
        return error_reply(500, "the choice couldn't be saved");
    }
    api.registry.bump();
    if body.shared && api.registry.has_session() {
        wait(api.bind_wait, || api.hub.are_ports_settled());
    }
    reply(200, api.hub.companion_json(now))
}

fn add_forward(req: &Request, api: &Api) -> Response {
    let body: ForwardBody = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(_) => return error_reply(400, "body must be JSON like {\"port\":2121,\"kind\":\"ftp\"}"),
    };
    if body.kind != "ftp" {
        return error_reply(400, "kind must be \"ftp\"");
    }
    if body.app.as_deref().is_some_and(|a| !is_title_id(a)) {
        return error_reply(400, "app must be a title id");
    }
    let added = match api.registry.add(body.port, &api.reserved, body.app.as_deref()) {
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
    use crate::hub::tests::{fake_companion, places};
    use crate::hub::Places;
    use std::io::{Read, Write};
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
        api_at(places(&format!("api-{:?}", thread::current().id())))
    }

    fn api_at(places: Places) -> Api {
        let signin = Box::leak(Box::new(SignInState::new(&places.dir, false)));
        let hub = Box::leak(Box::new(Hub::new(places, false, false)));
        Api {
            token: TOKEN.into(),
            reserved: vec![1337, 1338, 1339, API_PORT, 41338],
            registry: Box::leak(Box::new(Registry::new())),
            bind_wait: Duration::from_millis(20),
            hub,
            signin,
            now: || 0,
            lan_ip: || Some(Ipv4Addr::new(192, 0, 2, 7)),
            start_page: |hub, _| hub.set_page_url(Some("http://192.0.2.7:8080".into())),
            start_install: |_| {},
        }
    }

    fn call(api: &Api, method: &str, target: &str, body: &str) -> (u16, Value) {
        let r = handle(&req(method, target, Some(TOKEN), body), api);
        (r.status, r.body)
    }

    #[test]
    fn a_new_vita_is_signed_out_and_uses_nothing() {
        let api = api();
        assert_eq!(
            call(&api, "GET", "/state", ""),
            (
                200,
                json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "api": 2,
                    "tailnet": { "state": "signed_out", "ip": null, "name": null, "login_url": null, "expired": false, "error": null },
                    "companion": { "running": false, "version": null, "shared": false, "ports": "closed", "update_available": false },
                    "setup": { "step": "none", "url": null, "files": "missing", "config": "missing", "install": null },
                    "users": [],
                })
            )
        );
        assert_eq!(call(&api, "GET", "/node", "").1, json!({ "tailnet": "down", "ip": null, "name": null }));
        assert_eq!(call(&api, "POST", "/node", "").0, 405);
        assert_eq!(call(&api, "POST", "/state", "").0, 405);
    }

    #[test]
    fn sign_in_starts_and_is_cancelled() {
        let api = api();
        assert_eq!(call(&api, "POST", "/login", "").0, 202);
        assert_eq!(call(&api, "GET", "/state", "").1["tailnet"]["state"], "signing_in");
        assert_eq!(call(&api, "POST", "/login", "").0, 202);
        assert_eq!(call(&api, "DELETE", "/login", "").1["state"], "signed_out");
        assert_eq!(call(&api, "POST", "/logout", "").0, 409, "signing out needs the tailnet");
    }

    #[test]
    fn sharing_needs_a_running_companion_to_turn_on() {
        let api = api();
        assert_eq!(call(&api, "PUT", "/companion", r#"{"shared":true}"#).0, 409);
        assert_eq!(call(&api, "PUT", "/companion", "{}").0, 400);
        assert_eq!(call(&api, "PUT", "/companion", r#"{"shared":false}"#).0, 200);

        let api = api_at(Places { companion: fake_companion(), ..places("api-share") });
        let before = api.registry.generation();
        let (status, body) = call(&api, "PUT", "/companion", r#"{"shared":true}"#);
        assert_eq!(status, 200);
        assert_eq!(body, json!({ "running": true, "version": "1.13", "shared": true, "ports": "waiting", "update_available": false }));
        assert!(api.registry.generation() > before, "the accept thread is told");
        assert_eq!(call(&api, "GET", "/state", "").1["users"], json!(["companion"]));
    }

    #[test]
    fn setup_runs_from_install_to_restart() {
        let p = places("api-setup");
        let tai = p.ur0_tai.clone();
        std::fs::write(tai.join("config.txt"), "*KERNEL\n*main\n").unwrap();
        let api = api_at(p);

        // Connect page still works on POST /setup without changing install step.
        let (status, body) = call(&api, "POST", "/setup", "");
        assert_eq!((status, &body["step"], &body["url"]), (200, &json!("none"), &json!("http://192.0.2.7:8080")));
        assert_eq!(call(&api, "POST", "/setup/restart", "").1["missing"], json!(["files", "config"]));

        // Start install: 202 while running, DELETE /setup refused with 409.
        let (status, body) = call(&api, "POST", "/setup/install", "");
        assert_eq!(status, 202);
        assert_eq!(body["step"], "installing");
        assert_eq!(body["install"]["state"], "running");
        assert_eq!(body["install"]["steps"][0]["state"], "running");
        assert_eq!(call(&api, "DELETE", "/setup", "").0, 409);

        // Run installer synchronously with a mock fetcher.
        crate::install::run(api.hub, |_, _, _| Ok(b"plugin".to_vec()));
        let (_, state) = call(&api, "GET", "/state", "");
        assert_eq!(state["setup"]["step"], "ready");
        assert_eq!(state["setup"]["files"], "ok");
        assert_eq!(state["setup"]["config"], "ok");
        assert_eq!(state["setup"]["install"]["state"], "ready");
        assert_eq!(state["setup"]["install"]["steps"][2]["state"], "done");
        assert_eq!(state["setup"]["install"]["steps"][3]["state"], "waiting");

        assert_eq!(call(&api, "POST", "/setup/restart", "").1["step"], "restarting");
        assert_eq!(call(&api, "DELETE", "/setup", "").1["step"], "none");
        assert_eq!(call(&api, "GET", "/state", "").1["users"], json!([]));
        let offline = Api { lan_ip: || None, ..api };
        assert_eq!(call(&offline, "POST", "/setup", "").0, 409);
        assert_eq!(call(&offline, "POST", "/setup/install", "").0, 409);
    }

    #[test]
    fn apps_are_counted_and_stop_names_them() {
        let api = api();
        assert_eq!(call(&api, "POST", "/app", r#"{"app":"TVIT00013"}"#).1, json!({ "users": ["app:TVIT00013"] }));
        assert_eq!(call(&api, "POST", "/app", r#"{"app":"../../x"}"#).0, 400);
        assert_eq!(call(&api, "POST", "/forward", r#"{"port":2121,"app":"nope"}"#).0, 400);
        assert_eq!(call(&api, "POST", "/forward", r#"{"port":2121,"app":"VDST00001"}"#).0, 202);
        assert!(!api.hub.should_exit(true, 0));
        assert_eq!(call(&api, "POST", "/stop", "").1, json!({ "users": ["ftp:VDST00001", "app:TVIT00013"] }));
        assert!(api.hub.should_exit(true, 0));
        assert_eq!(call(&api, "DELETE", "/app?app=TVIT00013", "").0, 200);
        assert_eq!(call(&api, "DELETE", "/app?app=TVIT00013", "").0, 404);
    }

    fn req(method: &str, target: &str, bearer: Option<&str>, body: &str) -> Request {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        Request {
            method: method.into(),
            path: path.into(),
            query: query.into(),
            bearer: bearer.map(Into::into),
            body: body.as_bytes().to_vec(),
            ..Request::default()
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
            ("GET", "/state"),
            ("POST", "/login"),
            ("DELETE", "/login"),
            ("POST", "/logout"),
            ("PUT", "/companion"),
            ("POST", "/setup"),
            ("POST", "/setup/restart"),
            ("DELETE", "/setup"),
            ("POST", "/app"),
            ("DELETE", "/app?app=TVIT00013"),
            ("POST", "/stop"),
            ("GET", "/no-such-endpoint"),
        ] {
            assert_eq!(handle(&req(m, p, None, ""), &api).status, 401, "{m} {p} without a token");
            assert_eq!(handle(&req(m, p, Some("nope"), ""), &api).status, 401, "{m} {p} with a wrong token");
            let near = format!("{}0", &TOKEN[..63]);
            assert_eq!(handle(&req(m, p, Some(&near), ""), &api).status, 401);
        }
        assert!(api.registry.list().is_empty());
    }

    #[test]
    fn the_upstream_paths_are_gone() {
        let api = api();
        for p in ["/localapi/v0/logout", "/localapi/v0/down", "/localapi/v0/status"] {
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

//! The VitaCompanion setup page, served to the local network while the setup
//! is open. It only reads: nothing sent to it changes anything, and it never
//! has the token, a key, the sign-in link or the account name.

use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use vita_log::{info, warn};

use crate::http::{self, Request};
use crate::hub::{lan_ip, Hub};
use crate::signin::SignInState;

const PORTS: std::ops::RangeInclusive<u16> = 8080..=8089;
const HTML: &str = include_str!("../page/setup.html");
const HEADERS: &str = "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; \
img-src data:; connect-src 'self'; frame-ancestors 'none'\r\n";

static IS_SERVING: AtomicBool = AtomicBool::new(false);

/// Serve the page on a thread of its own until the setup ends. Does nothing
/// if it is up already.
pub fn start(hub: &'static Hub, signin: &'static SignInState) {
    if IS_SERVING.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = thread::Builder::new().name("setup-page".into()).stack_size(64 * 1024).spawn(move || {
        while hub.is_page_wanted(crate::uptime_ms()) {
            let Some((listener, ip)) = lan_ip().and_then(|ip| Some((bind(ip)?, ip))) else {
                thread::sleep(Duration::from_secs(1));
                continue;
            };
            let Ok(addr) = listener.local_addr() else { continue };
            info!(port = addr.port(), "page.listen");
            hub.set_page_url(Some(format!("http://{addr}")));
            // Bound to one address, so a change of network needs a new bind.
            http::serve(
                listener,
                "page",
                || !hub.is_page_wanted(crate::uptime_ms()) || lan_ip() != Some(ip),
                move |stream| serve_one(stream, addr, hub, signin),
            );
            hub.set_page_url(None);
            info!("page.closed");
        }
        IS_SERVING.store(false, Ordering::Release);
        // Opened again between the last check and the line above.
        if hub.is_page_wanted(crate::uptime_ms()) {
            start(hub, signin);
        }
    });
    if let Err(e) = spawned {
        warn!(error = %e, "page.spawn_failed");
        IS_SERVING.store(false, Ordering::Release);
    }
}

fn bind(ip: Ipv4Addr) -> Option<TcpListener> {
    PORTS.into_iter().find_map(|port| TcpListener::bind((ip, port)).ok())
}

fn serve_one(mut stream: TcpStream, addr: SocketAddr, hub: &Hub, signin: &SignInState) {
    let (status, kind, body) = match http::read_request(&mut stream) {
        Err(http::Bad(status, text)) => (status, "text/plain", text.as_bytes().to_vec()),
        Ok(req) => match route(&req, addr) {
            Err((status, text)) => (status, "text/plain", text.as_bytes().to_vec()),
            Ok(Route::Page) => {
                hub.note_page_request(crate::uptime_ms());
                (200, "text/html; charset=utf-8", HTML.as_bytes().to_vec())
            }
            Ok(Route::State) => {
                hub.note_page_request(crate::uptime_ms());
                let now = crate::uptime_ms();
                let name = signin.view(true).name;
                (200, "application/json", state(hub, addr, name, now).to_string().into_bytes())
            }
        },
    };
    let _ = http::write_response(&mut stream, status, kind, HEADERS, &body);
}

#[derive(Debug, PartialEq, Eq)]
enum Route {
    Page,
    State,
}

/// A wrong `Host` means a web page elsewhere pointed its own name at the
/// Vita (DNS rebinding), so only the Vita's address counts.
fn route(req: &Request, addr: SocketAddr) -> Result<Route, (u16, &'static str)> {
    if req.host.as_deref() != Some(addr.to_string().as_str()) {
        return Err((403, "wrong host"));
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => Ok(Route::Page),
        ("GET", "/state.json") => Ok(Route::State),
        (_, "/" | "/state.json") => Err((405, "use GET")),
        _ => Err((404, "not found")),
    }
}

fn state(hub: &Hub, addr: SocketAddr, name: Option<String>, now: u64) -> Value {
    let running = hub.probe(now).running;
    let checks = hub.checks(now);
    json!({
        "ip": addr.ip().to_string(),
        "name": name,
        "files": checks.files.name(),
        "config": checks.config.name(),
        "running": running,
        "shared": hub.is_shared(),
        "failed": hub.has_setup_failed(now),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::tests::places;

    fn req(method: &str, path: &str, host: &str) -> Request {
        Request { method: method.into(), path: path.into(), host: Some(host.into()), ..Request::default() }
    }

    #[test]
    fn only_get_with_the_vitas_own_address_is_answered() {
        let addr: SocketAddr = "192.0.2.7:8080".parse().unwrap();
        assert_eq!(route(&req("GET", "/", "192.0.2.7:8080"), addr), Ok(Route::Page));
        assert_eq!(route(&req("GET", "/state.json", "192.0.2.7:8080"), addr), Ok(Route::State));
        for host in ["evil.example:8080", "192.0.2.7", "192.0.2.7:8081", "vita.example.ts.net:8080", ""] {
            assert_eq!(route(&req("GET", "/", host), addr).unwrap_err().0, 403, "{host}");
        }
        assert_eq!(route(&Request { method: "GET".into(), path: "/".into(), ..Request::default() }, addr).unwrap_err().0, 403);
        assert_eq!(route(&req("POST", "/", "192.0.2.7:8080"), addr).unwrap_err().0, 405);
        assert_eq!(route(&req("GET", "/token", "192.0.2.7:8080"), addr).unwrap_err().0, 404);
    }

    #[test]
    fn the_state_has_only_the_listed_fields() {
        let hub = Hub::new(places("pagestate"), false, false);
        let s = state(&hub, "192.0.2.7:8080".parse().unwrap(), Some("vita.example.ts.net".into()), 0);
        assert_eq!(
            s,
            json!({ "ip": "192.0.2.7", "name": "vita.example.ts.net", "files": "missing", "config": "missing",
                    "running": false, "shared": false, "failed": false })
        );
    }

    #[test]
    fn the_page_holds_everything_itself() {
        assert!(HTML.len() < 12 * 1024, "{} bytes", HTML.len());
        for external in ["<script src", "<link rel=\"stylesheet", "@import", "url("] {
            assert!(!HTML.contains(external), "{external}");
        }
    }
}

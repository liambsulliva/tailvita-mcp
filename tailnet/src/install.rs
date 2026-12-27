//! Downloads and installs pinned VitaCompanion 1.13 slim plugins into `ur0:tai`
//! and registers them in the active taiHEN config.
//!
//! The user plugin comes from the `1.13-slim` release of
//! `liambsulliva/vitacompanion-slim` (commit `e7843f3` on top of upstream 1.13).
//! It starts with a 64 KiB heap and allocates large buffers on demand, so it
//! fits beside other `*main` plugins where upstream's 1 MiB heap left a Vita
//! stuck at boot. The kernel plugin is the same file as upstream 1.13.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use url::Url;
use vita_log::{info, warn};

use crate::hub::Hub;
use crate::{safe_file, tai};

pub const VERSION: &str = "1.13";

fn parse_version_pair(v: &str) -> Option<(u32, u32)> {
    let mut parts = v.trim().split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor_raw = parts.next()?;
    let digits: String = minor_raw.chars().take_while(|c| c.is_ascii_digit()).collect();
    let minor: u32 = digits.parse().ok()?;
    Some((major, minor))
}

/// True when VitaCompanion reports a version older than `VERSION`.
pub fn is_older_than_pinned(running_version: Option<&str>) -> bool {
    match (running_version.and_then(parse_version_pair), parse_version_pair(VERSION)) {
        (Some(running), Some(pinned)) => running < pinned,
        _ => false,
    }
}

macro_rules! release_file {
    ($name:literal) => {
        concat!(
            "https://github.com/liambsulliva/vitacompanion-slim/releases/download/1.13-slim/",
            $name
        )
    };
}

const USER_URL: &str = release_file!("vitacompanion.suprx");
const USER_SIZE: usize = 53_385;
const USER_SHA256: &str = "78de0a86c7bfaf1e555d1e37f7eb43966d464d32cae0aefce92a1cf2274d1d6b";

const KERNEL_URL: &str = release_file!("vitacompanion_kernel.skprx");
const KERNEL_SIZE: usize = 15_604;
const KERNEL_SHA256: &str = "d1f00fb63cb8879252dee67c14a8db9aaa59f00003d1c5d3150de52c2992d00e";

const IO_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_REDIRECTS: usize = 5;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const WORKER_STACK: usize = 128 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Waiting,
    Running,
    Done,
    Failed,
}

impl StepState {
    pub fn name(self) -> &'static str {
        match self {
            StepState::Waiting => "waiting",
            StepState::Running => "running",
            StepState::Done => "done",
            StepState::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallState {
    Running,
    Ready,
    Done,
    Failed,
}

impl InstallState {
    pub fn name(self) -> &'static str {
        match self {
            InstallState::Running => "running",
            InstallState::Ready => "ready",
            InstallState::Done => "done",
            InstallState::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepProgress {
    pub id: &'static str,
    pub state: StepState,
    pub detail: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallProgress {
    pub state: InstallState,
    pub steps: [StepProgress; 4],
}

impl InstallProgress {
    pub fn new() -> Self {
        Self {
            state: InstallState::Running,
            steps: [
                StepProgress {
                    id: "download",
                    state: StepState::Running,
                    detail: Some("Downloading vitacompanion_kernel.skprx".into()),
                    error: None,
                },
                StepProgress { id: "copy", state: StepState::Waiting, detail: None, error: None },
                StepProgress { id: "config", state: StepState::Waiting, detail: None, error: None },
                StepProgress { id: "restart", state: StepState::Waiting, detail: None, error: None },
            ],
        }
    }

    pub fn ready_from_card() -> Self {
        Self {
            state: InstallState::Ready,
            steps: [
                StepProgress { id: "download", state: StepState::Done, detail: None, error: None },
                StepProgress { id: "copy", state: StepState::Done, detail: None, error: None },
                StepProgress { id: "config", state: StepState::Done, detail: None, error: None },
                StepProgress { id: "restart", state: StepState::Waiting, detail: None, error: None },
            ],
        }
    }

    pub fn is_running(&self) -> bool {
        self.state == InstallState::Running
    }

    pub fn mark_done(&mut self) {
        self.state = InstallState::Done;
        for s in &mut self.steps {
            s.state = StepState::Done;
            s.detail = None;
            s.error = None;
        }
    }

    pub fn to_json(&self) -> Value {
        let steps: Vec<Value> = self
            .steps
            .iter()
            .map(|s| json!({ "id": s.id, "state": s.state.name(), "detail": s.detail, "error": s.error }))
            .collect();
        json!({
            "version": VERSION,
            "state": self.state.name(),
            "steps": steps,
        })
    }
}

pub type Fetcher = fn(&str, usize, &str) -> Result<Vec<u8>, String>;

/// Spawn the installer on a worker thread.
pub fn start(hub: &'static Hub) {
    let spawned = thread::Builder::new()
        .name("vc-install".into())
        .stack_size(WORKER_STACK)
        .spawn(move || run(hub, download_https));
    if let Err(e) = spawned {
        warn!(error = %e, "install.spawn_failed");
        hub.fail_install_step(0, format!("couldn't start installer: {e}"));
    }
}

/// Run the three install steps synchronously, updating `hub` after each one.
pub fn run(hub: &Hub, fetch: Fetcher) {
    info!(version = VERSION, "install.start");

    hub.set_install_detail(0, "Downloading vitacompanion_kernel.skprx");
    let kernel_bytes = match fetch(KERNEL_URL, KERNEL_SIZE, KERNEL_SHA256) {
        Ok(b) => b,
        Err(e) => {
            warn!(step = "download", error = %e, "install.failed");
            hub.fail_install_step(0, e);
            return;
        }
    };
    hub.set_install_detail(0, "Downloading vitacompanion.suprx");
    let user_bytes = match fetch(USER_URL, USER_SIZE, USER_SHA256) {
        Ok(b) => b,
        Err(e) => {
            warn!(step = "download", error = %e, "install.failed");
            hub.fail_install_step(0, e);
            return;
        }
    };
    hub.advance_install_step(0, 1, "Writing ur0:tai/vitacompanion_kernel.skprx");

    let (ur0, ux0) = hub.tai_dirs();
    if let Err(e) = vita_fs::create_dir_all(&ur0).map_err(|e| format!("couldn't create ur0:tai: {e}")) {
        warn!(step = "copy", error = %e, "install.failed");
        hub.fail_install_step(1, e);
        return;
    }
    if let Err(e) = put_plugin(&ur0, tai::KERNEL, &kernel_bytes) {
        warn!(step = "copy", error = %e, "install.failed");
        hub.fail_install_step(1, e);
        return;
    }
    hub.set_install_detail(1, "Writing ur0:tai/vitacompanion.suprx");
    if let Err(e) = put_plugin(&ur0, tai::USER, &user_bytes) {
        warn!(step = "copy", error = %e, "install.failed");
        hub.fail_install_step(1, e);
        return;
    }
    hub.advance_install_step(1, 2, "Backing up config.txt and adding plugin lines");

    if let Err(e) = tai::install_config(&ur0, &ux0) {
        let msg = e.to_string();
        warn!(step = "config", error = %msg, "install.failed");
        hub.fail_install_step(2, msg);
        return;
    }
    hub.finish_install();
    info!(version = VERSION, "install.ready");
}

/// Puts one plugin in place after a backup of the file it replaces. The same
/// file already there is left alone.
fn put_plugin(dir: &Path, name: &str, data: &[u8]) -> Result<(), String> {
    let path = dir.join(name);
    match vita_fs::read(&path) {
        Ok(existing) if existing == data => return Ok(()),
        Ok(existing) => safe_file::back_up(&path, &existing).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("couldn't read {name}: {e}")),
    }
    safe_file::replace(&path, data).map_err(|e| e.to_string())
}

/// Download a file over HTTPS, follow up to `MAX_REDIRECTS` HTTPS redirects,
/// and check its exact byte length and SHA-256 digest in memory.
pub fn download_https(url: &str, expected_size: usize, expected_sha256: &str) -> Result<Vec<u8>, String> {
    let mut current = Url::parse(url).map_err(|e| format!("bad url: {e}"))?;
    for _ in 0..=MAX_REDIRECTS {
        if current.scheme() != "https" {
            return Err("refused non-HTTPS download".into());
        }
        match fetch_once(&current, expected_size)? {
            FetchOutcome::Body(bytes) => {
                verify_bytes(&bytes, expected_size, expected_sha256)?;
                return Ok(bytes);
            }
            FetchOutcome::Redirect(loc) => {
                current = current.join(&loc).map_err(|e| format!("bad redirect: {e}"))?;
            }
        }
    }
    Err("too many redirects".into())
}

enum FetchOutcome {
    Body(Vec<u8>),
    Redirect(String),
}

fn tls_config() -> Arc<ClientConfig> {
    let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(cfg)
}

fn fetch_once(url: &Url, max_body: usize) -> Result<FetchOutcome, String> {
    let host = url.host_str().ok_or_else(|| "missing host".to_string())?;
    let port = url.port_or_known_default().unwrap_or(443);
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS lookup failed: {e}"))?
        .next()
        .ok_or_else(|| "host didn't resolve".to_string())?;

    let tcp = TcpStream::connect_timeout(&addr, IO_TIMEOUT).map_err(|e| format!("connect failed: {e}"))?;
    let _ = tcp.set_read_timeout(Some(IO_TIMEOUT));
    let _ = tcp.set_write_timeout(Some(IO_TIMEOUT));

    let server_name = ServerName::try_from(host.to_string()).map_err(|_| "invalid TLS host".to_string())?;
    let conn = ClientConnection::new(tls_config(), server_name).map_err(|e| format!("TLS setup failed: {e}"))?;
    let mut tls = StreamOwned::new(conn, tcp);

    let mut target = url.path().to_string();
    if target.is_empty() {
        target.push('/');
    }
    if let Some(q) = url.query() {
        target.push('?');
        target.push_str(q);
    }
    let host_header = if port == 443 { host.to_string() } else { format!("{host}:{port}") };
    let req = format!(
        "GET {target} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: tailvita-mcp/{}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION")
    );
    tls.write_all(req.as_bytes()).map_err(|e| format!("request write failed: {e}"))?;
    tls.flush().map_err(|e| format!("request flush failed: {e}"))?;

    let (head, body_start, leftover) = read_headers(&mut tls)?;
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut resp = httparse::Response::new(&mut headers);
    match resp.parse(&head[..body_start]) {
        Ok(httparse::Status::Complete(_)) => {}
        _ => return Err("malformed HTTP response".into()),
    }
    let code = resp.code.unwrap_or(0);
    if matches!(code, 301 | 302 | 303 | 307 | 308) {
        let loc = resp
            .headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case("location"))
            .and_then(|h| std::str::from_utf8(h.value).ok())
            .ok_or_else(|| "redirect without Location".to_string())?;
        return Ok(FetchOutcome::Redirect(loc.trim().to_string()));
    }
    if code != 200 {
        return Err(format!("download returned HTTP {code}"));
    }

    let is_chunked = resp.headers.iter().any(|h| {
        h.name.eq_ignore_ascii_case("transfer-encoding")
            && std::str::from_utf8(h.value).is_ok_and(|v| v.to_ascii_lowercase().contains("chunked"))
    });
    let content_len = resp
        .headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("content-length"))
        .and_then(|h| std::str::from_utf8(h.value).ok())
        .and_then(|v| v.trim().parse::<usize>().ok());
    if let Some(len) = content_len {
        if len > max_body {
            return Err(format!("unexpected file size ({len} bytes)"));
        }
    }

    let mut raw = leftover;
    let cap = if is_chunked { max_body + 4096 } else { max_body + 1 };
    let mut buf = [0u8; 4096];
    loop {
        if raw.len() > cap {
            return Err("download exceeded expected size".into());
        }
        match tls.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("download read failed: {e}")),
        }
    }

    let body = if is_chunked { decode_chunked(&raw, max_body)? } else { raw };
    Ok(FetchOutcome::Body(body))
}

fn read_headers(r: &mut impl Read) -> Result<(Vec<u8>, usize, Vec<u8>), String> {
    let mut raw = Vec::with_capacity(1024);
    let mut buf = [0u8; 1024];
    loop {
        if let Some(end) = find_header_end(&raw) {
            let leftover = raw[end..].to_vec();
            return Ok((raw, end, leftover));
        }
        if raw.len() >= MAX_HEADER_BYTES {
            return Err("HTTP headers too large".into());
        }
        let n = r.read(&mut buf).map_err(|e| format!("header read failed: {e}"))?;
        if n == 0 {
            return Err("connection closed before headers".into());
        }
        raw.extend_from_slice(&buf[..n]);
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

fn decode_chunked(raw: &[u8], max_body: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut pos = 0;
    loop {
        let rel = raw[pos..].windows(2).position(|w| w == b"\r\n").ok_or_else(|| "truncated chunk".to_string())?;
        let line = std::str::from_utf8(&raw[pos..pos + rel]).map_err(|_| "bad chunk header".to_string())?;
        let size_str = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_str, 16).map_err(|_| "bad chunk size".to_string())?;
        pos += rel + 2;
        if size == 0 {
            return Ok(out);
        }
        if out.len().saturating_add(size) > max_body {
            return Err("download exceeded expected size".into());
        }
        if pos + size + 2 > raw.len() {
            return Err("truncated chunk body".into());
        }
        out.extend_from_slice(&raw[pos..pos + size]);
        pos += size + 2;
    }
}

fn verify_bytes(bytes: &[u8], expected_size: usize, expected_sha256: &str) -> Result<(), String> {
    if bytes.len() != expected_size {
        return Err(format!("size mismatch (got {} bytes, expected {expected_size})", bytes.len()));
    }
    let digest = Sha256::digest(bytes);
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    if hex != expected_sha256 {
        return Err("SHA-256 mismatch".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::Places;

    #[test]
    fn pinned_release_constants_are_well_formed() {
        for (url, size, sha) in [
            (USER_URL, USER_SIZE, USER_SHA256),
            (KERNEL_URL, KERNEL_SIZE, KERNEL_SHA256),
        ] {
            assert!(url.starts_with("https://github.com/liambsulliva/vitacompanion-slim/releases/download/1.13-slim/"));
            assert!(size > 0);
            assert_eq!(sha.len(), 64);
            assert!(sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        }
    }

    #[test]
    fn version_comparison_detects_older_companion_releases() {
        assert!(is_older_than_pinned(Some("1.08")));
        assert!(is_older_than_pinned(Some("1.12")));
        assert!(is_older_than_pinned(Some("0.99")));
        assert!(!is_older_than_pinned(Some("1.13")));
        assert!(!is_older_than_pinned(Some("1.13-slim")));
        assert!(!is_older_than_pinned(Some("1.14")));
        assert!(!is_older_than_pinned(Some("2.0")));
        assert!(!is_older_than_pinned(None));
        assert!(!is_older_than_pinned(Some("custom")));
    }

    #[test]
    fn verify_bytes_checks_size_and_sha256() {
        let data = b"hello vitacompanion";
        let digest = Sha256::digest(data);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert!(verify_bytes(data, data.len(), &hex).is_ok());
        assert!(verify_bytes(data, data.len() + 1, &hex).is_err());
        assert!(verify_bytes(data, data.len(), "0".repeat(64).as_str()).is_err());
    }

    #[test]
    fn decode_chunked_reassembles_chunks() {
        let body = decode_chunked(b"5\r\nhello\r\n6;ext=1\r\n world\r\n0\r\n\r\n", 32).unwrap();
        assert_eq!(body, b"hello world");
        assert!(decode_chunked(b"5\r\nhello\r\n0\r\n\r\n", 4).is_err());
    }

    const PLAIN: &str = "*KERNEL\nur0:tai/a.skprx\n*main\nur0:tai/b.suprx\n";

    fn vita(name: &str) -> (Hub, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("tailnet-install-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tai = dir.join("ur0");
        std::fs::create_dir_all(&tai).unwrap();
        std::fs::write(tai.join("config.txt"), PLAIN).unwrap();
        std::fs::write(tai.join(tai::KERNEL), "old kernel").unwrap();
        std::fs::write(tai.join(tai::USER), "old user").unwrap();
        let places = Places { ur0_tai: tai.clone(), ux0_tai: dir.join("ux0"), dir, companion: "127.0.0.1:9".parse().unwrap() };
        (Hub::new(places, false, false), tai)
    }

    fn good(url: &str, _: usize, _: &str) -> Result<Vec<u8>, String> {
        Ok(url.rsplit('/').next().unwrap().as_bytes().to_vec())
    }

    fn install(hub: &Hub, fetch: Fetcher) -> bool {
        hub.begin_install(0);
        run(hub, fetch);
        hub.setup_json(0)["install"]["state"] == "ready"
    }

    fn read(tai: &Path, name: &str) -> String {
        std::fs::read_to_string(tai.join(name)).unwrap_or_else(|_| "none".into())
    }

    fn assert_first_backups(tai: &Path) {
        assert_eq!(read(tai, "config.txt.bak"), PLAIN);
        assert_eq!(read(tai, "vitacompanion_kernel.skprx.bak"), "old kernel");
        assert_eq!(read(tai, "vitacompanion.suprx.bak"), "old user");
        let more = std::fs::read_dir(tai).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains(".bak2"));
        assert!(!more, "a second run saves nothing of its own");
    }

    #[test]
    fn two_installs_in_a_row_keep_the_first_backups() {
        let (hub, tai) = vita("twice");
        assert!(install(&hub, good));
        let config = read(&tai, "config.txt");
        assert!(install(&hub, good));
        assert_first_backups(&tai);
        assert_eq!(read(&tai, "config.txt"), config);
        assert_eq!(read(&tai, tai::USER), "vitacompanion.suprx");
    }

    #[test]
    fn a_retry_after_any_failed_step_keeps_the_first_backups() {
        let (hub, tai) = vita("download");
        assert!(!install(&hub, |_, _, _| Err("offline".into())));
        assert_eq!((read(&tai, "config.txt"), read(&tai, tai::USER)), (PLAIN.into(), "old user".into()));
        assert!(install(&hub, good));
        assert_first_backups(&tai);

        // a folder in the way of each file the installer writes stops it at that point
        for name in [tai::KERNEL, tai::USER, "config.txt"] {
            for suffix in [".bak.tmp", ".tmp", ".new"] {
                let blocked = format!("{name}{suffix}");
                let (hub, tai) = vita(&blocked);
                std::fs::create_dir(tai.join(&blocked)).unwrap();
                assert!(!install(&hub, good), "{blocked}");
                assert_eq!(read(&tai, "config.txt"), PLAIN, "{blocked}");
                assert!(!install(&hub, good), "{blocked} again");
                std::fs::remove_dir(tai.join(&blocked)).unwrap();
                assert!(install(&hub, good), "{blocked} cleared");
                assert_first_backups(&tai);
            }
        }
    }

    #[test]
    fn a_config_changed_between_installs_gets_its_own_backup() {
        let (hub, tai) = vita("changed");
        assert!(install(&hub, good));
        // a line added beside VitaCompanion's needs no edit, so no backup
        let edited = read(&tai, "config.txt") + "ur0:tai/c.suprx\n";
        std::fs::write(tai.join("config.txt"), &edited).unwrap();
        assert!(install(&hub, good));
        assert_eq!(read(&tai, "config.txt"), edited);
        assert_first_backups(&tai);
        // VitaCompanion's lines taken out by hand
        let changed = "*KERNEL\n*main\nur0:tai/c.suprx\n";
        std::fs::write(tai.join("config.txt"), changed).unwrap();
        std::fs::write(tai.join(tai::USER), "own build").unwrap();
        assert!(install(&hub, good));
        assert_eq!((read(&tai, "config.txt.bak"), read(&tai, "config.txt.bak2")), (PLAIN.into(), changed.into()));
        assert_eq!((read(&tai, "vitacompanion.suprx.bak"), read(&tai, "vitacompanion.suprx.bak2")), ("old user".into(), "own build".into()));
    }
}

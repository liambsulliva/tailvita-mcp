//! What the service remembers between requests: whether VitaCompanion is
//! shared, how far its setup is, and who still needs the service.
//!
//! The choices live in small files next to the log, so they survive a
//! restart of the service and of the Vita. Times are milliseconds since the
//! service started, passed in by the caller.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};
use vita_log::{error, info};

use crate::install::{InstallProgress, InstallState, StepState};
use crate::tai::{self, Check, Checks};

pub const FTP_PORT: u16 = 1337;
pub const COMMAND_PORT: u16 = 1338;

/// How long the service stays up with nothing using it.
const IDLE_EXIT_MS: u64 = 60_000;
/// How long a VitaCompanion or taiHEN answer is used again.
const PROBE_FRESH_MS: u64 = 5_000;
const CHECKS_FRESH_MS: u64 = 2_000;
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// VitaCompanion must have answered by then after a restart of the Vita.
const RESTART_GRACE_MS: u64 = 10_000;
const PAGE_IDLE_MS: u64 = 60 * 60_000;
/// The page stays up this long after the setup ends with sharing on.
const PAGE_LINGER_MS: u64 = 10 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    None,
    Installing,
    Ready,
    Restarting,
    Done,
}

impl Step {
    pub fn name(self) -> &'static str {
        match self {
            Step::None => "none",
            Step::Installing => "installing",
            Step::Ready => "ready",
            Step::Restarting => "restarting",
            Step::Done => "done",
        }
    }

    fn parse(text: &[u8]) -> Step {
        match text.trim_ascii() {
            b"ready" => Step::Ready,
            b"restarting" => Step::Restarting,
            b"done" => Step::Done,
            _ => Step::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartInstall {
    Started,
    InProgress,
    AlreadyRunning,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Companion {
    pub running: bool,
    pub version: Option<String>,
}

/// Where the hub reads from. Tests point it at a folder and a fake port.
pub struct Places {
    /// The listener's own folder.
    pub dir: PathBuf,
    pub ur0_tai: PathBuf,
    pub ux0_tai: PathBuf,
    pub companion: SocketAddr,
}

impl Default for Places {
    fn default() -> Self {
        Places {
            dir: crate::config::CONFIG_DIR.into(),
            ur0_tai: "ur0:tai".into(),
            ux0_tai: "ux0:tai".into(),
            companion: (Ipv4Addr::LOCALHOST, COMMAND_PORT).into(),
        }
    }
}

struct Page {
    url: Option<String>,
    last_request: u64,
    /// Set by the end of the setup while sharing is on.
    until: Option<u64>,
}

struct Inner {
    shared: bool,
    step: Step,
    /// The step was on the card when the service started, so a restart of
    /// the Vita may lie behind it.
    is_step_from_card: bool,
    install: Option<InstallProgress>,
    page: Option<Page>,
    companion: Companion,
    probed_at: Option<u64>,
    checks: Checks,
    checked_at: Option<u64>,
    /// Companion ports bound by the accept thread: port and success.
    bound: Vec<(u16, bool)>,
    apps: Vec<String>,
    idle_since: Option<u64>,
    stop: bool,
}

pub struct Hub {
    places: Places,
    /// `config.toml` forwards ports of its own, which count as `companion`.
    has_own_forwards: bool,
    inner: Mutex<Inner>,
}

impl Hub {
    /// `is_shared_before` is the choice for an install from before the
    /// sharing switch existed.
    pub fn new(places: Places, is_shared_before: bool, has_own_forwards: bool) -> Hub {
        let shared = match vita_fs::read(&places.dir.join("sharing")) {
            Ok(text) => text.trim_ascii() == b"on",
            Err(_) => is_shared_before,
        };
        let step = vita_fs::read(&places.dir.join("setup")).map_or(Step::None, |t| Step::parse(&t));
        let hub = Hub {
            places,
            has_own_forwards,
            inner: Mutex::new(Inner {
                shared,
                step,
                is_step_from_card: step != Step::None,
                install: (step == Step::Ready).then(InstallProgress::ready_from_card),
                page: None,
                companion: Companion::default(),
                probed_at: None,
                checks: Checks { files: Check::Unknown, config: Check::Unknown },
                checked_at: None,
                bound: Vec::new(),
                apps: Vec::new(),
                idle_since: Some(0),
                stop: false,
            }),
        };
        if step == Step::Done && shared {
            hub.set_step(&mut hub.lock(), Step::None);
        }
        hub
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, file: &str, text: &str) -> bool {
        let saved = vita_fs::write(&self.places.dir.join(file), text.as_bytes());
        if let Err(e) = &saved {
            error!(file, error = %e, "hub.save_failed");
        }
        saved.is_ok()
    }

    fn set_step(&self, g: &mut Inner, step: Step) -> bool {
        if g.step == step {
            return true;
        }
        info!(from = g.step.name(), to = step.name(), "setup.step");
        g.step = step;
        g.is_step_from_card = false;
        if step == Step::None {
            let _ = vita_fs::remove_file(&self.places.dir.join("setup"));
            return true;
        }
        self.save("setup", step.name())
    }

    // --- VitaCompanion ---

    pub fn is_shared(&self) -> bool {
        self.lock().shared
    }

    /// False if the choice couldn't be saved. Nothing changes then.
    pub fn set_shared(&self, shared: bool) -> bool {
        let mut g = self.lock();
        if !self.save("sharing", if shared { "on" } else { "off" }) {
            return false;
        }
        g.shared = shared;
        if !shared {
            g.bound.clear();
        }
        info!(shared, "companion.shared");
        true
    }

    /// The accept thread's result for a companion port, or a lost session.
    pub fn set_bound(&self, bound: Vec<(u16, bool)>) {
        self.lock().bound = bound;
    }

    fn ports(g: &Inner) -> &'static str {
        let open = |port| g.bound.iter().find(|b| b.0 == port).map(|b| b.1);
        match (g.shared, open(FTP_PORT), open(COMMAND_PORT)) {
            (false, ..) => "closed",
            (_, Some(true), Some(true)) => "open",
            (_, Some(false), _) | (_, _, Some(false)) => "failed",
            _ => "waiting",
        }
    }

    pub fn are_ports_settled(&self) -> bool {
        Self::ports(&self.lock()) != "waiting"
    }

    /// Ask VitaCompanion for its version, at most every 5 s.
    pub fn probe(&self, now: u64) -> Companion {
        let g = self.lock();
        if g.probed_at.is_some_and(|t| now.saturating_sub(t) < PROBE_FRESH_MS) {
            return g.companion.clone();
        }
        // Not held during the request, which can take 2 s.
        drop(g);
        let companion = ask_version(self.places.companion);
        let mut g = self.lock();
        g.probed_at = Some(now);
        if g.companion.running != companion.running {
            info!(running = companion.running, "companion.running");
        }
        g.companion = companion;
        let is_current = g.companion.running && !crate::install::is_older_than_pinned(g.companion.version.as_deref());
        if is_current && matches!(g.step, Step::Installing | Step::Ready | Step::Restarting) {
            if let Some(i) = g.install.as_mut() {
                i.mark_done();
            }
            self.set_step(&mut g, Step::Done);
        }
        g.companion.clone()
    }

    pub fn companion_json(&self, now: u64) -> Value {
        let c = self.probe(now);
        let update_available = c.running && crate::install::is_older_than_pinned(c.version.as_deref());
        let g = self.lock();
        json!({
            "running": c.running,
            "version": c.version,
            "shared": g.shared,
            "ports": Self::ports(&g),
            "update_available": update_available,
        })
    }

    // --- setup ---

    pub fn checks(&self, now: u64) -> Checks {
        let g = self.lock();
        if g.checked_at.is_some_and(|t| now.saturating_sub(t) < CHECKS_FRESH_MS) {
            return g.checks;
        }
        drop(g);
        let checks = tai::check(&self.places.ur0_tai, &self.places.ux0_tai);
        let mut g = self.lock();
        g.checked_at = Some(now);
        g.checks = checks;
        checks
    }

    /// Open the "Connect a computer" page. The caller then starts the server.
    pub fn begin_setup(&self, now: u64) {
        let mut g = self.lock();
        Self::want_page(&mut g, now);
    }

    pub fn begin_install(&self, now: u64) -> StartInstall {
        let c = self.probe(now);
        if c.running && !crate::install::is_older_than_pinned(c.version.as_deref()) {
            let mut g = self.lock();
            if let Some(i) = g.install.as_mut() {
                i.mark_done();
            }
            self.set_step(&mut g, Step::Done);
            return StartInstall::AlreadyRunning;
        }
        let mut g = self.lock();
        if g.install.as_ref().is_some_and(|i| i.is_running()) {
            return StartInstall::InProgress;
        }
        g.install = Some(InstallProgress::new());
        g.step = Step::Installing;
        g.is_step_from_card = false;
        StartInstall::Started
    }

    pub fn tai_dirs(&self) -> (PathBuf, PathBuf) {
        (self.places.ur0_tai.clone(), self.places.ux0_tai.clone())
    }

    pub fn set_install_detail(&self, idx: usize, detail: &str) {
        let mut g = self.lock();
        if let Some(i) = g.install.as_mut() {
            i.steps[idx].detail = Some(detail.into());
        }
    }

    pub fn advance_install_step(&self, done_idx: usize, next_idx: usize, next_detail: &str) {
        let mut g = self.lock();
        if let Some(i) = g.install.as_mut() {
            i.steps[done_idx].state = StepState::Done;
            i.steps[done_idx].detail = None;
            i.steps[done_idx].error = None;
            i.steps[next_idx].state = StepState::Running;
            i.steps[next_idx].detail = Some(next_detail.into());
            i.steps[next_idx].error = None;
        }
    }

    pub fn fail_install_step(&self, idx: usize, error: String) {
        let mut g = self.lock();
        if let Some(i) = g.install.as_mut() {
            i.state = InstallState::Failed;
            i.steps[idx].state = StepState::Failed;
            i.steps[idx].detail = None;
            i.steps[idx].error = Some(error);
        }
        g.checked_at = None;
    }

    pub fn finish_install(&self) {
        let mut g = self.lock();
        if let Some(i) = g.install.as_mut() {
            i.steps[2].state = StepState::Done;
            i.steps[2].detail = None;
            i.steps[2].error = None;
            i.state = InstallState::Ready;
        }
        g.checked_at = None;
        self.set_step(&mut g, Step::Ready);
    }

    /// After a restart the open tab must find the page again by itself.
    pub fn resume_setup(&self, now: u64) -> bool {
        let mut g = self.lock();
        if g.step == Step::None {
            return false;
        }
        Self::want_page(&mut g, now);
        true
    }

    fn want_page(g: &mut Inner, now: u64) {
        let url = g.page.take().and_then(|p| p.url);
        g.page = Some(Page { url, last_request: now, until: None });
    }

    /// What still keeps the Vita from restarting, or an empty list once
    /// `restarting` is on the card.
    pub fn begin_restart(&self, now: u64) -> Result<Vec<&'static str>, ()> {
        let checks = self.checks(now);
        let missing: Vec<_> = [("files", checks.files), ("config", checks.config)]
            .iter()
            .filter(|(_, c)| *c == Check::Missing)
            .map(|(name, _)| *name)
            .collect();
        if !missing.is_empty() {
            return Ok(missing);
        }
        if self.set_step(&mut self.lock(), Step::Restarting) {
            Ok(missing)
        } else {
            Err(())
        }
    }

    /// False when an install is actively running.
    pub fn end_setup(&self, now: u64) -> bool {
        let mut g = self.lock();
        if g.install.as_ref().is_some_and(|i| i.is_running()) {
            return false;
        }
        g.install = None;
        self.set_step(&mut g, Step::None);
        if !g.shared {
            g.page = None;
        } else if let Some(p) = g.page.as_mut() {
            p.until = Some(now + PAGE_LINGER_MS);
        }
        true
    }

    /// Whether the page should be up. Ends it when its time is over.
    pub fn is_page_wanted(&self, now: u64) -> bool {
        let mut g = self.lock();
        let is_over = g.page.as_ref().is_some_and(|p| {
            now.saturating_sub(p.last_request) >= PAGE_IDLE_MS || p.until.is_some_and(|t| now >= t)
        });
        if is_over {
            g.page = None;
        }
        g.page.is_some()
    }

    pub fn set_page_url(&self, url: Option<String>) {
        if let Some(p) = self.lock().page.as_mut() {
            p.url = url;
        }
    }

    pub fn page_url(&self) -> Option<String> {
        self.lock().page.as_ref().and_then(|p| p.url.clone())
    }

    pub fn note_page_request(&self, now: u64) {
        if let Some(p) = self.lock().page.as_mut() {
            p.last_request = now;
        }
    }

    /// The Vita restarted for the setup and VitaCompanion still isn't there.
    pub fn has_setup_failed(&self, now: u64) -> bool {
        let g = self.lock();
        g.step == Step::Restarting && g.is_step_from_card && !g.companion.running && now >= RESTART_GRACE_MS
    }

    pub fn setup_json(&self, now: u64) -> Value {
        let checks = self.checks(now);
        let g = self.lock();
        json!({
            "step": g.step.name(),
            "url": g.page.as_ref().and_then(|p| p.url.clone()),
            "files": checks.files.name(),
            "config": checks.config.name(),
            "install": g.install.as_ref().map(|i| i.to_json()),
        })
    }

    // --- who needs the service ---

    pub fn add_app(&self, app: &str) {
        let mut g = self.lock();
        if !g.apps.iter().any(|a| a == app) {
            g.apps.push(app.into());
        }
    }

    pub fn remove_app(&self, app: &str) -> bool {
        let mut g = self.lock();
        let before = g.apps.len();
        g.apps.retain(|a| a != app);
        g.apps.len() != before
    }

    #[cfg(feature = "daemon")]
    pub fn apps(&self) -> Vec<String> {
        self.lock().apps.clone()
    }

    /// `ftp` names the app of each forward, if it gave one.
    pub fn users(&self, ftp: &[Option<String>]) -> Vec<String> {
        let g = self.lock();
        let mut users = Vec::new();
        if g.shared || self.has_own_forwards {
            users.push("companion".into());
        }
        if g.page.is_some() || g.install.as_ref().is_some_and(|i| i.is_running()) {
            users.push("setup".into());
        }
        users.extend(ftp.iter().map(|a| a.as_ref().map_or("ftp".into(), |a| format!("ftp:{a}"))));
        users.extend(g.apps.iter().map(|a| format!("app:{a}")));
        users
    }

    // Only the background service has a main loop that ends by itself.
    #[cfg_attr(not(feature = "daemon"), allow(dead_code))]
    pub fn request_stop(&self) {
        self.lock().stop = true;
    }

    /// Whether the service should end now: it was told to, or nothing has
    /// used it for a minute.
    pub fn should_exit(&self, has_users: bool, now: u64) -> bool {
        let mut g = self.lock();
        if has_users {
            g.idle_since = None;
            return g.stop;
        }
        let since = *g.idle_since.get_or_insert(now);
        g.stop || now.saturating_sub(since) >= IDLE_EXIT_MS
    }
}

/// VitaCompanion answers `version` with `vitacompanion 1.08`.
fn ask_version(addr: SocketAddr) -> Companion {
    let ask = || -> std::io::Result<String> {
        let mut s = TcpStream::connect_timeout(&addr, PROBE_TIMEOUT)?;
        s.set_read_timeout(Some(PROBE_TIMEOUT))?;
        s.set_write_timeout(Some(PROBE_TIMEOUT))?;
        s.write_all(b"version\n")?;
        let mut text = Vec::new();
        let mut buf = [0u8; 64];
        while text.len() < 256 && !text.contains(&b'\n') {
            match s.read(&mut buf)? {
                0 => break,
                n => text.extend_from_slice(&buf[..n]),
            }
        }
        Ok(String::from_utf8_lossy(&text).into_owned())
    };
    match ask() {
        Ok(text) => Companion { running: !text.is_empty(), version: parse_version(&text) },
        Err(_) => Companion::default(),
    }
}

fn parse_version(text: &str) -> Option<String> {
    let mut words = text.split_whitespace().skip_while(|w| !w.eq_ignore_ascii_case("vitacompanion"));
    words.next()?;
    words.next().filter(|v| v.starts_with(|c: char| c.is_ascii_digit())).map(Into::into)
}

/// The Vita's Wi-Fi address, or `None` without Wi-Fi. Nothing is sent: a UDP
/// connect only picks the route.
pub fn lan_ip() -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match s.local_addr().ok()? {
        SocketAddr::V4(a) if !a.ip().is_loopback() && !a.ip().is_unspecified() => Some(*a.ip()),
        _ => None,
    }
}

/// A title id is 9 capital letters and digits.
pub fn is_title_id(s: &str) -> bool {
    s.len() == 9 && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// Files the launcher and the SceShell watchdog use. `keepalive` goes first,
/// so the watchdog doesn't start the service again.
#[cfg(feature = "daemon")]
pub fn clear_run_files(dir: &std::path::Path) {
    for file in ["keepalive", "start-now", "open-attempts"] {
        let _ = vita_fs::remove_file(&dir.join(file));
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::net::TcpListener;

    pub fn places(name: &str) -> Places {
        let dir = std::env::temp_dir().join(format!("tailnet-hub-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tai")).unwrap();
        // Bound and dropped, so nothing answers on it.
        let gone = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap();
        Places { ur0_tai: dir.join("tai"), ux0_tai: dir.join("ux0"), dir, companion: gone }
    }

    /// A stand-in for VitaCompanion's command port.
    pub fn fake_companion_version(ver: &'static str) -> SocketAddr {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut buf = [0u8; 16];
                let n = s.read(&mut buf).unwrap_or(0);
                if &buf[..n] == b"version\n" {
                    let _ = s.write_all(format!("vitacompanion {ver}\n").as_bytes());
                }
            }
        });
        addr
    }

    pub fn fake_companion() -> SocketAddr {
        fake_companion_version(crate::install::VERSION)
    }

    fn reopen(p: &Places) -> Places {
        Places { dir: p.dir.clone(), ur0_tai: p.ur0_tai.clone(), ux0_tai: p.ux0_tai.clone(), companion: p.companion }
    }

    #[test]
    fn the_sharing_choice_is_kept_and_old_installs_start_shared() {
        let p = places("share");
        assert!(!Hub::new(reopen(&p), false, false).is_shared());
        let hub = Hub::new(reopen(&p), true, false);
        assert!(hub.is_shared(), "an old config that forwards both ports");
        assert!(hub.set_shared(false));
        assert!(!Hub::new(reopen(&p), true, false).is_shared(), "the saved choice wins");
        let hub = Hub::new(p, false, false);
        assert_eq!(hub.companion_json(0)["ports"], "closed");
        hub.set_shared(true);
        assert_eq!(hub.companion_json(0)["ports"], "waiting");
        hub.set_bound(vec![(1337, true), (1338, false)]);
        assert_eq!(hub.companion_json(0)["ports"], "failed");
        hub.set_bound(vec![(1337, true), (1338, true)]);
        assert_eq!(hub.companion_json(0)["ports"], "open");
        hub.set_shared(false);
        assert_eq!(hub.companion_json(0)["ports"], "closed");
    }

    #[test]
    fn the_companion_is_asked_again_only_after_five_seconds() {
        let hub = Hub::new(Places { companion: fake_companion(), ..places("probe") }, false, false);
        assert_eq!(hub.probe(0), Companion { running: true, version: Some(crate::install::VERSION.into()) });
        hub.lock().companion.running = false;
        assert!(!hub.probe(4_999).running);
        assert!(hub.probe(5_000).running);
        assert_eq!(parse_version("> vitacompanion 1.13\n").as_deref(), Some("1.13"));
        assert_eq!(parse_version("Error: Could not read module version.\n"), None);
    }

    #[test]
    fn upgrade_from_older_companion_waits_for_restart_before_done() {
        let p = places("upgrade");
        let old = fake_companion_version("1.08");
        let hub = Hub::new(Places { companion: old, ..reopen(&p) }, false, false);
        assert_eq!(hub.companion_json(0)["update_available"], true);
        assert_eq!(hub.begin_install(0), StartInstall::Started);
        assert_eq!(hub.setup_json(0)["step"], "installing");
        // Probing again while 1.08 is still running must not mark setup done.
        hub.probe(10_000);
        assert_eq!(hub.setup_json(10_000)["step"], "installing");
        hub.finish_install();
        hub.probe(20_000);
        assert_eq!(hub.setup_json(20_000)["step"], "ready");
        // After a restart with 1.13 running, setup finishes and update_available clears.
        let after = Hub::new(Places { companion: fake_companion(), ..reopen(&p) }, false, false);
        assert_eq!(after.companion_json(0)["update_available"], false);
        assert_eq!(after.setup_json(0)["step"], "done");
        assert_eq!(after.begin_install(0), StartInstall::AlreadyRunning);
    }

    #[test]
    fn setup_continues_from_the_card_after_a_restart() {
        let p = places("setup");
        let hub = Hub::new(reopen(&p), false, false);
        assert!(!hub.resume_setup(0));
        assert_eq!(hub.begin_install(0), StartInstall::Started);
        assert_eq!(hub.setup_json(0)["step"], "installing");
        assert_eq!(hub.begin_restart(0), Ok(vec!["files", "config"]));
        std::fs::write(p.ur0_tai.join("vitacompanion.suprx"), b"u").unwrap();
        std::fs::write(p.ur0_tai.join("vitacompanion_kernel.skprx"), b"k").unwrap();
        assert_eq!(hub.begin_restart(5_000), Ok(vec!["config"]));
        assert_eq!(hub.setup_json(5_000)["step"], "installing", "a refused restart changes nothing");
        let config = "*KERNEL\nur0:tai/vitacompanion_kernel.skprx\n*main\nur0:tai/vitacompanion.suprx\n";
        std::fs::write(p.ur0_tai.join("config.txt"), config).unwrap();
        hub.finish_install();
        assert_eq!(hub.setup_json(10_000)["step"], "ready");
        // Reopening after choosing Later restores the ready install state.
        let reopened = Hub::new(reopen(&p), false, false);
        assert_eq!(reopened.setup_json(0)["step"], "ready");
        assert_eq!(reopened.setup_json(0)["install"]["state"], "ready");

        assert_eq!(hub.begin_restart(10_000), Ok(vec![]));
        assert!(!hub.has_setup_failed(60_000), "the Vita hasn't restarted yet");

        let hub = Hub::new(reopen(&p), false, false);
        assert!(hub.resume_setup(0));
        hub.probe(0);
        assert!(!hub.has_setup_failed(9_999));
        assert!(hub.has_setup_failed(10_000));

        let hub = Hub::new(Places { companion: fake_companion(), ..reopen(&p) }, false, false);
        hub.probe(0);
        assert_eq!(hub.setup_json(0)["step"], "done");
        hub.set_shared(true);
        assert_eq!(Hub::new(reopen(&p), false, false).setup_json(0)["step"], "none", "done and shared: nothing left");
    }

    #[test]
    fn the_page_ends_with_the_setup_or_after_an_hour() {
        let hub = Hub::new(places("page"), false, false);
        assert!(!hub.is_page_wanted(0));
        hub.begin_setup(0);
        hub.set_page_url(Some("http://192.0.2.7:8080".into()));
        hub.begin_setup(1_000);
        assert!(hub.page_url().is_some(), "asking again keeps the page");
        hub.note_page_request(2_000);
        assert!(hub.is_page_wanted(2_000 + PAGE_IDLE_MS - 1));
        assert!(!hub.is_page_wanted(2_000 + PAGE_IDLE_MS));
        hub.begin_setup(0);
        hub.end_setup(0);
        assert!(!hub.is_page_wanted(0));
        hub.begin_setup(0);
        hub.set_shared(true);
        hub.end_setup(1_000);
        assert_eq!(hub.users(&[]), ["companion", "setup"]);
        assert!(hub.is_page_wanted(1_000 + PAGE_LINGER_MS - 1));
        assert!(!hub.is_page_wanted(1_000 + PAGE_LINGER_MS));
    }

    #[test]
    fn the_service_ends_a_minute_after_its_last_user() {
        let hub = Hub::new(places("users"), false, false);
        assert!(!hub.should_exit(false, 59_999));
        assert!(hub.should_exit(false, 60_000), "nobody came after the start");
        hub.add_app("TVIT00013");
        hub.add_app("TVIT00013");
        assert_eq!(hub.users(&[Some("VDST00001".into()), None]), ["ftp:VDST00001", "ftp", "app:TVIT00013"]);
        assert!(!hub.should_exit(true, 100_000));
        assert!(hub.remove_app("TVIT00013"));
        assert!(!hub.remove_app("TVIT00013"));
        assert!(!hub.should_exit(false, 200_000));
        assert!(!hub.should_exit(false, 259_999));
        assert!(hub.should_exit(false, 260_000));
        hub.request_stop();
        assert!(hub.should_exit(true, 0), "stop ends it whoever uses it");
        assert!(is_title_id("VDST00001"));
        assert!(!is_title_id("vdst00001") && !is_title_id("../VDST00") && !is_title_id(""));
        assert_eq!(Hub::new(places("own"), false, true).users(&[]), ["companion"]);
    }
}

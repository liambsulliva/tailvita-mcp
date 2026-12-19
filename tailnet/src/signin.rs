//! The Tailscale sign-in: whether the Vita is signed in, the link while a
//! sign-in waits, and the thread that runs the Tailscale runtime.
//!
//! The listener never asks Tailscale for a link by itself. It signs in with
//! the saved keys, and when those don't work it waits for `POST /login`.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use tailscale_vita::{
    run_supervised_with, Config, ControlHandle, ControlSignal, LogoutResult, LoopExit, OnlineState, Runtime,
    RuntimeError, RuntimeSnapshot, SignIn,
};
use ts_control::ControlError;
use vita_log::{error, info, warn};
use vita_sync::RwLock;

/// Holds `signed-out` or `expired`. While it exists the listener doesn't
/// contact Tailscale, and an auth key in the config is ignored.
const MARKER: &str = "signed-out";
/// Attempts in a row that must fail before the state is `offline`.
const OFFLINE_AFTER: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    SignedOut { expired: bool },
    SigningIn,
    /// Signed in, or trying the saved keys.
    Running,
    Failed(String),
}

#[derive(Clone)]
struct Live {
    snapshot: Arc<RwLock<RuntimeSnapshot>>,
    control: ControlHandle,
}

struct Inner {
    phase: Phase,
    login_wanted: bool,
    cancel: bool,
    live: Option<Live>,
}

pub struct SignInState {
    marker: PathBuf,
    inner: Mutex<Inner>,
    changed: Condvar,
    failures: Arc<AtomicU32>,
}

/// The tailnet as the API reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub state: &'static str,
    pub ip: Option<Ipv4Addr>,
    pub name: Option<String>,
    pub login_url: Option<String>,
    pub expired: bool,
    pub error: Option<String>,
}

impl View {
    pub fn is_up(&self) -> bool {
        self.state == "up"
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Login {
    Started,
    Already,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Logout {
    Done,
    NotUp,
    /// Tailscale didn't confirm it, so nothing changed.
    Failed,
}

impl SignInState {
    /// `dir` is the listener's own folder. `has_keys` says whether there is
    /// anything to sign in with: a node key, or an auth key in the config.
    pub fn new(dir: &Path, has_keys: bool) -> SignInState {
        let marker = dir.join(MARKER);
        let phase = match vita_fs::read(&marker) {
            Ok(text) => Phase::SignedOut { expired: text.starts_with(b"expired") },
            Err(_) if has_keys => Phase::Running,
            Err(_) => Phase::SignedOut { expired: false },
        };
        SignInState {
            marker,
            inner: Mutex::new(Inner { phase, login_wanted: false, cancel: false, live: None }),
            changed: Condvar::new(),
            failures: Arc::new(AtomicU32::new(0)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn mark(&self, expired: bool) {
        let text: &[u8] = if expired { b"expired" } else { b"signed-out" };
        if let Err(e) = vita_fs::write(&self.marker, text) {
            error!(error = %e, "signin.marker.write_failed");
        }
    }

    pub fn login(&self) -> Login {
        let mut g = self.lock();
        match g.phase {
            Phase::Running => return Login::Already,
            Phase::SigningIn => return Login::Started,
            Phase::SignedOut { .. } | Phase::Failed(_) => {}
        }
        g.phase = Phase::SigningIn;
        g.login_wanted = true;
        g.cancel = false;
        self.changed.notify_all();
        Login::Started
    }

    /// Drop a sign-in that waits for approval. Does nothing otherwise.
    pub fn cancel(&self) {
        let mut g = self.lock();
        if g.phase == Phase::SigningIn {
            g.phase = Phase::SignedOut { expired: false };
            g.login_wanted = false;
            g.cancel = true;
            self.mark(false);
        }
    }

    /// End the sign-in at Tailscale. Waits up to `timeout` for the answer.
    pub fn logout(&self, is_online: bool, timeout: Duration) -> Logout {
        if !self.view(is_online).is_up() {
            return Logout::NotUp;
        }
        let Some(live) = self.lock().live.clone() else { return Logout::NotUp };
        let result = Arc::new(LogoutResult::default());
        if live.control.send(ControlSignal::LogoutAndExit(Arc::clone(&result))).is_err() {
            return Logout::Failed;
        }
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            match result.get() {
                Some(true) => {
                    self.signed_out(false);
                    return Logout::Done;
                }
                Some(false) => return Logout::Failed,
                None => thread::sleep(Duration::from_millis(50)),
            }
        }
        // The answer can still come. `run` sees the sign-out then.
        Logout::Failed
    }

    fn signed_out(&self, expired: bool) {
        let mut g = self.lock();
        g.live = None;
        g.cancel = false;
        // A new sign-in was asked for while the old session was ending.
        if !g.login_wanted {
            g.phase = Phase::SignedOut { expired };
            self.mark(expired);
        }
    }

    fn signed_in(&self) {
        let mut g = self.lock();
        g.phase = Phase::Running;
        g.login_wanted = false;
        g.cancel = false;
        let _ = vita_fs::remove_file(&self.marker);
    }

    pub fn fail(&self, reason: String) {
        let mut g = self.lock();
        g.live = None;
        g.login_wanted = false;
        g.phase = Phase::Failed(reason);
    }

    /// Wait until there is something to do. True when the user asked to
    /// sign in, false for the saved keys.
    fn next_turn(&self) -> bool {
        let mut g = self.lock();
        loop {
            if g.login_wanted {
                g.login_wanted = false;
                return true;
            }
            if g.phase == Phase::Running {
                return false;
            }
            g = self.changed.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// `is_online` is whether the Vita has a Wi-Fi address.
    pub fn view(&self, is_online: bool) -> View {
        let g = self.lock();
        match &g.phase {
            Phase::SignedOut { expired } => View { state: "signed_out", expired: *expired, ..View::default() },
            Phase::Failed(reason) => View { state: "error", error: Some(reason.clone()), ..View::default() },
            Phase::SigningIn => View {
                state: "signing_in",
                login_url: g.live.as_ref().and_then(|l| l.snapshot.read().auth_url.clone()),
                ..View::default()
            },
            Phase::Running => {
                let (ip, lifecycle) = g.live.as_ref().map_or((None, OnlineState::Connecting), |l| {
                    let s = l.snapshot.read();
                    (s.our_addrs.first().map(|a| a.addr), s.lifecycle)
                });
                let is_unreachable = !is_online
                    || lifecycle == OnlineState::Offline
                    || self.failures.load(Ordering::Acquire) >= OFFLINE_AFTER;
                // Degraded is a slow link, not a lost one: forwards still work.
                let is_up = ip.is_some() && matches!(lifecycle, OnlineState::Online | OnlineState::Degraded);
                View {
                    state: if is_unreachable {
                        "offline"
                    } else if is_up {
                        "up"
                    } else {
                        "connecting"
                    },
                    ip,
                    name: ip.and(ts_control::netmap::self_name()).and_then(|n| magicdns_name(&n)),
                    ..View::default()
                }
            }
        }
    }

    /// Run the Tailscale runtime whenever the Vita is signed in. `setup`
    /// binds the listeners on each new runtime. Never returns.
    pub fn run<S>(&'static self, rc: Config, mut setup: impl FnMut(&Runtime) -> S) -> ! {
        let mut errors = 0u32;
        let mut is_key_refused = false;
        loop {
            let is_asked = self.next_turn();
            let mut config = rc.clone();
            if is_asked || is_key_refused {
                config.auth_key.clear();
            }
            let has_auth_key = !config.auth_key.trim().is_empty();
            let mut sign_in = SignIn {
                may_link: is_asked,
                on_start: Box::new(move |snapshot, control| self.lock().live = Some(Live { snapshot, control })),
                failures: Arc::clone(&self.failures),
            };
            let result = run_supervised_with(
                config,
                || self.lock().cancel,
                |rt| {
                    self.signed_in();
                    errors = 0;
                    setup(rt)
                },
                &mut sign_in,
            );
            match result {
                Ok(LoopExit::LoggedOut(_)) => {
                    info!("signin.logged_out");
                    self.signed_out(false);
                }
                Ok(_) | Err(RuntimeError::SignInCancelled) => {
                    info!("signin.cancelled");
                    self.signed_out(false);
                }
                Err(RuntimeError::NeedsSignIn) => {
                    info!("signin.needed");
                    self.signed_out(true);
                }
                Err(RuntimeError::Control(e)) if has_auth_key && is_refusal(&e) => {
                    warn!(error = %e, "signin.auth_key.refused; trying without it");
                    is_key_refused = true;
                }
                Err(RuntimeError::Control(e @ (ControlError::ServerKeyChanged | ControlError::UnpinnedHttpControl))) => {
                    error!(error = %e, "signin.failed");
                    self.fail(e.to_string());
                }
                Err(e) => {
                    errors += 1;
                    let wait = retry_delay(errors);
                    error!(error = %e, errors, retry_secs = wait.as_secs(), "signin.runtime.up_failed");
                    vita_log::flush();
                    if is_asked {
                        self.lock().login_wanted = true;
                    }
                    thread::sleep(wait);
                }
            }
        }
    }
}

/// Whether Tailscale turned the auth key down, as opposed to not answering.
fn is_refusal(e: &ControlError) -> bool {
    match e {
        ControlError::AuthRejected { .. } => true,
        ControlError::Transport(m) => m.starts_with("register: "),
        _ => false,
    }
}

/// Wait before bring-up attempt `failures + 1`: 5 s, doubling to 60 s.
fn retry_delay(failures: u32) -> Duration {
    Duration::from_secs((5u64 << failures.saturating_sub(1).min(4)).min(60))
}

/// Turns the `Name` control sends for our node into a MagicDNS name: drops
/// the trailing dot, and gives `None` for a bare host name.
fn magicdns_name(raw: &str) -> Option<String> {
    let name = raw.trim().trim_end_matches('.');
    (name.contains('.') && !name.starts_with('.')).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tailnet-signin-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_new_vita_stays_signed_out_until_asked() {
        let d = dir("new");
        let s = SignInState::new(&d, false);
        assert_eq!(s.view(true).state, "signed_out");
        assert_eq!(s.login(), Login::Started);
        assert_eq!(s.view(true).state, "signing_in");
        assert_eq!(s.view(true).login_url, None);
        assert_eq!(s.login(), Login::Started, "asking again keeps the same sign-in");
        assert!(s.next_turn(), "the runtime thread is told to ask for a link");
        s.signed_in();
        assert_eq!(s.login(), Login::Already);
        assert_eq!(s.view(true).state, "connecting");
        assert_eq!(s.view(false).state, "offline");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_cancelled_sign_in_stays_signed_out_after_a_restart() {
        let d = dir("cancel");
        let s = SignInState::new(&d, true);
        assert_eq!(s.view(true).state, "connecting", "saved keys are tried without asking");
        s.cancel();
        assert_eq!(s.view(true).state, "connecting", "nothing to cancel");
        s.signed_out(true);
        assert_eq!((s.view(true).state, s.view(true).expired), ("signed_out", true));
        assert!(SignInState::new(&d, true).view(true).expired);
        s.login();
        s.cancel();
        assert!(s.lock().cancel);
        assert_eq!((s.view(true).state, s.view(true).expired), ("signed_out", false));
        assert_eq!(SignInState::new(&d, true).view(true).state, "signed_out");
        // Asked again before the old attempt noticed the cancel.
        s.login();
        s.signed_out(false);
        assert_eq!(s.view(true).state, "signing_in");
        s.signed_in();
        assert_eq!(SignInState::new(&d, true).view(true).state, "connecting", "signing in clears the marker");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sign_out_needs_the_tailnet() {
        let d = dir("logout");
        let s = SignInState::new(&d, true);
        assert_eq!(s.logout(true, Duration::from_millis(1)), Logout::NotUp);
        assert_eq!(s.view(true).state, "connecting");
        s.fail("server Noise key changed".into());
        assert_eq!(s.view(true).state, "error");
        assert_eq!(s.login(), Login::Started, "an error can be retried by hand");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_tailscales_own_answer_counts_as_a_refused_key() {
        assert!(is_refusal(&ControlError::AuthRejected { auth_url: String::new() }));
        assert!(is_refusal(&ControlError::Transport("register: server Error=invalid key".into())));
        assert!(!is_refusal(&ControlError::Transport("h2 handshake: reset".into())));
        let text = ControlError::AuthRejected { auth_url: "https://login.example/a/secret".into() }.to_string();
        assert!(!text.contains("secret"), "the link never reaches the log");
    }

    #[test]
    fn magicdns_names_lose_the_trailing_dot_and_bare_names_are_none() {
        assert_eq!(magicdns_name("vita.example.ts.net.").as_deref(), Some("vita.example.ts.net"));
        assert_eq!(magicdns_name("vita.example.ts.net").as_deref(), Some("vita.example.ts.net"));
        for bare in ["vita", "vita.", "", "."] {
            assert_eq!(magicdns_name(bare), None);
        }
    }

    #[test]
    fn retry_delay_doubles_from_five_seconds_and_stops_at_a_minute() {
        let secs: Vec<u64> = (1..=6).map(|n| retry_delay(n).as_secs()).collect();
        assert_eq!(secs, [5, 10, 20, 40, 60, 60]);
        assert_eq!(retry_delay(u32::MAX).as_secs(), 60);
    }
}

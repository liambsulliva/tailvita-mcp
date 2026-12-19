//! Forwards that apps on the Vita add at run time through the local API
//! (`api.rs`), on top of the `[[forward]]` entries in config.toml.
//!
//! The registry outlives each runtime incarnation, so a forward stays until
//! the process ends or the app removes it. The accept thread of the current
//! session binds and drops the tailnet listeners; it notices a change by the
//! registry's generation number.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Most run-time forwards at once. Each holds `POOL` listening sockets of
/// 32 KiB in netstack.
pub const MAX_FORWARDS: usize = 2;
/// Listening sockets per run-time forward.
pub const POOL: usize = 1;
/// Concurrent control connections per run-time forward.
pub const MAX_CONNS: usize = 2;
/// The lowest port an app may ask for.
pub const MIN_PORT: u16 = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Waiting for the accept thread, or for the tailnet to come up.
    Pending,
    Listening,
    /// The tailnet listener could not be bound. The entry stays until it is
    /// removed or asked for again.
    Failed(String),
}

impl State {
    pub fn name(&self) -> &'static str {
        match self {
            State::Pending => "pending",
            State::Listening => "listening",
            State::Failed(_) => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub port: u16,
    /// The app that asked for it, if it said so.
    pub app: Option<String>,
    pub state: State,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AddError {
    PortTooLow,
    /// A config.toml forward, the API port or another port the listener uses.
    Reserved,
    Full,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Added {
    New,
    /// Already there and not failed: asking again changes nothing.
    Existing,
    /// Was failed: set back to pending for another bind.
    Retried,
}

struct Inner {
    generation: u64,
    entries: Vec<Entry>,
    /// Whether a session's accept thread is there to bind forwards.
    session: bool,
}

pub struct Registry {
    inner: Mutex<Inner>,
    settled: Condvar,
}

pub static REGISTRY: Registry = Registry::new();

impl Registry {
    pub const fn new() -> Self {
        Registry {
            inner: Mutex::new(Inner { generation: 0, entries: Vec::new(), session: false }),
            settled: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn add(&self, port: u16, reserved: &[u16], app: Option<&str>) -> Result<Added, AddError> {
        if port < MIN_PORT {
            return Err(AddError::PortTooLow);
        }
        if reserved.contains(&port) {
            return Err(AddError::Reserved);
        }
        let mut g = self.lock();
        if let Some(e) = g.entries.iter_mut().find(|e| e.port == port) {
            if app.is_some() {
                e.app = app.map(Into::into);
            }
            if !matches!(e.state, State::Failed(_)) {
                return Ok(Added::Existing);
            }
            e.state = State::Pending;
            g.generation += 1;
            return Ok(Added::Retried);
        }
        if g.entries.len() >= MAX_FORWARDS {
            return Err(AddError::Full);
        }
        g.entries.push(Entry { port, app: app.map(Into::into), state: State::Pending });
        g.generation += 1;
        Ok(Added::New)
    }

    pub fn remove(&self, port: u16) -> bool {
        self.retain(|e| e.port != port)
    }

    /// Remove every forward of `app`, which has closed.
    pub fn remove_app(&self, app: &str) -> bool {
        self.retain(|e| e.app.as_deref() != Some(app))
    }

    pub fn clear(&self) {
        self.retain(|_| false);
    }

    fn retain(&self, keep: impl Fn(&Entry) -> bool) -> bool {
        let mut g = self.lock();
        let before = g.entries.len();
        g.entries.retain(keep);
        let removed = g.entries.len() != before;
        if removed {
            g.generation += 1;
        }
        removed
    }

    /// Have the accept thread look at its listeners again.
    pub fn bump(&self) {
        self.lock().generation += 1;
    }

    pub fn has_session(&self) -> bool {
        self.lock().session
    }

    pub fn list(&self) -> Vec<Entry> {
        self.lock().entries.clone()
    }

    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    /// The generation and the entries in one read, for the accept thread.
    pub fn snapshot(&self) -> (u64, Vec<Entry>) {
        let g = self.lock();
        (g.generation, g.entries.clone())
    }

    /// Record the accept thread's result for `port`, if it is still wanted.
    pub fn set_state(&self, port: u16, state: State) {
        let mut g = self.lock();
        if let Some(e) = g.entries.iter_mut().find(|e| e.port == port) {
            e.state = state;
        }
        drop(g);
        self.settled.notify_all();
    }

    /// A session is up: its accept thread binds every forward again.
    pub fn session_started(&self) {
        self.reset(true);
    }

    /// The session is gone: every forward waits for the next one.
    pub fn session_ended(&self) {
        self.reset(false);
    }

    fn reset(&self, session: bool) {
        let mut g = self.lock();
        for e in g.entries.iter_mut() {
            e.state = State::Pending;
        }
        g.session = session;
        g.generation += 1;
        drop(g);
        self.settled.notify_all();
    }

    /// Wait up to `timeout` for `port` to leave `Pending`. Returns its state
    /// then, or `None` if it was removed meanwhile. With no session up
    /// nothing can bind it, so it returns `Pending` at once.
    pub fn wait_settled(&self, port: u16, timeout: Duration) -> Option<State> {
        let deadline = Instant::now() + timeout;
        let mut g = self.lock();
        loop {
            let state = g.entries.iter().find(|e| e.port == port)?.state.clone();
            let now = Instant::now();
            if state != State::Pending || !g.session || now >= deadline {
                return Some(state);
            }
            g = self.settled.wait_timeout(g, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_checks_the_port_and_the_limit() {
        let r = Registry::new();
        assert_eq!(r.add(21, &[], None), Err(AddError::PortTooLow));
        assert_eq!(r.add(1337, &[1337, 1338], None), Err(AddError::Reserved));
        assert_eq!(r.add(2121, &[], None), Ok(Added::New));
        assert_eq!(r.add(2121, &[], None), Ok(Added::Existing));
        assert_eq!(r.add(2122, &[], None), Ok(Added::New));
        assert_eq!(r.add(2123, &[], None), Err(AddError::Full));
        assert_eq!(r.list().iter().map(|e| e.port).collect::<Vec<_>>(), [2121, 2122]);
    }

    #[test]
    fn changes_bump_the_generation_and_state_updates_do_not() {
        let r = Registry::new();
        let g0 = r.generation();
        r.add(2121, &[], None).unwrap();
        let g1 = r.generation();
        assert!(g1 > g0);
        r.set_state(2121, State::Listening);
        assert_eq!(r.generation(), g1);
        r.add(2121, &[], None).unwrap();
        assert_eq!(r.generation(), g1, "asking again for a live forward changes nothing");
        assert!(r.remove(2121));
        assert!(r.generation() > g1);
        assert!(!r.remove(2121));
    }

    #[test]
    fn a_failed_forward_is_retried_when_asked_for_again() {
        let r = Registry::new();
        r.add(2121, &[], None).unwrap();
        r.set_state(2121, State::Failed("in use".into()));
        let g = r.generation();
        assert_eq!(r.add(2121, &[], None), Ok(Added::Retried));
        assert_eq!(r.list()[0].state, State::Pending);
        assert!(r.generation() > g);
    }

    #[test]
    fn wait_settled_returns_the_state_the_accept_thread_sets() {
        let r: &'static Registry = Box::leak(Box::new(Registry::new()));
        r.session_started();
        r.add(2121, &[], None).unwrap();
        assert_eq!(r.wait_settled(2121, Duration::ZERO), Some(State::Pending));
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            r.set_state(2121, State::Listening);
        });
        assert_eq!(r.wait_settled(2121, Duration::from_secs(5)), Some(State::Listening));
        t.join().unwrap();
        assert_eq!(r.wait_settled(9999, Duration::ZERO), None);
    }

    #[test]
    fn a_closed_apps_forwards_go_and_the_others_stay() {
        let r = Registry::new();
        r.add(2121, &[], None).unwrap();
        r.add(2122, &[], Some("VDST00001")).unwrap();
        assert!(!r.remove_app("VDST00002"));
        assert!(r.remove_app("VDST00001"));
        assert_eq!(r.list().iter().map(|e| e.port).collect::<Vec<_>>(), [2121]);
        // An app may name itself when it asks again.
        r.add(2121, &[], Some("VDST00001")).unwrap();
        r.add(2121, &[], None).unwrap();
        assert!(r.remove_app("VDST00001"));
    }

    #[test]
    fn a_new_session_sets_every_forward_back_to_pending() {
        let r = Registry::new();
        r.add(2121, &[], None).unwrap();
        r.set_state(2121, State::Listening);
        let g = r.generation();
        r.session_started();
        assert_eq!(r.list()[0].state, State::Pending);
        assert!(r.generation() > g);
    }

    #[test]
    fn with_no_session_up_a_forward_does_not_wait_for_a_bind() {
        let r = Registry::new();
        r.add(2121, &[], None).unwrap();
        let t = Instant::now();
        assert_eq!(r.wait_settled(2121, Duration::from_secs(5)), Some(State::Pending));
        assert!(t.elapsed() < Duration::from_secs(1));
        r.session_started();
        r.session_ended();
        let t = Instant::now();
        assert_eq!(r.wait_settled(2121, Duration::from_secs(5)), Some(State::Pending));
        assert!(t.elapsed() < Duration::from_secs(1));
    }
}

//! Tailvita MCP's service for the PS Vita.
//!
//! Runs the tailscale-vita runtime with the node identity the demo
//! (TVIT00010) uses too, then forwards tailnet TCP connections to services on
//! the Vita's loopback: VitaCompanion's FTP (1337) and command port (1338)
//! while sharing is on, and ports that apps add through the local API
//! (`api.rs`). There is no UI; progress goes to
//! `ux0:data/tailnet-listener/listener.log`.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use netstack::TcpListener;
use tailscale_vita::Runtime;
use vita_log::{error, info, warn, LogConfig, LogError};

mod api;
mod bridge;
#[cfg(feature = "daemon")]
mod capture;
mod config;
mod forwards;
mod ftp;
mod http;
mod hub;
mod install;
mod page;
mod safe_file;
mod signin;
mod sys;
mod tai;

use bridge::{Shared, Slot, Stop};
use config::{Forward, ForwardKind, ListenerConfig};
use forwards::REGISTRY;
use hub::{Hub, Places};
use signin::SignInState;

#[cfg(target_os = "vita")]
const LOG_PATH: &str = "ux0:data/tailnet-listener/listener.log";
#[cfg(not(target_os = "vita"))]
const LOG_PATH: &str = "listener.log";

/// Same as the upstream demo's runtime and accept threads.
const RUNTIME_STACK: usize = 256 * 1024;
const ACCEPT_STACK: usize = 64 * 1024;
/// Per-listener accept wait inside the shared accept loop.
const ACCEPT_SLICE: Duration = Duration::from_millis(100);
const SESSION_DRAIN: Duration = Duration::from_secs(5);
/// How long the accept thread may spend telling an extra FTP client to go away.
const OVER_CAP_WRITE: Duration = Duration::from_secs(2);
const STATUS_EVERY: Duration = Duration::from_secs(60);
/// Loopback port held for the life of the process, so the app and the
/// background service never run two runtimes with one node key.
const INSTANCE_LOCK_PORT: u16 = 41338;

/// The background service's whole newlib heap. crt0 takes it before `main`,
/// and it must fit in the service SELF's budget (daemon/build.sh, MEMSIZE)
/// next to the image and the thread stacks. Measured use peaks near 1.1 MiB
/// (arena 1.2 MiB); `listener.status` logs both every minute.
/// The app build keeps newlib's default.
#[cfg(all(target_os = "vita", feature = "daemon"))]
#[no_mangle]
#[used]
pub static _newlib_heap_size_user: u32 = 2 * 1024 * 1024;

/// The launcher writes this file to stop the background service (hold L
/// while opening the bubble). The app build ignores it.
#[cfg(feature = "daemon")]
const STOP_PATH: &str = "ux0:data/tailnet-listener/stop";

const MODE: &str = if cfg!(feature = "daemon") { "daemon" } else { "app" };

/// The longest the accept thread may go without finishing a pass over its
/// listeners. A pass is at most `ACCEPT_SLICE` per listener plus one bounded
/// write, so this is far outside normal running.
const ACCEPT_STALL_LIMIT: Duration = Duration::from_secs(30);
/// How long the main loop may be silent before `sys::stall` ends the
/// service. A pass is one second plus a file check.
#[cfg(all(target_os = "vita", feature = "daemon"))]
const MAIN_STALL_SECS: u32 = 45;
/// How often the main loop checks whether the apps that use the service
/// still run.
#[cfg(feature = "daemon")]
const APP_CHECK_PASSES: u32 = 5;
/// Main-loop passes (one a second) after which an open of the launcher counts
/// as having worked.
const OPEN_CONFIRM_PASSES: u32 = 60;

/// Whether the accept thread is making progress. The thread ticks it on
/// every pass; the main loop reads it once a second.
///
/// On 2026-11-24 the service kept answering pings while every tailnet port
/// refused connections, each after taking exactly one more: the listening
/// sockets were there but nothing was accepting from them, and with the
/// command port gone there was no way to restart the service remotely.
struct Beat {
    active: AtomicBool,
    last_ms: AtomicU64,
}

impl Beat {
    const fn new() -> Self {
        Beat { active: AtomicBool::new(false), last_ms: AtomicU64::new(0) }
    }

    /// A session's listeners are bound: expect ticks from now on.
    fn start(&self, now_ms: u64) {
        self.last_ms.store(now_ms, Ordering::Release);
        self.active.store(true, Ordering::Release);
    }

    fn tick(&self, now_ms: u64) {
        self.last_ms.store(now_ms, Ordering::Release);
    }

    /// The session is gone (the runtime is restarting): no ticks expected.
    fn stop(&self) {
        self.active.store(false, Ordering::Release);
    }

    /// How long the accept thread has been silent, if that is `limit` or more.
    fn stalled(&self, now_ms: u64, limit: Duration) -> Option<Duration> {
        if !self.active.load(Ordering::Acquire) {
            return None;
        }
        let quiet = Duration::from_millis(now_ms.saturating_sub(self.last_ms.load(Ordering::Acquire)));
        (quiet >= limit).then_some(quiet)
    }
}

static ACCEPT_BEAT: Beat = Beat::new();

/// Milliseconds since the first call (made at start-up).
fn uptime_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

const LOG_ROTATE_BYTES: u64 = 1024 * 1024;
const LOG_KEEP_FILES: u8 = 2;

/// vita-log rotates on the bytes written in the current run, so a log that
/// many short runs have filled never rotates. Rotate it here, before the
/// writer opens it, the way vita-log does: `log.0` is the newest old file.
fn rotate_log_at_start(log: &std::path::Path, limit: u64, keep: u8) {
    let (Some(name), Some(dir)) = (log.file_name().and_then(|n| n.to_str()), log.parent()) else {
        return;
    };
    let dir = if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir };
    let size = match vita_fs::read_dir(dir) {
        Ok(entries) => entries.iter().find(|e| !e.is_dir && e.name == name).map_or(0, |e| e.size),
        Err(_) => return,
    };
    if size < limit {
        return;
    }
    let numbered = |i: u8| dir.join(format!("{name}.{i}"));
    for i in (1..=keep).rev() {
        let _ = vita_fs::remove_file(&numbered(i));
        let _ = vita_fs::rename(&numbered(i - 1), &numbered(i));
    }
    let _ = vita_fs::remove_file(&numbered(0));
    let _ = vita_fs::rename(log, &numbered(0));
}

/// A panic ends only its own thread and its message goes to a stderr nobody
/// reads, so a thread could vanish without a trace. Put it in the log.
fn log_panics() {
    std::panic::set_hook(Box::new(|info| {
        let thread = thread::current();
        error!(thread = thread.name().unwrap_or("?"), %info, "listener.panic");
        vita_log::flush();
    }));
}

fn main() {
    sys::trace::note(b"service: main entered\n");
    let _ = vita_fs::create_dir_all(std::path::Path::new(config::CONFIG_DIR));
    // Read the config before starting the logger so `log_level` applies to
    // every line; errors are logged once the logger is up.
    let loaded = ListenerConfig::load_or_init();
    let filter = match &loaded {
        Ok((c, _)) => c.log_level.clone(),
        Err(_) => "info".into(),
    };
    rotate_log_at_start(std::path::Path::new(LOG_PATH), LOG_ROTATE_BYTES, LOG_KEEP_FILES);
    match vita_log::init_with_config(LogConfig {
        path: LOG_PATH.into(),
        filter,
        rotate_bytes: LOG_ROTATE_BYTES,
        keep_files: LOG_KEEP_FILES,
        ..LogConfig::default()
    }) {
        Ok(()) | Err(LogError::AlreadyInitialized) => {}
        Err(e) => {
            eprintln!("vita-log init failed: {e}");
            return;
        }
    }
    sys::trace::note(b"service: config read, log writer started\n");
    uptime_ms();
    log_panics();
    info!(build = env!("BUILD_TIMESTAMP"), version = env!("CARGO_PKG_VERSION"), mode = MODE, "listener.startup");
    // On the card at once: a service that dies early should still leave a trace.
    vita_log::flush();
    run(loaded);
    vita_log::flush();
    thread::sleep(Duration::from_secs(1));
}

fn run(loaded: Result<(ListenerConfig, bool), config::LoadError>) {
    let (lcfg, created) = match loaded {
        Ok(v) => v,
        Err(e) => {
            error!(error = %e, "listener.config.invalid");
            return;
        }
    };
    if created {
        info!(path = config::CONFIG_PATH, "listener.config.template_written");
    }
    let _instance_lock = match std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, INSTANCE_LOCK_PORT)) {
        Ok(l) => l,
        Err(e) => {
            error!(error = %e, port = INSTANCE_LOCK_PORT, "listener.already_running; close the other listener first");
            return;
        }
    };
    let loaded = lcfg.runtime_config();
    let has_auth_key = loaded.as_ref().is_ok_and(|rc| !rc.auth_key.trim().is_empty());
    // The demo's key file. Without it and without an auth key this Vita has
    // never been signed in, and Tailscale isn't contacted.
    let state_dir = std::path::PathBuf::from(&lcfg.state_dir);
    let _ = vita_fs::create_dir_all(&state_dir);
    let has_node_key = vita_fs::read(&state_dir.join("node.priv")).is_ok();
    let dir = std::path::Path::new(config::CONFIG_DIR);
    let signin: &'static SignInState = Box::leak(Box::new(SignInState::new(dir, has_auth_key || has_node_key)));
    // The app build has no screen with the switch, so there it starts on.
    let is_shared_before = lcfg.forwards_companion() || cfg!(not(feature = "daemon"));
    let has_own_forwards = !lcfg.own_forwards().is_empty();
    let hub: &'static Hub = Box::leak(Box::new(Hub::new(Places::default(), is_shared_before, has_own_forwards)));
    let rc = match loaded {
        Ok(rc) => Some(rc),
        Err(e) => {
            error!(error = %e, "listener.runtime_config.unavailable");
            signin.fail("the Tailscale config can't be read".into());
            None
        }
    };
    if let Some(rc) = &rc {
        info!(
            control_url = %rc.control_url,
            hostname = %rc.hostname,
            state_dir = %rc.state_dir,
            has_auth_key,
            has_node_key,
            shared = hub.is_shared(),
            "listener.config.loaded"
        );
    }
    for f in &lcfg.forwards {
        info!(port = f.port, target = f.target_port(), kind = ?f.kind, max_conns = f.max_conns, "listener.forward");
    }

    sys::trace::note(b"service: single-instance lock held; checking the capture helper\n");
    #[cfg(feature = "daemon")]
    let lcfg = with_capture(lcfg);
    let mut reserved: Vec<u16> = lcfg.forwards.iter().map(|f| f.port).collect();
    reserved.extend([hub::FTP_PORT, hub::COMMAND_PORT, 1339, api::API_PORT, INSTANCE_LOCK_PORT]);
    api::start(reserved, &REGISTRY, hub, signin);
    if hub.resume_setup(uptime_ms()) {
        page::start(hub, signin);
    }
    sys::trace::note(b"service: capture helper checked; starting the tailnet runtime\n");
    let lcfg = Arc::new(lcfg);
    let runtime = {
        let lcfg = Arc::clone(&lcfg);
        thread::Builder::new()
            .name("ts-runtime".into())
            .stack_size(RUNTIME_STACK)
            .spawn(move || match rc {
                Some(rc) => signin.run(rc, |rt| Session::start(rt, &lcfg, hub)),
                None => loop {
                    thread::park();
                },
            })
    };
    let runtime = match runtime {
        Ok(h) => h,
        Err(e) => {
            error!(error = %e, "listener.runtime.spawn_failed");
            return;
        }
    };

    let mut last_status = Instant::now() - STATUS_EVERY;
    // Sampled every second so short spikes between status lines still count.
    let mut heap_peak = sys::HeapPeak::default();
    // The app has no watchdog to restart it, so there a stall is only logged.
    #[cfg(not(feature = "daemon"))]
    let mut stall_logged = false;
    #[cfg(all(target_os = "vita", feature = "daemon"))]
    {
        let started = sys::stall::start(MAIN_STALL_SECS);
        info!(started, limit_secs = MAIN_STALL_SECS, "listener.stall_monitor");
    }
    sys::trace::note(b"service: main loop running\n");
    let mut passes = 0u32;
    while !runtime.is_finished() {
        #[cfg(all(target_os = "vita", feature = "daemon"))]
        sys::stall::tick();
        // The launcher counts opens until the service has stayed up this long.
        passes = passes.wrapping_add(1);
        if passes >= OPEN_CONFIRM_PASSES && passes % 10 == 0 {
            sys::trace::confirm_open();
        }
        let stalled = ACCEPT_BEAT.stalled(uptime_ms(), ACCEPT_STALL_LIMIT);
        // Nothing can reach the service now, so ending it is the only
        // remote way out: the SceShell watchdog starts a fresh one.
        #[cfg(feature = "daemon")]
        if let Some(quiet) = stalled {
            error!(quiet_secs = quiet.as_secs(), "listener.accept.stalled: no tailnet connection can be accepted; exiting");
            vita_log::flush();
            thread::sleep(Duration::from_millis(300));
            sys::exit_process(1);
        }
        #[cfg(not(feature = "daemon"))]
        match stalled {
            Some(quiet) if !stall_logged => {
                stall_logged = true;
                error!(quiet_secs = quiet.as_secs(), "listener.accept.stalled: no tailnet connection can be accepted");
                vita_log::flush();
            }
            Some(_) => {}
            None => stall_logged = false,
        }
        if lcfg.keep_awake {
            sys::power_tick();
        }
        #[cfg(feature = "daemon")]
        if passes % APP_CHECK_PASSES == 0 {
            drop_closed_apps(hub);
        }
        // VitaCompanion can come up while only the page asks for it.
        if hub.is_shared() || hub.is_page_wanted(uptime_ms()) {
            hub.probe(uptime_ms());
        }
        #[cfg(feature = "daemon")]
        {
            let ftp: Vec<_> = REGISTRY.list().into_iter().map(|e| e.app).collect();
            if hub.should_exit(!hub.users(&ftp).is_empty(), uptime_ms()) {
                info!("listener.exit: nothing uses the service, or it was told to stop");
                end_on_purpose();
            }
        }
        let heap = sys::heap_use();
        heap_peak.sample(heap);
        if last_status.elapsed() >= STATUS_EVERY {
            last_status = Instant::now();
            let m = sys::free_memory();
            info!(
                conns = bridge::ACTIVE_CONNS.load(Ordering::Acquire),
                data_conns = bridge::ACTIVE_DATA.load(Ordering::Acquire),
                heap_used_kb = heap.used_kb,
                heap_arena_kb = heap.arena_kb,
                heap_peak_used_kb = heap_peak.used_kb,
                heap_peak_arena_kb = heap_peak.arena_kb,
                free_user_kb = m.user_kb,
                free_cdram_kb = m.cdram_kb,
                free_phycont_kb = m.phycont_kb,
                "listener.status"
            );
        }
        #[cfg(feature = "daemon")]
        if vita_fs::read(std::path::Path::new(STOP_PATH)).is_ok() {
            // The runtime thread never returns by itself; leave it to the OS.
            info!(path = STOP_PATH, "listener.stop_requested");
            end_on_purpose();
        }
        thread::sleep(Duration::from_secs(1));
    }
    let _ = runtime.join();
    info!("listener.done");
}

/// End the service in a way that the watchdog and the start guard don't take
/// for a crash.
#[cfg(feature = "daemon")]
fn end_on_purpose() -> ! {
    hub::clear_run_files(std::path::Path::new(config::CONFIG_DIR));
    let _ = vita_fs::remove_file(std::path::Path::new(api::TOKEN_PATH));
    vita_log::flush();
    // Long enough for the answer to POST /stop to leave.
    thread::sleep(Duration::from_millis(300));
    sys::exit_process(0);
}

/// Forget apps that were closed without a goodbye, and their forwards.
#[cfg(feature = "daemon")]
fn drop_closed_apps(hub: &Hub) {
    for app in hub.apps() {
        if !sys::is_app_running(&app) {
            info!(app, "listener.app.closed");
            hub.remove_app(&app);
        }
    }
    for app in REGISTRY.list().into_iter().filter_map(|e| e.app) {
        if !sys::is_app_running(&app) && REGISTRY.remove_app(&app) {
            info!(app, "listener.forward.app_closed");
        }
    }
}

/// Start the screenshot port and, if it is up, forward the same tailnet
/// port to it (it listens on the LAN and loopback by itself).
#[cfg(feature = "daemon")]
fn with_capture(mut lcfg: ListenerConfig) -> ListenerConfig {
    let port = lcfg.capture_port;
    if port != 0 && capture::start(port) && !lcfg.forwards.iter().any(|f| f.port == port) {
        lcfg.forwards.push(config::Forward {
            port,
            target: None,
            kind: ForwardKind::Tcp,
            max_conns: 1,
            listen_pool: None,
        });
    }
    lcfg
}

/// Who asked for a tailnet port.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    Config,
    /// The VitaCompanion switch.
    Companion,
    /// An app, through the local API.
    App,
}

struct PortListener {
    listener: TcpListener,
    port: u16,
    target: u16,
    is_ftp: bool,
    max_conns: usize,
    active: Arc<AtomicUsize>,
    owner: Owner,
    /// Closes the connections of this port.
    stop: Stop,
}

impl PortListener {
    fn new(listener: TcpListener, f: &Forward, owner: Owner, session: &Stop) -> PortListener {
        PortListener {
            listener,
            port: f.port,
            target: f.target_port(),
            is_ftp: f.kind == ForwardKind::Ftp,
            max_conns: f.max_conns,
            active: Arc::new(AtomicUsize::new(0)),
            owner,
            stop: session.for_port(),
        }
    }
}

/// Listeners and connections bound to one runtime incarnation.
/// `run_supervised` drops it before tearing that runtime down.
struct Session {
    shared: Arc<Shared>,
    accept: Option<thread::JoinHandle<()>>,
    hub: &'static Hub,
}

impl Session {
    fn start(rt: &Runtime, cfg: &ListenerConfig, hub: &'static Hub) -> Session {
        let snapshot = rt.snapshot();
        let tailnet_ip: bridge::IpSource = Arc::new(move || -> Option<Ipv4Addr> {
            snapshot.read().our_addrs.first().map(|a| a.addr)
        });
        let shared = Arc::new(Shared {
            stack: rt.netstack().handle(),
            stop: Stop::default(),
            tailnet_ip,
            idle: Duration::from_secs(cfg.idle_timeout_secs),
            data_idle: Duration::from_secs(cfg.data_idle_timeout_secs),
            data_slots: Arc::new(AtomicUsize::new(0)),
            max_data: cfg.max_data_conns,
            live: Arc::new(AtomicUsize::new(0)),
        });

        let mut listeners = Vec::new();
        for f in &cfg.own_forwards() {
            let pool = f.listen_pool();
            match TcpListener::bind(rt.netstack(), f.port, pool) {
                Ok(listener) => {
                    info!(port = f.port, pool, "listener.listen");
                    listeners.push(PortListener::new(listener, f, Owner::Config, &shared.stop));
                }
                Err(e) => warn!(port = f.port, error = %e, "listener.bind_failed"),
            }
        }

        // VitaCompanion's ports and forwards added through the API bind on
        // the accept thread, so it always runs.
        REGISTRY.session_started();
        let accept = {
            let sh = Arc::clone(&shared);
            let companion = cfg.companion_forwards();
            match thread::Builder::new()
                .name("accept".into())
                .stack_size(ACCEPT_STACK)
                .spawn(move || accept_loop(sh, listeners, companion, hub))
            {
                Ok(h) => Some(h),
                Err(e) => {
                    error!(error = %e, "listener.accept.spawn_failed");
                    None
                }
            }
        };
        if let Some(ip) = (shared.tailnet_ip)() {
            info!(%ip, "listener.tailnet_ip");
        }
        // Started even when the thread could not be spawned: listeners with
        // nothing accepting from them are exactly the stall to catch.
        ACCEPT_BEAT.start(uptime_ms());
        sys::trace::note(b"service: on the tailnet\n");
        Session { shared, accept, hub }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.stop.end_session();
        // The beat stays on while joining, so a thread that never comes back
        // is still caught.
        if let Some(h) = self.accept.take() {
            let _ = h.join();
        }
        ACCEPT_BEAT.stop();
        REGISTRY.session_ended();
        self.hub.set_bound(Vec::new());
        let deadline = Instant::now() + SESSION_DRAIN;
        while self.shared.live.load(Ordering::Acquire) > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        let left = self.shared.live.load(Ordering::Acquire);
        if left > 0 {
            warn!(left, "listener.session.drain_timeout");
        }
        info!("listener.session.stopped");
    }
}

/// Open and close VitaCompanion's ports after its switch. Runs on the accept
/// thread, which owns the listeners.
fn sync_companion(sh: &Shared, listeners: &mut Vec<PortListener>, companion: &[Forward], hub: &Hub) {
    if !hub.is_shared() {
        listeners.retain(|l| {
            if l.owner != Owner::Companion {
                return true;
            }
            l.stop.close_port();
            info!(port = l.port, "listener.companion.closed");
            false
        });
        return;
    }
    let mut bound = Vec::new();
    for f in companion {
        let is_open = listeners.iter().any(|l| l.port == f.port)
            || match TcpListener::bind_handle(&sh.stack, f.port, f.listen_pool()) {
                Ok(listener) => {
                    info!(port = f.port, "listener.companion.open");
                    listeners.push(PortListener::new(listener, f, Owner::Companion, &sh.stop));
                    true
                }
                Err(e) => {
                    warn!(port = f.port, error = %e, "listener.companion.bind_failed");
                    false
                }
            };
        bound.push((f.port, is_open));
    }
    hub.set_bound(bound);
}

/// Bind the API's forwards that have no listener yet and drop the ones the
/// API removed. Runs on the accept thread, which owns the listeners.
fn sync_added(sh: &Shared, listeners: &mut Vec<PortListener>) {
    let (_, wanted) = REGISTRY.snapshot();
    listeners.retain(|l| {
        let keep = l.owner != Owner::App || wanted.iter().any(|e| e.port == l.port);
        if !keep {
            info!(port = l.port, "listener.forward.removed");
        }
        keep
    });
    for e in wanted {
        if listeners.iter().any(|l| l.port == e.port) {
            if e.state != forwards::State::Listening {
                REGISTRY.set_state(e.port, forwards::State::Listening);
            }
            continue;
        }
        if matches!(e.state, forwards::State::Failed(_)) {
            continue;
        }
        match TcpListener::bind_handle(&sh.stack, e.port, forwards::POOL) {
            Ok(listener) => {
                info!(port = e.port, "listener.forward.added");
                let f = Forward {
                    port: e.port,
                    target: None,
                    kind: ForwardKind::Ftp,
                    max_conns: forwards::MAX_CONNS,
                    listen_pool: None,
                };
                listeners.push(PortListener::new(listener, &f, Owner::App, &sh.stop));
                REGISTRY.set_state(e.port, forwards::State::Listening);
            }
            Err(err) => {
                warn!(port = e.port, error = %err, "listener.forward.bind_failed");
                REGISTRY.set_state(e.port, forwards::State::Failed(err.to_string()));
            }
        }
    }
}

fn accept_loop(sh: Arc<Shared>, mut listeners: Vec<PortListener>, companion: Vec<Forward>, hub: &Hub) {
    let mut accepted = 0u32;
    let mut seen = None;
    let mut next = 0usize;
    while !sh.stop.is_set() {
        // Checked before every listener, not once a pass, so a forward the
        // API adds binds within one accept slice.
        let generation = REGISTRY.generation();
        if seen != Some(generation) {
            seen = Some(generation);
            sync_companion(&sh, &mut listeners, &companion, hub);
            sync_added(&sh, &mut listeners);
        }
        if listeners.is_empty() {
            ACCEPT_BEAT.tick(uptime_ms());
            thread::sleep(ACCEPT_SLICE);
            continue;
        }
        if next >= listeners.len() {
            next = 0;
        }
        let l = &listeners[next];
        next += 1;
        {
            ACCEPT_BEAT.tick(uptime_ms());
            match l.listener.accept_timeout(ACCEPT_SLICE) {
                Ok((mut stream, peer)) => {
                    accepted += 1;
                    match Slot::try_acquire(&l.active, l.max_conns) {
                        Some(slot) => {
                            info!(%peer, port = l.port, count = accepted, "listener.accept");
                            let sh = Arc::new(Shared { stop: l.stop.clone(), ..(*sh).clone() });
                            bridge::spawn_conn(sh, stream, peer, l.port, l.target, l.is_ftp, slot);
                        }
                        None => {
                            warn!(%peer, port = l.port, max = l.max_conns, "listener.accept.over_cap");
                            if l.is_ftp {
                                use std::io::Write;
                                // Bounded: this runs on the accept thread.
                                let _ = stream.set_write_timeout(Some(OVER_CAP_WRITE));
                                let _ = stream.write_all(ftp::REPLY_TOO_MANY);
                            }
                        }
                    }
                }
                Err(e)
                    if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {}
                Err(e) => {
                    warn!(port = l.port, error = %e, "listener.accept.error");
                    thread::sleep(Duration::from_millis(500));
                }
            }
        }
    }
    info!(accepted, "listener.accept.done");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beat_is_stalled_only_while_a_session_runs_and_stays_silent() {
        let limit = Duration::from_secs(30);
        let beat = Beat::new();
        assert_eq!(beat.stalled(1_000_000, limit), None, "no session yet");
        beat.start(5_000);
        assert_eq!(beat.stalled(34_999, limit), None);
        assert_eq!(beat.stalled(35_000, limit), Some(limit));
        beat.tick(35_000);
        assert_eq!(beat.stalled(64_999, limit), None);
        assert_eq!(beat.stalled(70_000, limit), Some(Duration::from_secs(35)));
        beat.stop();
        assert_eq!(beat.stalled(900_000, limit), None, "the runtime is restarting");
        beat.start(900_000);
        assert_eq!(beat.stalled(929_999, limit), None);
    }

    #[test]
    fn a_log_at_the_limit_is_rotated_before_the_run_and_a_smaller_one_is_left() {
        let dir = std::env::temp_dir().join(format!("tailnet-rotate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("listener.log");
        let read = |name: &str| std::fs::read(dir.join(name)).ok();

        std::fs::write(&log, b"small").unwrap();
        rotate_log_at_start(&log, 10, 2);
        assert_eq!(read("listener.log").as_deref(), Some(&b"small"[..]), "under the limit: untouched");
        assert_eq!(read("listener.log.0"), None);

        for run in [&b"first run.."[..], b"second run.", b"third run..", b"fourth run."] {
            std::fs::write(&log, run).unwrap();
            rotate_log_at_start(&log, 10, 2);
            assert_eq!(read("listener.log"), None, "the writer starts a new file");
        }
        assert_eq!(read("listener.log.0").as_deref(), Some(&b"fourth run."[..]));
        assert_eq!(read("listener.log.1").as_deref(), Some(&b"third run.."[..]));
        assert_eq!(read("listener.log.2").as_deref(), Some(&b"second run."[..]));
        assert_eq!(read("listener.log.3"), None, "the oldest is dropped");

        // No log yet (first run ever), and a path with no folder part.
        rotate_log_at_start(&dir.join("missing.log"), 10, 2);
        rotate_log_at_start(std::path::Path::new("no-such-listener.log"), 10, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

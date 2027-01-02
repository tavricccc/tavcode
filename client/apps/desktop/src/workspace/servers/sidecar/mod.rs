//! Process-wide local tavcode daemon manager backed by `tavcode_client_core::daemon`.
//!
//! Starts `tavcode-daemon` detached when the local loopback daemon is not yet running, shares a
//! single in-flight startup across all callers/windows, and optionally stops it on disable/quit.

#![deny(unsafe_code)]

pub mod host;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::Duration;

use opencode_kit::client::Server;

use host::SidecarHost;

/// Per-window slot payload kept for host compatibility.
#[derive(Default)]
pub struct WindowNotice;

/// Per-window kernel state slot registered by the host.
pub(crate) static VERSION_NOTICE: opencode_kernel::Slot<RefCell<WindowNotice>> =
    opencode_kernel::Slot::new();

const DAEMON_START_TIMEOUT: Duration = Duration::from_secs(15);

type WaiterReply = Result<(Server, (u64, u64)), String>;

struct Inner {
    published: Option<Server>,
    published_version: u64,
    starting: bool,
    active: bool,
    waiters: Vec<mpsc::Sender<WaiterReply>>,
}

struct Manager {
    inner: Mutex<Inner>,
    published_version: AtomicU64,
    starting: AtomicBool,
    disposed: AtomicBool,
}

static MANAGER: OnceLock<Manager> = OnceLock::new();
static WAKERS: Mutex<Vec<rune::Waker>> = Mutex::new(Vec::new());

fn manager() -> &'static Manager {
    MANAGER.get_or_init(|| Manager {
        inner: Mutex::new(Inner {
            published: None,
            published_version: 0,
            starting: false,
            active: true,
            waiters: Vec::new(),
        }),
        published_version: AtomicU64::new(0),
        starting: AtomicBool::new(false),
        disposed: AtomicBool::new(false),
    })
}

fn wake_all() {
    let list = WAKERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    for w in list {
        w();
    }
}

/// Whether this process manages the local tavcode daemon.
pub fn managed() -> bool {
    host::managed_allowed() && !host::local_server_disabled()
}

/// Starts (or ensures running) the local tavcode daemon off the UI thread.
pub fn start() {
    if !managed() {
        return;
    }
    let m = manager();
    let should_spawn = {
        let mut inner = m.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if m.disposed.load(Ordering::Acquire) {
            return;
        }
        inner.active = true;
        if inner.starting || inner.published.is_some() {
            false
        } else {
            inner.starting = true;
            m.starting.store(true, Ordering::Release);
            true
        }
    };
    if should_spawn {
        spawn_ensure();
    }
}

/// Stops the local tavcode daemon off the UI thread and cancels any pending waiters.
pub fn disable() {
    if let Some(m) = MANAGER.get() {
        let waiters = {
            let mut inner = m.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.active = false;
            inner.starting = false;
            m.starting.store(false, Ordering::Release);
            inner.published = None;
            let next_ver = inner.published_version.wrapping_add(1);
            inner.published_version = next_ver;
            m.published_version.store(next_ver, Ordering::Release);
            std::mem::take(&mut inner.waiters)
        };
        for tx in waiters {
            let _ = tx.send(Err("Local server is disabled".to_owned()));
        }
        wake_all();
    }
    let _ = std::thread::Builder::new().name("tavcode-daemon-stop".into()).spawn(|| {
        if !host::local_server_disabled() {
            return;
        }
        if let Err(err) = opencode_kit::tavcode::stop_local_daemon(false) {
            eprintln!("tavcode-desktop: failed to stop local daemon: {err}");
        }
    });
}

/// Waits for (or starts) the local tavcode daemon.
pub fn connection() -> Result<Server, String> {
    request(false).map(|(server, _)| server)
}

/// Reconnects to (or starts) the local tavcode daemon.
pub fn reconnect() -> Result<Server, String> {
    request(true).map(|(server, _)| server)
}

/// Reconnects to (or starts) the local tavcode daemon and returns `(published_version, 0)`.
pub fn reconnect_with_tokens() -> Result<(Server, (u64, u64)), String> {
    request(true)
}

fn request(force: bool) -> WaiterReply {
    if !managed() {
        return Err("Local server is disabled".to_owned());
    }
    let m = manager();
    let (tx, rx) = mpsc::channel();
    let should_spawn = {
        let mut inner = m.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if m.disposed.load(Ordering::Acquire) || !inner.active {
            return Err("Local server is disabled".to_owned());
        }
        if !force
            && let Some(server) = inner.published.clone()
        {
            return Ok((server, (inner.published_version, 0)));
        }
        inner.waiters.push(tx);
        if inner.starting {
            false
        } else {
            inner.starting = true;
            m.starting.store(true, Ordering::Release);
            true
        }
    };
    if should_spawn {
        spawn_ensure();
    }
    rx.recv().unwrap_or_else(|_| Err("Local daemon startup cancelled".to_owned()))
}

fn spawn_ensure() {
    let spawned = std::thread::Builder::new().name("tavcode-daemon-start".into()).spawn(|| {
        let result = opencode_kit::tavcode::ensure_local_daemon(DAEMON_START_TIMEOUT);
        let m = manager();
        let (waiters, reply) = {
            let mut inner = m.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.starting = false;
            m.starting.store(false, Ordering::Release);
            let waiters = std::mem::take(&mut inner.waiters);
            if !inner.active || m.disposed.load(Ordering::Acquire) {
                (waiters, Err("Local server is disabled".to_owned()))
            } else {
                match result {
                    Ok((server, _pid, _version)) => {
                        let changed = inner
                            .published
                            .as_ref()
                            .is_none_or(|p| p.base != server.base || p.auth_header() != server.auth_header());
                        if changed {
                            let next = inner.published_version.wrapping_add(1);
                            inner.published_version = next;
                            m.published_version.store(next, Ordering::Release);
                        }
                        inner.published = Some(server.clone());
                        let ver = inner.published_version;
                        (waiters, Ok((server, (ver, 0))))
                    }
                    Err(err) => (waiters, Err(err)),
                }
            }
        };
        for tx in waiters {
            let _ = tx.send(reply.clone());
        }
        wake_all();
    });
    if let Err(err) = spawned {
        let m = manager();
        let waiters = {
            let mut inner = m.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.starting = false;
            m.starting.store(false, Ordering::Release);
            std::mem::take(&mut inner.waiters)
        };
        let msg = format!("Failed to spawn local daemon starter thread: {err}");
        for tx in waiters {
            let _ = tx.send(Err(msg.clone()));
        }
    }
}

/// Whether a local daemon startup attempt is currently in flight.
pub(crate) fn is_starting() -> bool {
    MANAGER.get().is_some_and(|m| m.starting.load(Ordering::Acquire))
}

/// Latest published local daemon endpoint, if any (non-blocking).
pub fn current() -> Option<Server> {
    let m = MANAGER.get()?;
    m.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).published.clone()
}

/// Monotonic version bumped whenever the active local daemon endpoint changes.
pub fn published_version() -> u64 {
    MANAGER.get().map_or(0, |m| m.published_version.load(Ordering::Acquire))
}

/// Captures `(published_version, 0)` before a health probe runs.
pub fn probe_tokens() -> (u64, u64) {
    (published_version(), 0)
}

pub fn resolve_cli_command() -> (Option<Vec<String>>, BTreeMap<String, String>) {
    (None, BTreeMap::new())
}

pub fn cached_cli_command() -> Option<Vec<String>> {
    None
}

pub fn cached_cli_version() -> Option<String> {
    None
}

pub fn login_env() -> Option<BTreeMap<String, String>> {
    None
}

pub(crate) fn bundled_probe_version() -> Option<String> {
    None
}

pub(crate) fn registration_file_cached() -> Option<PathBuf> {
    None
}

pub(crate) fn head_start_matches(candidate: &Server) -> bool {
    current().is_none_or(|cur| cur.base == candidate.base && cur.auth_header() == candidate.auth_header())
}

pub fn observe_running_service(_pid: Option<u32>, _version: &str, _expected_gen: u64) {}

pub fn restart_from_toast(_host: &mut dyn SidecarHost, _tx: &mut rune::Tx) {}

pub fn toast_closed(_host: &mut dyn SidecarHost, _id: u64) {}

pub fn poll_notice(_host: &mut dyn SidecarHost, _tx: &mut rune::Tx) {}

/// Registers a window waker so local daemon publishes wake the window promptly.
pub fn register_wake(wake: rune::Waker) {
    let mut wakers = WAKERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if wakers.len() >= 16 {
        wakers.remove(0);
    }
    wakers.push(wake);
}

/// Disposes waiters on app quit without stopping the local daemon.
pub fn dispose() {
    let Some(m) = MANAGER.get() else { return };
    m.disposed.store(true, Ordering::Release);
    let waiters = {
        let mut inner = m.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.starting = false;
        m.starting.store(false, Ordering::Release);
        std::mem::take(&mut inner.waiters)
    };
    for tx in waiters {
        let _ = tx.send(Err("Application is shutting down".to_owned()));
    }
}

/// Disposes waiters on app quit and optionally stops the local daemon.
pub fn shutdown_on_quit(stop_service: bool) {
    dispose();
    if stop_service && managed() {
        let _ = opencode_kit::tavcode::stop_local_daemon(false);
    }
}

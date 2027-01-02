//! Persistent connection to one tavcode daemon: single-flight `/api/bootstrap`, live WebSocket
//! updates, open conversation [`Live`] states, and typed REST calls over [`ApiClient`].

mod ops;

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use rune_core::Waker;
use serde_json::json;
use tavcode_client_core::api::{ApiClient, ApiError, ApiErrorKind, classify_error};
use tavcode_client_core::protocol::{
    BootstrapSnapshot, Project, ProviderInstance, Thread, ThreadStatus, WsServerMessage,
};
use tavcode_client_core::ws::{WsCommand, WsConnectionState, WsEvent, spawn_daemon_socket};
use tokio::sync::{broadcast, mpsc};

use super::catalog;
use super::live::Live;
use crate::client::Incoming;
use crate::model::{Message, MessageStub, MessageStubKind, SharedStr};
use crate::wire_error::{WireError, WireKind};

pub use ops::{ensure_local_daemon, stop_local_daemon};

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
static LINKS: OnceLock<Mutex<HashMap<(String, Option<String>), Arc<Link>>>> = OnceLock::new();

pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("tavcode-link")
            .build()
            .expect("tavcode tokio runtime")
    })
}

pub(crate) async fn run_on_runtime<T: Send + 'static>(
    fut: impl std::future::Future<Output = T> + Send + 'static,
) -> Result<T, WireError> {
    runtime()
        .spawn(fut)
        .await
        .map_err(|e| WireError::new("", "", WireKind::Other(format!("task failed: {e}"))))
}

/// Maps an [`ApiClient`] error to a typed [`WireError`].
pub(crate) fn map_api_error(method: &'static str, path: &str, err: ApiError) -> WireError {
    match classify_error(&err) {
        ApiErrorKind::Status { status, message } => {
            let mut wire = WireError::new(
                method,
                path,
                WireKind::Status {
                    status,
                    tag: (status == 404).then(|| "SessionNotFoundError".to_owned()),
                    message,
                },
            );
            if status == 404 {
                wire.set_session_not_found(true);
            }
            wire
        }
        ApiErrorKind::TimedOut => WireError::new(method, path, WireKind::TimedOut),
        ApiErrorKind::Unreachable(msg) => WireError::new(method, path, WireKind::Unreachable(msg)),
        ApiErrorKind::Dropped(msg) => WireError::new(method, path, WireKind::Dropped(msg)),
        ApiErrorKind::Other(msg) => WireError::new(method, path, WireKind::Other(msg)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BootstrapStatus {
    Empty,
    Fresh,
    Stale,
}

enum BootFlight {
    Idle,
    InFlight(broadcast::Sender<Result<(), WireError>>),
}

struct Sink {
    id: u64,
    tx: Sender<Incoming>,
    wake: Waker,
}

pub(super) struct State {
    bootstrap: BootstrapStatus,
    boot_flight: BootFlight,
    pub(super) threads: Vec<Thread>,
    pub(super) projects: Vec<Project>,
    pub(super) instances: Vec<ProviderInstance>,
    pub(super) home: String,
    pub(super) lives: HashMap<String, Live>,
    pub(super) ws_cmd: Option<mpsc::UnboundedSender<WsCommand>>,
    sink: Option<Sink>,
    next_sink_id: u64,
    opened_once: bool,
    ws_connected: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            bootstrap: BootstrapStatus::Empty,
            boot_flight: BootFlight::Idle,
            threads: Vec::new(),
            projects: Vec::new(),
            instances: Vec::new(),
            home: String::new(),
            lives: HashMap::new(),
            ws_cmd: None,
            sink: None,
            next_sink_id: 1,
            opened_once: false,
            ws_connected: false,
        }
    }
}

/// Handle returned when an [`EventHub`](crate::client::EventHub) attaches to a [`Link`].
pub(crate) struct LinkAttachment {
    link: Arc<Link>,
    sink_id: u64,
}

impl LinkAttachment {
    pub(crate) fn close(&self) {
        let mut state = self.link.lock_state();
        if state.sink.as_ref().is_some_and(|s| s.id == self.sink_id) {
            state.sink = None;
        }
    }
}

pub struct Link {
    pub(super) base: String,
    token: Option<String>,
    pub(super) api: ApiClient,
    state: Mutex<State>,
}

impl Link {
    pub fn get(base: &str, token: Option<&str>) -> Arc<Self> {
        let clean = base.trim().trim_end_matches('/').to_owned();
        let tok = token.map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned);
        let key = (clean.clone(), tok.clone());
        let reg = LINKS.get_or_init(Default::default);
        let mut map = reg.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(map.entry(key).or_insert_with(|| {
            Arc::new(Self {
                api: ApiClient::new(clean.clone(), tok.clone()),
                base: clean,
                token: tok,
                state: Mutex::new(State::default()),
            })
        }))
    }

    pub fn for_server(server: &crate::client::Server) -> Arc<Self> {
        Self::get(&server.base, server.bearer_token())
    }

    /// Probes every live daemon WebSocket immediately (used by `wake_reconnects` and `verify_streams`).
    pub fn probe_all() {
        let Some(reg) = LINKS.get() else { return };
        let links: Vec<Arc<Link>> = reg.lock().unwrap_or_else(PoisonError::into_inner).values().cloned().collect();
        for link in links {
            link.probe();
        }
    }

    pub fn probe(&self) {
        let cmd = self.lock_state().ws_cmd.clone();
        if let Some(cmd) = cmd {
            let _ = cmd.send(WsCommand::Probe);
        }
    }

    pub fn api(&self) -> &ApiClient {
        &self.api
    }

    pub(super) fn lock_state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Attaches the event hub's sink to this link and ensures the daemon WebSocket is running.
    pub(crate) fn attach(self: &Arc<Self>, tx: Sender<Incoming>, wake: Waker) -> LinkAttachment {
        let (sink_id, spawn_ws, wake_now) = {
            let mut st = self.lock_state();
            let id = st.next_sink_id;
            st.next_sink_id = id.wrapping_add(1);
            st.sink = Some(Sink { id, tx, wake: wake.clone() });
            let spawn_ws = st.ws_cmd.is_none();
            let wake_now = if st.ws_connected {
                let _ = st.sink.as_ref().map(|s| s.tx.send(Incoming::Opened));
                true
            } else {
                false
            };
            (id, spawn_ws, wake_now)
        };
        if wake_now {
            wake();
        }
        if spawn_ws && !self.base.is_empty() {
            self.start_socket();
        }
        LinkAttachment { link: Arc::clone(self), sink_id }
    }

    fn start_socket(self: &Arc<Self>) {
        let handle = runtime().handle();
        let (cmd_tx, mut ev_rx) = spawn_daemon_socket(handle, self.base.clone(), self.token.clone());
        {
            let mut st = self.lock_state();
            if st.ws_cmd.is_some() {
                let _ = cmd_tx.send(WsCommand::Shutdown);
                return;
            }
            st.ws_cmd = Some(cmd_tx);
        }
        let link = Arc::clone(self);
        handle.spawn(async move {
            while let Some(ev) = ev_rx.recv().await {
                link.handle_ws_event(ev);
            }
            let mut st = link.lock_state();
            st.ws_cmd = None;
            st.ws_connected = false;
        });
    }

    fn handle_ws_event(self: &Arc<Self>, ev: WsEvent) {
        match ev {
            WsEvent::State(WsConnectionState::Disconnected) => {
                let wake = {
                    let mut st = self.lock_state();
                    if st.bootstrap == BootstrapStatus::Fresh {
                        st.bootstrap = BootstrapStatus::Stale;
                    }
                    let should_report = st.ws_connected || !st.opened_once;
                    st.ws_connected = false;
                    if should_report {
                        send_locked(
                            &mut st,
                            [Incoming::StreamDown(WireError::new(
                                "GET",
                                "/ws",
                                WireKind::Dropped("connection closed".into()),
                            ))],
                        )
                    } else {
                        None
                    }
                };
                if let Some(w) = wake { w(); }
            }
            WsEvent::State(WsConnectionState::Connecting | WsConnectionState::Connected) => {}
            WsEvent::PairingRejected => {
                let wake = {
                    let mut st = self.lock_state();
                    st.ws_connected = false;
                    send_locked(
                        &mut st,
                        [Incoming::StreamDown(WireError::new(
                            "GET",
                            "/ws",
                            WireKind::Status { status: 401, tag: None, message: Some("Unauthorized".into()) },
                        ))],
                    )
                };
                if let Some(w) = wake { w(); }
            }
            WsEvent::Message(msg) => self.handle_ws_message(msg),
        }
    }

    fn handle_ws_message(self: &Arc<Self>, msg: WsServerMessage) {
        match msg {
            WsServerMessage::Hello { .. } => {
                let (wake, need_reload) = {
                    let mut st = self.lock_state();
                    let first = !st.opened_once;
                    st.opened_once = true;
                    st.ws_connected = true;
                    let reload = st.bootstrap == BootstrapStatus::Stale;
                    let incoming = if first { Incoming::Opened } else { Incoming::Reconnected };
                    (send_locked(&mut st, [incoming]), reload)
                };
                if let Some(w) = wake { w(); }
                if need_reload {
                    let link = Arc::clone(self);
                    runtime().spawn(async move {
                        let _ = link.ensure_bootstrap().await;
                    });
                }
            }
            WsServerMessage::ThreadUpsert { thread, .. } => {
                let (wake, announce_id) = {
                    let mut st = self.lock_state();
                    apply_thread_upsert(&mut st, thread)
                };
                if let Some(w) = wake { w(); }
                if let Some(tid) = announce_id {
                    self.spawn_announce_requests(tid);
                }
            }
            WsServerMessage::ThreadDeleted { thread_id } => {
                let wake = {
                    let mut st = self.lock_state();
                    st.threads.retain(|t| t.id != thread_id);
                    st.lives.remove(&thread_id);
                    if let Some(cmd) = &st.ws_cmd {
                        let _ = cmd.send(WsCommand::UnsubscribeThread { thread_id: thread_id.clone() });
                    }
                    send_locked(
                        &mut st,
                        [Incoming::Event {
                            ty: "session.deleted".into(),
                            data: json!({ "sessionID": thread_id }),
                        }],
                    )
                };
                if let Some(w) = wake { w(); }
            }
            WsServerMessage::ThreadEvent { event } => {
                let wake = {
                    let mut st = self.lock_state();
                    let msgs = st.lives.get_mut(&event.thread_id).map(|l| l.apply(event)).unwrap_or_default();
                    send_locked(&mut st, msgs)
                };
                if let Some(w) = wake { w(); }
            }
            WsServerMessage::ThreadResync { thread_id } => {
                let link = Arc::clone(self);
                runtime().spawn(async move {
                    let Ok(page) = link.api.history_page(&thread_id, None, None, None).await else { return };
                    let wake = {
                        let mut st = link.lock_state();
                        let thread = st
                            .threads
                            .iter()
                            .find(|t| t.id == thread_id)
                            .cloned()
                            .unwrap_or_else(|| stub_thread(&thread_id));
                        let (msgs, seq) = match st.lives.get_mut(&thread_id) {
                            Some(live) => (live.reload(thread, page.events), live.last_seq()),
                            None => return,
                        };
                        if let Some(cmd) = &st.ws_cmd {
                            let _ = cmd.send(WsCommand::SubscribeThread { thread_id, after_seq: seq });
                        }
                        send_locked(&mut st, msgs)
                    };
                    if let Some(w) = wake { w(); }
                });
            }
            WsServerMessage::FormRequested { thread_id, .. } => {
                let unfollowed = !self.lock_state().lives.contains_key(&thread_id);
                if unfollowed {
                    self.spawn_announce_requests(thread_id);
                }
            }
            WsServerMessage::InstancesUpdated { instances } => {
                let wake = {
                    let mut st = self.lock_state();
                    st.instances = instances;
                    send_locked(
                        &mut st,
                        [
                            Incoming::Event { ty: "provider.updated".into(), data: json!({}) },
                            Incoming::Event { ty: "model.updated".into(), data: json!({}) },
                        ],
                    )
                };
                if let Some(w) = wake { w(); }
            }
            _ => {}
        }
    }

    fn spawn_announce_requests(self: &Arc<Self>, thread_id: String) {
        let link = Arc::clone(self);
        runtime().spawn(async move {
            let Ok(page) = link.api.history_page(&thread_id, None, None, None).await else { return };
            let wake = {
                let mut st = link.lock_state();
                if st.lives.contains_key(&thread_id) {
                    return;
                }
                let thread = st
                    .threads
                    .iter()
                    .find(|t| t.id == thread_id)
                    .cloned()
                    .unwrap_or_else(|| stub_thread(&thread_id));
                let live = Live::new(thread, page.events);
                let seq = live.last_seq();
                let msgs: Vec<Incoming> = live
                    .requests()
                    .into_iter()
                    .map(|(_, ty, data)| Incoming::Event { ty: ty.into(), data })
                    .collect();
                st.lives.insert(thread_id.clone(), live);
                if let Some(cmd) = &st.ws_cmd {
                    let _ = cmd.send(WsCommand::SubscribeThread { thread_id, after_seq: seq });
                }
                send_locked(&mut st, msgs)
            };
            if let Some(w) = wake { w(); }
        });
    }

    /// Single-flight `/api/bootstrap`. Returns immediately when cached and fresh; joins an in-flight
    /// call when one is running; reloads and emits diffs when stale after reconnect.
    pub async fn ensure_bootstrap(self: &Arc<Self>) -> Result<(), WireError> {
        let rx_opt = {
            let mut st = self.lock_state();
            if st.bootstrap == BootstrapStatus::Fresh {
                return Ok(());
            }
            match &st.boot_flight {
                BootFlight::InFlight(tx) => Some(tx.subscribe()),
                BootFlight::Idle => {
                    let (tx, _) = broadcast::channel(1);
                    st.boot_flight = BootFlight::InFlight(tx);
                    None
                }
            }
        };
        if let Some(mut rx) = rx_opt {
            return run_on_runtime(async move {
                match rx.recv().await {
                    Ok(res) => res,
                    Err(_) => Err(WireError::new(
                        "GET",
                        "/api/bootstrap",
                        WireKind::Dropped("bootstrap cancelled".into()),
                    )),
                }
            })
            .await?;
        }

        let api = self.api.clone();
        let fetched = run_on_runtime(async move { api.bootstrap(None).await }).await?;
        let (result, wake, announce) = {
            let mut st = self.lock_state();
            let flight = std::mem::replace(&mut st.boot_flight, BootFlight::Idle);
            let out = match fetched {
                Ok(snap) => {
                    let was_stale = st.bootstrap == BootstrapStatus::Stale;
                    let (wake, announce) = apply_bootstrap(&mut st, snap, was_stale);
                    (Ok(()), wake, announce)
                }
                Err(err) => (Err(map_api_error("GET", "/api/bootstrap", err)), None, Vec::new()),
            };
            if let BootFlight::InFlight(tx) = flight {
                let _ = tx.send(out.0.clone());
            }
            out
        };
        if let Some(w) = wake { w(); }
        for tid in announce {
            self.spawn_announce_requests(tid);
        }
        result
    }
}

fn send_locked(st: &mut State, msgs: impl IntoIterator<Item = Incoming>) -> Option<Waker> {
    let mut sent = false;
    let sink = st.sink.as_ref()?;
    for msg in msgs {
        if sink.tx.send(msg).is_ok() {
            sent = true;
        }
    }
    sent.then(|| sink.wake.clone())
}

fn thread_changed(a: &Thread, b: &Thread) -> bool {
    a.title != b.title
        || a.cwd != b.cwd
        || a.worktree_path != b.worktree_path
        || a.branch != b.branch
        || a.project_id != b.project_id
        || a.parent_thread_id != b.parent_thread_id
        || a.provider_instance_id != b.provider_instance_id
        || a.model != b.model
        || a.thinking_level != b.thinking_level
        || a.runtime_mode != b.runtime_mode
        || a.status != b.status
        || a.settled != b.settled
        || a.dismissed != b.dismissed
        || a.unread != b.unread
        || a.asks != b.asks
        || a.context_used != b.context_used
        || a.context_max != b.context_max
        || a.diff_added != b.diff_added
        || a.diff_removed != b.diff_removed
        || a.active_subagents != b.active_subagents
        || a.total_subagents != b.total_subagents
        || a.updated_at != b.updated_at
        || a.last_message_at != b.last_message_at
        || a.background_tasks != b.background_tasks
}

/// Applies a thread upsert to `st`, emitting row/run/info updates only when something differs.
/// `execution.started` is emitted before row updates; end-of-run events follow row updates.
pub(super) fn diff_thread_upsert(
    st: &mut State,
    thread: Thread,
) -> (Vec<Incoming>, Option<String>) {
    let old = match st.threads.iter_mut().find(|t| t.id == thread.id) {
        Some(slot) => {
            if !thread_changed(slot, &thread) {
                return (Vec::new(), None);
            }
            Some(std::mem::replace(slot, thread.clone()))
        }
        None => {
            st.threads.insert(0, thread.clone());
            None
        }
    };
    let announce = ((thread.status == ThreadStatus::NeedsApproval || thread.asks)
        && !st.lives.contains_key(&thread.id))
        .then(|| thread.id.clone());
    let row_msgs = st.lives.get_mut(&thread.id).map(|l| l.set_thread(thread.clone())).unwrap_or_default();
    let changes = Live::thread_changes(old.as_ref(), &thread);
    let started = matches!(
        changes.first(),
        Some(Incoming::Event { ty, .. }) if ty == "session.execution.started"
    );
    let mut out = Vec::with_capacity(row_msgs.len() + changes.len());
    if started {
        let mut iter = changes.into_iter();
        if let Some(first) = iter.next() {
            out.push(first);
        }
        out.extend(row_msgs);
        out.extend(iter);
    } else {
        out.extend(row_msgs);
        out.extend(changes);
    }
    (out, announce)
}

fn apply_thread_upsert(st: &mut State, thread: Thread) -> (Option<Waker>, Option<String>) {
    let (msgs, announce) = diff_thread_upsert(st, thread);
    (send_locked(st, msgs), announce)
}

fn apply_bootstrap(
    st: &mut State,
    snap: BootstrapSnapshot,
    emit_diffs: bool,
) -> (Option<Waker>, Vec<String>) {
    st.bootstrap = BootstrapStatus::Fresh;
    let mut msgs = Vec::new();
    let mut announce = Vec::new();
    let next_projects = snap.projects.unwrap_or_default();
    if emit_diffs {
        let old_providers = catalog::providers(&st.instances);
        let old_models = catalog::models(&st.instances);
        let new_providers = catalog::providers(&snap.instances);
        let new_models = catalog::models(&snap.instances);
        if old_providers != new_providers || old_models != new_models {
            msgs.push(Incoming::Event { ty: "provider.updated".into(), data: json!({}) });
            msgs.push(Incoming::Event { ty: "model.updated".into(), data: json!({}) });
        }
        let next_ids: HashSet<String> = snap.threads.iter().map(|t| t.id.clone()).collect();
        let removed: Vec<String> = st.threads.iter().filter(|t| !next_ids.contains(&t.id)).map(|t| t.id.clone()).collect();
        for id in removed {
            st.threads.retain(|t| t.id != id);
            st.lives.remove(&id);
            msgs.push(Incoming::Event { ty: "session.deleted".into(), data: json!({ "sessionID": id }) });
        }
        for thread in snap.threads {
            let (t_msgs, ann) = diff_thread_upsert(st, thread);
            msgs.extend(t_msgs);
            if let Some(tid) = ann {
                announce.push(tid);
            }
        }
    } else {
        st.threads = snap.threads;
        for t in &st.threads {
            if (t.status == ThreadStatus::NeedsApproval || t.asks) && !st.lives.contains_key(&t.id) {
                announce.push(t.id.clone());
            }
        }
    }
    st.projects = next_projects;
    st.instances = snap.instances;
    (send_locked(st, msgs), announce)
}

pub(super) fn stubs_for(messages: &[Message]) -> Vec<MessageStub> {
    messages
        .iter()
        .map(|m| MessageStub {
            id: SharedStr::from(m.id()),
            kind: match m {
                Message::User { .. } => MessageStubKind::Prompt,
                Message::Assistant(_) => MessageStubKind::Assistant,
                _ => MessageStubKind::Other,
            },
            created: crate::model::message_created(m).unwrap_or(0),
        })
        .collect()
}

pub(super) fn norm_path(path: &str) -> String {
    let p = path.trim().replace('\\', "/");
    let p = p.trim_end_matches('/');
    if cfg!(windows) { p.to_lowercase() } else { p.to_owned() }
}

pub(super) fn stub_thread(id: &str) -> Thread {
    serde_json::from_value(json!({
        "id": id,
        "environmentId": "",
        "title": "",
        "cwd": "",
        "providerInstanceId": "",
        "providerDriver": "claude",
        "model": "",
        "status": "idle",
    }))
    .expect("valid stub thread")
}

#[cfg(test)]
pub(super) mod test_support {
    use super::*;

    pub(in super::super) fn new_state() -> State {
        State::default()
    }

    pub(in super::super) fn insert_live(st: &mut State, id: &str, live: Live) {
        st.lives.insert(id.to_owned(), live);
    }

    pub(in super::super) fn apply_upsert(st: &mut State, thread: Thread) -> (Vec<Incoming>, Option<String>) {
        diff_thread_upsert(st, thread)
    }

    pub(in super::super) fn apply_snap(
        st: &mut State,
        snap: BootstrapSnapshot,
        emit_diffs: bool,
    ) -> (Vec<Incoming>, Vec<String>) {
        let (tx, rx) = std::sync::mpsc::channel();
        st.sink = Some(Sink { id: 1, tx, wake: Arc::new(|| {}) });
        let (_, announce) = apply_bootstrap(st, snap, emit_diffs);
        st.sink = None;
        (rx.try_iter().collect(), announce)
    }
}

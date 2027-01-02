mod compat;
mod routes;
mod timers;
mod websocket;
mod notifications;
mod accounts;
mod threads;
mod files;
mod devices;
mod system;

use routes::*;
use timers::*;
use websocket::*;
use notifications::*;
use accounts::*;
use threads::*;
use files::*;
use devices::*;
use system::*;

use crate::acp::sessions::{SessionCallbacks, SessionManager};
use crate::auth::{is_loopback_ip,
    accepts_token, client_grant, extract_auth_token, is_authorized_request, is_direct_local_request, SESSION_COOKIE_NAME,
};
use crate::clipboard::{mime_type_for_path, read_local_clipboard_files};
use crate::db::{now_iso, DaemonStore, ThreadListFilter, ThreadPatch};
use crate::git::{
    get_image_mime_type, is_sensitive_relative_path, normalize_local_file_path, strip_win_verbatim,
    GitService,
};
use crate::instances::{default_host_home, InstanceManager};
use crate::lan::LanListeners;
use crate::maintenance::{
    clean_expired_temp_uploads, count_worktree_dirs, get_temp_uploads_stats,
};
use crate::mcp::McpServer;
use crate::message_file::{inspect_thread_entry, resolve_thread_target};
use crate::paths::{ensure_daemon_dirs, resolve_daemon_paths, DaemonPaths};
use crate::peers::{PeerManager, DAEMON_VERSION};
use crate::processes::ProcessTracker;
use crate::protocol::{
    ApprovalDecisionInput, BootstrapSnapshot, CreateInstanceInput, CreateThreadInput,
    SendMessageInput, WsClientMessage, WsServerMessage, DEFAULT_DAEMON_PORT,
};
use crate::runtimes::RuntimeManager;
use crate::subagent_report::{PendingReport, ReportReceipt, SubagentReport};
use crate::themes::ThemeManager;
use crate::tokens::TokenUsageService;
use crate::toolchain::{Tool, ToolManager};
use crate::tunnel::TunnelManager;
use crate::types::*;
use crate::usage::UsageProbeService;
use crate::voice::transcribe_audio_with_gemini;
use crate::web_notifications::{valid_subscription, PushSubscription, WebNotifications, WebPushPayload};
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path as AxumPath, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use flate2::write::GzEncoder;
use flate2::Compression;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Notify};
use tower_http::cors::CorsLayer;

#[derive(Debug, Clone)]
pub struct DaemonServerOptions {
    pub app_data_dir: Option<PathBuf>,
    /// Home folder whose agent settings isolated accounts may share.
    pub host_home: PathBuf,
    pub host: String,
    pub port: u16,
    pub web_dist_dir: Option<PathBuf>,
    pub extra_theme_dirs: Vec<PathBuf>,
    pub enable_background_timers: bool,
}

impl Default for DaemonServerOptions {
    fn default() -> Self {
        let host = std::env::var("TAVCODE_DAEMON_HOST")
            .or_else(|_| std::env::var("HOST"))
            .unwrap_or_else(|_| "127.0.0.1".to_string());
        let port = std::env::var("TAVCODE_DAEMON_PORT")
            .or_else(|_| std::env::var("TAVCODE_PORT"))
            .or_else(|_| std::env::var("PORT"))
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(DEFAULT_DAEMON_PORT);
        let web_dist_dir = std::env::var("TAVCODE_WEB_DIST_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        Self {
            app_data_dir: None,
            host_home: default_host_home(),
            host,
            port,
            web_dist_dir,
            extra_theme_dirs: vec![],
            enable_background_timers: true,
        }
    }
}

pub struct AppState {
    pub paths: DaemonPaths,
    pub store: Arc<DaemonStore>,
    pub notifications: Arc<WebNotifications>,
    pub instances: Arc<InstanceManager>,
    pub runtimes: Arc<RuntimeManager>,
    pub tools: Arc<ToolManager>,
    pub git: Arc<GitService>,
    pub tracker: Arc<ProcessTracker>,
    pub themes: Arc<ThemeManager>,
    pub usage: Arc<UsageProbeService>,
    pub tokens: Arc<TokenUsageService>,
    pub tunnel: Arc<TunnelManager>,
    pub peers: Arc<PeerManager>,
    pub sessions: Arc<SessionManager>,
    pub mcp: Arc<McpServer>,
    pub web_dist_dir: Option<PathBuf>,
    pub stopping: AtomicBool,
    pending_writes: Mutex<usize>,
    pub shutdown_notify: Notify,
    lan: LanListeners,
    /// Every address was opened by the start options, so there is nothing to add.
    open_host: bool,
    ws_clients: Mutex<HashMap<u64, WsClientEntry>>,
    next_ws_id: AtomicUsize,
}

// A disconnected client can drop its handler at any await point.
struct PendingWrite<'a>(&'a Mutex<usize>);

impl Drop for PendingWrite<'_> {
    fn drop(&mut self) {
        *self.0.lock() -= 1;
    }
}

impl AppState {
    /// Picks up what paired devices finished for this one.
    pub async fn collect_reports(&self) {
        for peer in self.store.list_peers().iter().filter(|p| p.peer.status == "online") {
            let mut done = Vec::new();
            for pending in self.peers.collect_reports(peer, &[]).await {
                let receipt = self
                    .sessions
                    .receive_remote_report(&peer.peer, &pending.target.thread_id, pending.report)
                    .await;
                if receipt != ReportReceipt::Unknown {
                    done.push(pending.id);
                }
            }
            if !done.is_empty() {
                self.peers.collect_reports(peer, &done).await;
            }
        }
    }

    async fn refresh_due_usage(&self) {
        let watched = !self.ws_clients.lock().is_empty();
        self.usage.refresh_due(watched, &self.sessions.accounts_waited_for()).await;
    }

    fn begin_write(&self) -> Option<PendingWrite<'_>> {
        let mut count = self.pending_writes.lock();
        if self.stopping.load(Ordering::SeqCst) {
            return None;
        }
        *count += 1;
        Some(PendingWrite(&self.pending_writes))
    }

    pub fn broadcast(&self, msg: &WsServerMessage) {
        if let WsServerMessage::ThreadDeleted { thread_id } = msg {
            self.notifications.removed(thread_id);
        }
        let mut encoded: HashMap<DriverSet, Option<String>> = HashMap::new();
        let clients = self.ws_clients.lock();
        for entry in clients.values() {
            let payload = encoded
                .entry(entry.allowed_drivers)
                .or_insert_with(|| compat::encode_ws_message(msg, entry.allowed_drivers, &self.store));
            if let Some(text) = payload {
                let _ = entry.tx.send(text.clone());
            }
        }
    }

    pub fn broadcast_thread_deleted(&self, thread_id: String, driver: Option<DriverKind>) {
        self.notifications.removed(&thread_id);
        let msg = WsServerMessage::<Value>::ThreadDeleted { thread_id };
        let Ok(payload) = serde_json::to_string(&msg) else {
            return;
        };
        let clients = self.ws_clients.lock();
        for entry in clients.values() {
            if driver.is_some_and(|d| !entry.allowed_drivers.contains(d)) {
                continue;
            }
            let _ = entry.tx.send(payload.clone());
        }
    }

    fn lan_allowed(&self) -> bool {
        self.open_host || self.store.get_app_settings().lan_enabled
    }

    /// Follows the setting, and the addresses of this computer when it changes networks.
    pub async fn sync_lan(self: &Arc<Self>, port: u16) {
        let allowed = self.lan_allowed();
        let addresses = if allowed {
            tokio::task::spawn_blocking(crate::lan::private_addresses).await.unwrap_or_default()
        } else {
            Vec::new()
        };
        let listening = if self.open_host {
            addresses
        } else {
            self.lan.sync(addresses, port, || build_router(self.clone())).await
        };
        self.peers.set_lan_urls(listening.iter().map(|ip| format!("http://{ip}:{port}")).collect());
        if !allowed {
            self.ws_clients.lock().retain(|_, client| {
                if client.lan {
                    client.revoked.notify_one();
                }
                !client.lan
            });
        }
    }

    /// Ends the live connections of a device that was just removed.
    fn drop_revoked_clients(&self) {
        self.ws_clients.lock().retain(|_, client| {
            let keep = client.token.as_deref().is_none_or(|t| accepts_token(&self.store, t));
            if !keep {
                client.revoked.notify_one();
            }
            keep
        });
    }

    pub fn broadcast_thread_event(&self, event: &ThreadEvent) {
        if event.kind == "form_request" {
            let req_id = event.payload.get("requestId").and_then(|v| v.as_str());
            self.notifications
                .notify_form_request(&event.thread_id, req_id);
        }
        let thread_driver = self
            .store
            .get_thread(&event.thread_id)
            .map(|t| t.provider_driver);
        let question = (event.kind == "form_request")
            .then(|| {
                let request_id = event.payload.get("requestId").and_then(|v| v.as_str());
                serde_json::to_string(&WsServerMessage::<Value>::FormRequested {
                    thread_id: event.thread_id.clone(),
                    request_id: request_id.unwrap_or(&event.id).to_owned(),
                })
                .ok()
            })
            .flatten();
        let mut payload: Option<String> = None;
        let clients = self.ws_clients.lock();
        for entry in clients.values() {
            if !entry.allowed_drivers.is_all()
                && !thread_driver.is_some_and(|d| entry.allowed_drivers.contains(d))
            {
                continue;
            }
            let wants = (!entry.explicit_subscriptions && entry.subscribed_threads.is_empty())
                || entry.subscribed_threads.contains(&event.thread_id);
            if wants {
                let text = payload.get_or_insert_with(|| {
                    serde_json::to_string(&WsServerMessage::ThreadEvent {
                        event: event.clone(),
                    })
                    .unwrap_or_default()
                });
                let _ = entry.tx.send(text.clone());
            } else if let Some(text) = &question {
                let _ = entry.tx.send(text.clone());
            }
        }
    }

    pub async fn collect_maintenance_stats(&self) -> MaintenanceStats {
        let (db_bytes, wal_bytes) = self.store.get_db_file_sizes();
        let (temp_bytes, temp_count) = get_temp_uploads_stats();
        let (active, idle) = self.sessions.get_session_counts().await;
        MaintenanceStats {
            db_bytes,
            wal_bytes,
            event_count: self.store.get_total_event_count(),
            temp_uploads_bytes: temp_bytes,
            temp_uploads_count: temp_count,
            worktrees_count: count_worktree_dirs(&self.paths.worktrees_dir),
            active_agent_sessions: active,
            idle_agent_sessions: idle,
            daemon_memory_mb: self.tracker.current_daemon_memory_mb(),
            last_compacted_at: self.store.get_kv("lastCompactedAt", None),
            db_compaction_version: self.store.get_kv("dbCompactionVersion", None),
        }
    }
}

pub struct RunningDaemon {
    pub state: Arc<AppState>,
    pub host: String,
    pub port: u16,
    pub url: String,
    join_handle: tokio::task::JoinHandle<()>,
}

impl RunningDaemon {
    pub async fn close(self) {
        self.state.stopping.store(true, Ordering::SeqCst);
        self.state.shutdown_notify.notify_waiters();
        self.state.sessions.shutdown_all().await;
        self.state.tunnel.stop().await;
        let _ = self.join_handle.await;
    }

    pub async fn wait_for_shutdown(self) {
        let _ = self.join_handle.await;
        self.state.sessions.shutdown_all().await;
        self.state.tunnel.stop().await;
    }
}

pub async fn start_daemon(options: DaemonServerOptions) -> Result<RunningDaemon, String> {
    let paths = resolve_daemon_paths(options.app_data_dir.as_deref());
    let price_file = paths.app_data_dir.join("model-prices.json");
    ensure_daemon_dirs(&paths).map_err(|e| format!("Failed to create daemon dirs: {e}"))?;
    let store = Arc::new(
        DaemonStore::open(&paths.db_path)
            .map_err(|e| format!("Failed to open SQLite database: {e}"))?,
    );
    let notifications = Arc::new(WebNotifications::new(store.clone()));
    let tools = Arc::new(ToolManager::new(&paths));
    // Look the tools up early, so the first agent start and the settings page do not wait for it.
    let warm = tools.clone();
    tokio::task::spawn_blocking(move || warm.list());
    let instances = Arc::new(InstanceManager::new(
        store.clone(),
        paths.clone(),
        tools.clone(),
        options.host_home.clone(),
    ));
    let runtimes = Arc::new(RuntimeManager::new(store.clone(), paths.clone(), tools.clone()));
    let git = Arc::new(GitService::new());
    let tracker = Arc::new(ProcessTracker::new(store.clone()));
    let themes = Arc::new(ThemeManager::new(
        paths.themes_dir.clone(),
        options.extra_theme_dirs.clone(),
    ));
    let usage = Arc::new(UsageProbeService::new(store.clone(), instances.clone()));
    let tunnel = Arc::new(TunnelManager::new(store.clone()));
    let peers = Arc::new(PeerManager::new(store.clone(), tunnel.clone()));
    let sessions = Arc::new(SessionManager::new(
        store.clone(),
        paths.clone(),
        instances.clone(),
        runtimes.clone(),
        git.clone(),
    ));
    let mcp = Arc::new(McpServer::new(
        store.clone(),
        instances.clone(),
        sessions.clone(),
        git.clone(),
        tracker.clone(),
        usage.clone(),
        peers.clone(),
    ));

    let state = Arc::new(AppState {
        paths,
        store: store.clone(),
        notifications,
        instances: instances.clone(),
        runtimes: runtimes.clone(),
        tools,
        git,
        tracker: tracker.clone(),
        themes,
        usage: usage.clone(),
        tokens: Arc::new(TokenUsageService::new(
            store.clone(),
            instances.clone(),
            price_file,
        )),
        tunnel: tunnel.clone(),
        peers: peers.clone(),
        sessions: sessions.clone(),
        mcp,
        web_dist_dir: options.web_dist_dir.clone(),
        stopping: AtomicBool::new(false),
        pending_writes: Mutex::new(0),
        shutdown_notify: Notify::new(),
        lan: LanListeners::default(),
        open_host: !is_loopback_host(&options.host),
        ws_clients: Mutex::new(HashMap::new()),
        next_ws_id: AtomicUsize::new(1),
    });

    // Wire callbacks
    {
        let st = state.clone();
        instances.set_on_updated(Arc::new(move |list| {
            st.broadcast(&WsServerMessage::InstancesUpdated { instances: list });
        }));
    }
    {
        let st = state.clone();
        runtimes.set_on_updated(Arc::new(move |list| {
            st.broadcast(&WsServerMessage::RuntimesUpdated { runtimes: list });
        }));
    }
    {
        let st = state.clone();
        tracker.set_on_updated(Arc::new(move |list| {
            st.broadcast(&WsServerMessage::ProcessesUpdated { processes: list });
        }));
    }
    {
        let st = state.clone();
        usage.set_on_usage_updated(Arc::new(move |list| {
            st.broadcast(&WsServerMessage::UsageUpdated {
                usage: list.clone(),
            });
            st.sessions.reconcile_auto_resumes_with_usage(&list);
        }));
    }
    {
        let st = state.clone();
        peers.set_on_peers_updated(Arc::new(move |list| {
            st.broadcast(&WsServerMessage::PeersUpdated { peers: list });
        }));
        let relay = peers.clone();
        state.notifications.set_relay(Arc::new(move |payload| relay.relay_push(payload)));
    }
    {
        let st1 = state.clone();
        let st2 = state.clone();
        let st3 = state.clone();
        sessions.set_callbacks(SessionCallbacks {
            on_thread_upsert: Arc::new(move |thread| {
                if st1.usage.turn_ended(&thread) {
                    let st = st1.clone();
                    tokio::spawn(async move { st.refresh_due_usage().await });
                }
                let reply = st1.notifications.changed(&thread);
                st1.broadcast(&WsServerMessage::ThreadUpsert { thread, reply });
            }),
            on_thread_deleted: Arc::new(move |thread_id, driver| {
                st2.broadcast_thread_deleted(thread_id, driver);
            }),
            on_thread_event: Arc::new(move |event| {
                st3.broadcast_thread_event(&event);
            }),
        });
    }

    let bind_addr = format!("{}:{}", options.host, options.port);
    let listener = TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| format!("Failed to bind {bind_addr}: {e}"))?;
    let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(options.port);
    let local_host = if options.host == "0.0.0.0" || options.host == "::" {
        "127.0.0.1".to_string()
    } else {
        options.host.clone()
    };

    // Only after binding port do we mark interrupted turns stopped (single indexed query)
    for tid in store.list_interrupted_thread_ids() {
        let _ = store.update_thread(
            &tid,
            ThreadPatch {
                status: Some(ThreadStatus::Stopped),
                unread: Some(true),
                ..Default::default()
            },
        );
        let _ = store.append_event(
            &tid,
            "status_change",
            json!({
                "status": "stopped",
                "reason": "背景服務重新啟動，上次的工作已中斷"
            }),
            None,
        );
    }

    let _ = store.run_version_migration_if_needed();
    peers.set_port(actual_port);
    state.sync_lan(actual_port).await;
    sessions.set_mcp_endpoint_url(format!("http://{local_host}:{actual_port}/mcp"));

    // Warm the read-only SQLite connection pool asynchronously so cold startup is immediate
    {
        let s_warm = store.clone();
        tokio::task::spawn_blocking(move || s_warm.warm_read_pool());
    }

    if options.enable_background_timers {
        spawn_background_timers(state.clone());
    }

    let app = build_router(state.clone());
    let shutdown_state = state.clone();
    let join_handle = tokio::spawn(async move {
        let delivery = shutdown_state.clone();
        let serve = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            shutdown_state.shutdown_notify.notified().await;
        });
        tokio::select! {
            _ = serve => {}
            _ = delivery.peers.deliver_reports(&delivery.sessions.report_queued) => {}
        }
    });

    Ok(RunningDaemon {
        state,
        host: options.host,
        port: actual_port,
        url: format!("http://{local_host}:{actual_port}"),
        join_handle,
    })
}

fn err_json(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

// -------------------- Handlers --------------------

async fn handle_mcp(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    Json(body): Json<Value>,
) -> Response {
    let auth_hdr = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let Some(caller_tid) = state.mcp.authenticate(auth_hdr) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32001, "message": "Unauthorized: valid MCP bearer token required" }
            })),
        )
            .into_response();
    };
    let method = body.get("method").and_then(|v| v.as_str()).unwrap_or("");
    if body.get("id").is_none() && method.starts_with("notifications/") {
        return StatusCode::NO_CONTENT.into_response();
    }
    let allowed = if caller_tid.is_some() {
        DriverSet::ALL
    } else {
        compat::client_drivers(&headers, &uri)
    };
    let resp = state
        .mcp
        .handle_rpc(&body, caller_tid.as_deref(), allowed)
        .await;
    Json(resp).into_response()
}


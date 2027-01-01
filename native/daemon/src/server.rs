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
    /// The signed interface for the phone and desktop apps, as written by `tavcode-ui pack`.
    pub ui_dist_dir: Option<PathBuf>,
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
        // The installer puts it beside this program.
        let ui_dist_dir = std::env::var_os("TAVCODE_UI_DIST_DIR").filter(|s| !s.is_empty()).map(PathBuf::from).or_else(|| {
            Some(std::env::current_exe().ok()?.parent()?.join("ui-dist"))
        });
        Self {
            app_data_dir: None,
            host_home: default_host_home(),
            host,
            port,
            web_dist_dir,
            ui_dist_dir,
            extra_theme_dirs: vec![],
            enable_background_timers: true,
        }
    }
}

struct WsClientEntry {
    tx: mpsc::UnboundedSender<String>,
    subscribed_threads: HashSet<String>,
    explicit_subscriptions: bool,
    /// The key the client came in with. None on this computer itself.
    token: Option<String>,
    revoked: Arc<tokio::sync::Notify>,
    /// Came in from another computer on the network, not through this one.
    lan: bool,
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
    pub ui_dist_dir: Option<PathBuf>,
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
        let Ok(payload) = serde_json::to_string(msg) else {
            return;
        };
        let clients = self.ws_clients.lock();
        for entry in clients.values() {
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
        let question = (event.kind == "form_request")
            .then(|| {
                let request_id = event.payload.get("requestId").and_then(|v| v.as_str());
                serde_json::to_string(&WsServerMessage::FormRequested {
                    thread_id: event.thread_id.clone(),
                    request_id: request_id.unwrap_or(&event.id).to_owned(),
                })
                .ok()
            })
            .flatten();
        let mut payload: Option<String> = None;
        let clients = self.ws_clients.lock();
        for entry in clients.values() {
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
        tracker.clone(),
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
        ui_dist_dir: options.ui_dist_dir.clone(),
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
            on_thread_deleted: Arc::new(move |thread_id| {
                st2.broadcast(&WsServerMessage::ThreadDeleted { thread_id });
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

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host.parse().is_ok_and(is_loopback_ip)
}

fn spawn_background_timers(state: Arc<AppState>) {
    // Initial async probes
    let st_init = state.clone();
    tokio::spawn(async move {
        let _ = st_init.runtimes.check_all().await;
        let _ = st_init.usage.refresh_all().await;
    });
    // Other devices reach this one only through the tunnel, so it waits for nothing.
    let st_tunnel = state.clone();
    tokio::spawn(async move {
        let _ = st_tunnel.tunnel.start_if_configured().await;
    });

    // Scheduler + Process scan every 15s
    let st_15 = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(15));
        tick.tick().await;
        loop {
            tick.tick().await;
            if st_15.stopping.load(Ordering::Relaxed) {
                break;
            }
            st_15.tracker.scan().await;
            let Some(_write) = st_15.begin_write() else { break };
            st_15.sessions.run_due_scheduled_tasks().await;
        }
    });

    // What conversations wait for on this device.
    let st_waits = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(2));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(_write) = st_waits.begin_write() else { break };
            st_waits.sessions.check_waits().await;
        }
    });

    let st_ci = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let answers = st_ci.sessions.ask_github().await;
            let Some(_write) = st_ci.begin_write() else { break };
            st_ci.sessions.act_on_ci(answers).await;
        }
    });

    // Schedules waiting for a quota. Apart from the rest, because reading a quota can take a while.
    let st_resume = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if st_resume.stopping.load(Ordering::Relaxed) {
                break;
            }
            let accounts = st_resume.sessions.accounts_due();
            if !accounts.is_empty() {
                st_resume.usage.refresh_accounts(&accounts).await;
            }
            let Some(_write) = st_resume.begin_write() else { break };
            st_resume.sessions.run_due_auto_resumes().await;
        }
    });

    // Peer health every 30s
    let st_30 = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        tick.tick().await;
        loop {
            tick.tick().await;
            if st_30.stopping.load(Ordering::Relaxed) {
                break;
            }
            st_30.tunnel.keep_running().await;
            st_30.sync_lan(st_30.peers.port()).await;
            let stored = st_30.store.list_peers();
            if stored.is_empty() {
                continue;
            }
            // One unreachable device must not delay the status of the others.
            futures_util::future::join_all(
                stored.iter().map(|p| st_30.peers.refresh_peer(p)),
            )
            .await;
            st_30.drop_revoked_clients();
            st_30.broadcast(&WsServerMessage::PeersUpdated {
                peers: st_30.peers.list_peers(),
            });
            let Some(_write) = st_30.begin_write() else { break };
            st_30.collect_reports().await;
        }
    });

    // Keep one timer for the earliest idle session. The minute tick also
    // rechecks sessions that were previously waiting for a form or secret.
    let st_60 = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        tick.tick().await;
        while !st_60.stopping.load(Ordering::Relaxed) {
            let deadline = st_60.sessions.check_idle_sessions().await;
            tokio::select! {
                _ = st_60.sessions.idle_changed.notified() => {},
                _ = async {
                    if let Some(at) = deadline { tokio::time::sleep_until(at.into()).await; }
                }, if deadline.is_some() => {},
                _ = tick.tick() => { st_60.sessions.check_auto_compact().await; },
                _ = st_60.shutdown_notify.notified() => break,
            }
        }
    });

    let st_usage = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        tick.tick().await;
        loop {
            tick.tick().await;
            if st_usage.stopping.load(Ordering::Relaxed) {
                break;
            }
            st_usage.refresh_due_usage().await;
        }
    });

    // Token statistics every 5 minutes. Agent CLIs delete old logs, so read them in time.
    let st_tokens = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
        while !st_tokens.stopping.load(Ordering::Relaxed) {
            let tokens = st_tokens.tokens.clone();
            tokens.update_prices().await;
            let _ = tokio::task::spawn_blocking(move || tokens.scan()).await;
            tokio::time::sleep(std::time::Duration::from_secs(300)).await;
        }
    });

    // Hourly cleanup
    let st_hr = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        tick.tick().await;
        loop {
            tick.tick().await;
            if st_hr.stopping.load(Ordering::Relaxed) {
                break;
            }
            st_hr.sessions.clean_expired_merged_worktrees().await;
            let hours = st_hr.store.get_app_settings().auto_clean_temp_uploads_hours;
            let _ = clean_expired_temp_uploads(hours);
            if st_hr.sessions.get_active_thread_ids().await.is_empty() {
                let _ = st_hr.store.vacuum_if_fragmented(5 * 1024 * 1024);
            }
        }
    });
}

fn build_router(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::very_permissive();

    let api_router = Router::new()
        .route("/mcp", post(handle_mcp))
        .route("/ws", get(handle_ws))
        .route("/api/push/key", get(handle_push_key))
        .route("/api/push", post(handle_push_post))
        .route("/api/push/relay", post(handle_push_relay))
        .route("/api/ui/manifest.json", get(crate::ui_distribution::manifest))
        .route("/api/ui/objects/{hash}", get(crate::ui_distribution::object))
        .route("/api/health", get(handle_health))
        .route("/api/bootstrap", get(handle_bootstrap))
        .route(
            "/api/instances",
            get(handle_list_instances).post(handle_create_instance),
        )
        .route(
            "/api/instances/{id}",
            patch(handle_update_instance).delete(handle_delete_instance),
        )
        .route("/api/instances/{id}/models", post(handle_discover_models))
        .route("/api/instances/{id}/login", post(handle_login_instance))
        .route("/api/instances/{id}/refresh", post(handle_refresh_instance))
        .route("/api/instances/{id}/storage", get(handle_instance_storage))
        .route("/api/tools", get(handle_list_tools))
        .route("/api/tools/{id}/install", post(handle_install_tool))
        .route("/api/runtimes", get(handle_list_runtimes))
        .route("/api/runtimes/{driver}/check", post(handle_check_runtime))
        .route("/api/runtimes/{driver}/update", post(handle_update_runtime))
        .route("/api/runtimes/{driver}", patch(handle_patch_runtime))
        .route(
            "/api/threads",
            get(handle_list_threads).post(handle_create_thread),
        )
        .route("/api/threads/search", get(handle_search_threads))
        .route(
            "/api/threads/{id}",
            get(handle_get_thread)
                .patch(handle_patch_thread)
                .delete(handle_delete_thread),
        )
        .route(
            "/api/threads/{id}/queue/{event_id}",
            delete(handle_withdraw_queued).patch(handle_change_queue),
        )
        .route(
            "/api/threads/{id}/auto-resume",
            post(handle_queue_auto_resume).delete(handle_cancel_auto_resume).patch(handle_change_recovery),
        )
        .route(
            "/api/threads/{id}/auto-resume/items/{item_id}",
            delete(handle_remove_auto_resume_item),
        )
        .route(
            "/api/threads/{id}/auto-resume/now",
            post(handle_trigger_auto_resume_now),
        )
        .route(
            "/api/threads/{id}/auto-resume/check",
            post(handle_check_auto_resume),
        )
        .route("/api/threads/{id}/history", get(handle_thread_history))
        .route("/api/threads/{id}/events", get(handle_thread_events))
        .route("/api/threads/{id}/messages", post(handle_send_message))
        .route("/api/threads/{id}/stop", post(handle_stop_thread))
        .route("/api/threads/{id}/background-tasks/{task_id}/stop", post(handle_stop_background_task))
        .route("/api/threads/{id}/form", post(handle_answer_form))
        .route("/api/threads/{id}/approve", post(handle_approve))
        .route("/api/threads/{id}/secret", post(handle_submit_secret))
        .route("/api/threads/{id}/organize", post(handle_organize_thread))
        .route("/api/threads/{id}/diff", get(handle_thread_diff))
        .route("/api/threads/{id}/diff/file", get(handle_thread_diff_file))
        .route("/api/threads/{id}/files", get(handle_thread_files))
        .route("/api/threads/{id}/file", get(handle_thread_file_preview))
        .route("/api/threads/{id}/entry", get(handle_thread_entry))
        .route(
            "/api/threads/{id}/messages/{event_id}/entry",
            get(handle_thread_message_entry),
        )
        .route("/api/threads/{id}/file/raw", get(handle_thread_file_raw))
        .route(
            "/api/threads/{id}/messages/{event_id}/file",
            get(handle_thread_message_file),
        )
        .route("/api/clipboard/files", get(handle_clipboard_files))
        .route("/api/uploads/temp", post(handle_uploads_temp))
        .route("/api/voice/transcribe", post(handle_voice_transcribe))
        .route("/api/usage", get(handle_get_usage))
        .route("/api/usage/refresh", post(handle_refresh_usage))
        .route("/api/usage/tokens", get(handle_get_token_usage))
        .route("/api/usage/tokens/refresh", post(handle_refresh_token_usage))
        .route("/api/processes", get(handle_list_processes))
        .route("/api/processes/kill-orphans", post(handle_kill_orphans))
        .route("/api/processes/{id}/kill", post(handle_kill_process))
        .route("/api/peers", get(handle_list_peers))
        .route("/api/peers/pair-code", post(handle_create_pair_code))
        .route("/api/peers/redeem", post(handle_redeem_pair_code))
        .route("/api/peers/confirm", post(handle_confirm_peer))
        .route("/api/peers/report", post(handle_peer_report))
        .route("/api/peers/{id}/reports", post(handle_collect_reports))
        .route("/api/group", get(handle_group).delete(handle_leave_group))
        .route("/api/group/sync", post(handle_group_sync))
        .route("/api/group/members/{id}", delete(handle_revoke_member))
        .route("/api/peers/connections", get(handle_peer_connections))
        .route("/api/peers/link", post(handle_link_peer))
        .route("/api/peers/{id}", delete(handle_delete_peer))
        .route("/api/maintenance/stats", get(handle_maintenance_stats))
        .route("/api/maintenance/cleanup", post(handle_maintenance_cleanup))
        .route(
            "/api/maintenance/close-idle-agents",
            post(handle_close_idle_agents),
        )
        .route(
            "/api/settings",
            get(handle_get_settings).patch(handle_patch_settings),
        )
        .route("/api/tunnel/restart", post(handle_tunnel_restart))
        .route("/api/shutdown", post(handle_shutdown))
        .route("/api/fs/browse", get(handle_fs_browse))
        .route("/api/fs/folder", post(handle_create_folder))
        .route("/api/media", get(handle_media))
        .route("/api/html-preview", post(handle_html_preview))
        .route("/api/themes", get(handle_list_themes))
        .route("/api/themes/import", post(handle_import_theme))
        .route("/api/themes/{id}", delete(handle_delete_theme))
        .fallback(handle_static_fallback)
        .layer(middleware::from_fn_with_state(state.clone(), auth_and_guard_middleware))
        .layer(DefaultBodyLimit::max(105 * 1024 * 1024))
        .layer(cors)
        .with_state(state);

    api_router
}

async fn auth_and_guard_middleware(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote_addr): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    let path_lower = req.uri().path().to_ascii_lowercase();
    let method = req.method().clone();

    // A connection that was open when the setting went off may still send requests.
    if !is_loopback_ip(remote_addr.ip()) && !state.lan_allowed() {
        return err_json(StatusCode::FORBIDDEN, "這台電腦未開放區域網路連線");
    }

    // Auth check for /api/* except public health/redeem
    let is_public = path_lower == "/api/health"
        || path_lower == "/api/peers/redeem"
        || path_lower == "/mcp"
        || !path_lower.starts_with("/api/");

    if !is_public && !is_authorized_request(req.headers(), req.uri(), remote_addr, &state.store) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized: valid bearer token or session cookie required for remote access" })),
        )
            .into_response();
    }

    if path_lower == "/api/peers/confirm"
        && extract_auth_token(req.headers(), req.uri()).is_some_and(|token| token.starts_with("mobile_"))
    {
        return err_json(StatusCode::FORBIDDEN, "行動裝置不能以電腦身分註冊");
    }

    let track_write = !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS)
        && path_lower != "/api/shutdown";
    let write = track_write.then(|| state.begin_write()).flatten();
    if (track_write && write.is_none()) || state.stopping.load(Ordering::SeqCst) {
        return err_json(StatusCode::SERVICE_UNAVAILABLE, "背景服務正在停止");
    }
    next.run(req).await
}

fn err_json(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

// -------------------- Handlers --------------------

async fn handle_mcp(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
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
    let resp = state.mcp.handle_rpc(&body, caller_tid.as_deref()).await;
    Json(resp).into_response()
}

async fn handle_push_key(State(state): State<Arc<AppState>>) -> Response {
    Json(json!({ "key": state.notifications.keys().public_key })).into_response()
}

#[derive(Deserialize)]
struct PushActionBody {
    subscription: Option<PushSubscription>,
    action: Option<String>,
}

async fn handle_push_post(
    State(state): State<Arc<AppState>>,
    Json(body): Json<PushActionBody>,
) -> Response {
    let Some(sub) = body.subscription else {
        return err_json(StatusCode::BAD_REQUEST, "無效的推播訂閱");
    };
    let action = body.action.as_deref().unwrap_or("");
    if !valid_subscription(&sub) || !matches!(action, "enable" | "disable" | "check") {
        return err_json(StatusCode::BAD_REQUEST, "無效的推播訂閱");
    }
    let ep = sub.endpoint.clone();
    if action != "check" {
        state
            .notifications
            .update(&ep, if action == "enable" { Some(sub) } else { None });
    }
    let enabled = state
        .notifications
        .subscriptions()
        .iter()
        .any(|s| s.endpoint == ep);
    Json(json!({ "enabled": enabled })).into_response()
}

async fn handle_push_relay(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<WebPushPayload>,
) -> Response {
    let Some(peer) = state.store.get_peer(&payload.environment_id) else {
        return err_json(StatusCode::FORBIDDEN, "尚未配對的裝置");
    };
    state.notifications.deliver_relayed(payload, &peer.peer.name);
    Json(json!({ "ok": true })).into_response()
}

async fn handle_health(State(state): State<Arc<AppState>>) -> Response {
    let env = state.peers.get_local_environment().await;
    Json(json!({
        "ok": true,
        "environmentId": env.id,
        "environmentName": env.name,
        "version": DAEMON_VERSION,
        "supportsIdleShutdown": true,
        "tunnelRunning": env.tunnel_running,
        "timestamp": now_iso(),
    }))
    .into_response()
}

async fn handle_bootstrap(State(state): State<Arc<AppState>>) -> Response {
    let core = state.store.load_bootstrap_core();
    let mut projects = Vec::with_capacity(core.projects.len());
    let mut names = HashMap::with_capacity(core.projects.len());
    for mut p in core.projects {
        if crate::project_paths::is_managed_worktree(&p.path) {
            continue;
        }
        p.missing = !tokio::fs::metadata(&p.path).await.is_ok_and(|m| m.is_dir());
        if let Some(ident) = state.git.identify_project(&p.path).await {
            p.name = ident.name;
            p.repo_key = Some(ident.repo_key);
        }
        names.insert(p.id.clone(), p.name.clone());
        projects.push(p);
    }
    let threads: Vec<Thread> = if names.is_empty() {
        core.threads
    } else {
        core.threads
            .into_iter()
            .map(|mut t| {
                if let Some(ref pid) = t.project_id {
                    if let Some(n) = names.get(pid) {
                        t.project_name = Some(n.clone());
                    }
                }
                t
            })
            .collect()
    };
    let snap = BootstrapSnapshot {
        environment: state.peers.get_local_environment_fast(),
        peers: core.peers,
        settings: state.store.get_app_settings(),
        instances: core.instances,
        runtimes: state.runtimes.list(),
        projects: Some(projects),
        threads,
        usage: core.usage,
        processes: core.processes,
    };
    Json(snap).into_response()
}

async fn handle_list_instances(State(state): State<Arc<AppState>>) -> Response {
    Json(state.instances.list()).into_response()
}

async fn handle_create_instance(
    State(state): State<Arc<AppState>>,
    Json(input): Json<CreateInstanceInput>,
) -> Response {
    match state.instances.create(input) {
        Ok(created) => (StatusCode::CREATED, Json(created)).into_response(),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn handle_update_instance(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(patch): Json<Value>,
) -> Response {
    match state.instances.update(&id, &patch) {
        Ok(Some(updated)) => Json(updated).into_response(),
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Instance not found"),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn handle_delete_instance(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if state.instances.remove(&id) {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_json(StatusCode::NOT_FOUND, "Instance not found")
    }
}

async fn handle_discover_models(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let cwd = body
        .get("cwd")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| state.paths.app_data_dir.to_string_lossy().into_owned());
    match state.sessions.discover_models(&id, &cwd).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn handle_login_instance(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.instances.launch_login(&id).await {
        Ok(res) => {
            let status = if res.ok {
                StatusCode::OK
            } else {
                StatusCode::BAD_REQUEST
            };
            (status, Json(res)).into_response()
        }
        Err(e) => err_json(StatusCode::NOT_FOUND, e),
    }
}

async fn handle_refresh_instance(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Some(existing) = state.instances.get(&id) else {
        return err_json(StatusCode::NOT_FOUND, "Instance not found");
    };
    let snapshot = state.usage.refresh_instance(&id).await;
    let instance = state.instances.get(&id).unwrap_or(existing);
    Json(json!({ "instance": instance, "snapshot": snapshot })).into_response()
}

async fn handle_instance_storage(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.instances.get(&id) {
        Some(inst) => Json(state.instances.storage(&inst)).into_response(),
        None => err_json(StatusCode::NOT_FOUND, "Instance not found"),
    }
}

/// Reading a tool's version can start it, so this stays off the async threads.
async fn list_tools(state: &Arc<AppState>) -> Response {
    let tools = state.tools.clone();
    match tokio::task::spawn_blocking(move || tools.list()).await {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_json(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn handle_list_tools(State(state): State<Arc<AppState>>) -> Response {
    list_tools(&state).await
}

async fn handle_install_tool(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Some(tool) = Tool::parse(&id).filter(|t| Tool::supported().contains(t)) else {
        return err_json(StatusCode::NOT_FOUND, format!("Unknown tool: {id}"));
    };
    state.tools.start_install(tool);
    list_tools(&state).await
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UpdateRuntimeQuery {
    /// Also install Node.js when the host lacks a suitable one.
    #[serde(default)]
    install_node: bool,
    /// Return at once instead of when the install ends; progress is in the runtime list.
    #[serde(default)]
    background: bool,
}

async fn handle_list_runtimes(State(state): State<Arc<AppState>>) -> Response {
    Json(state.runtimes.list()).into_response()
}

async fn handle_check_runtime(
    State(state): State<Arc<AppState>>,
    AxumPath(driver): AxumPath<String>,
) -> Response {
    let Some(d) = DriverKind::from_str_opt(&driver) else {
        return err_json(StatusCode::BAD_REQUEST, format!("Unknown driver: {driver}"));
    };
    Json(state.runtimes.check(d).await).into_response()
}

async fn handle_update_runtime(
    State(state): State<Arc<AppState>>,
    AxumPath(driver): AxumPath<String>,
    Query(query): Query<UpdateRuntimeQuery>,
) -> Response {
    let Some(d) = DriverKind::from_str_opt(&driver) else {
        return err_json(StatusCode::BAD_REQUEST, format!("Unknown driver: {driver}"));
    };
    if query.background {
        state.runtimes.start_update(d, query.install_node);
        return Json(state.runtimes.get(d)).into_response();
    }
    Json(state.runtimes.update(d, query.install_node).await).into_response()
}

async fn handle_patch_runtime(
    State(state): State<Arc<AppState>>,
    AxumPath(driver): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let Some(d) = DriverKind::from_str_opt(&driver) else {
        return err_json(StatusCode::BAD_REQUEST, format!("Unknown driver: {driver}"));
    };
    let custom = body.get("customBinaryPath").and_then(|v| v.as_str());
    Json(state.runtimes.set_custom_binary_path(d, custom)).into_response()
}

async fn handle_list_threads(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let filter = ThreadListFilter {
        project_id: q.get("projectId").cloned(),
        environment_id: q.get("environmentId").cloned(),
        status: q.get("status").and_then(|s| ThreadStatus::from_str_opt(s)),
        parent_thread_id: None,
        limit: q.get("limit").and_then(|s| s.parse().ok()),
    };
    Json(state.store.list_threads(&filter)).into_response()
}

async fn handle_search_threads(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let query = q.get("q").map(|s| s.as_str()).unwrap_or("");
    let limit = q
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(60);
    Json(state.store.search_threads_by_content(query, limit)).into_response()
}

async fn handle_get_thread(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.store.get_thread(&id) {
        Some(t) => Json(t).into_response(),
        None => err_json(StatusCode::NOT_FOUND, "Thread not found"),
    }
}

async fn handle_create_thread(
    State(state): State<Arc<AppState>>,
    Json(input): Json<CreateThreadInput>,
) -> Response {
    if let Some(ref env_id) = input.environment_id {
        if env_id != &state.store.get_environment_id() {
            return err_json(StatusCode::CONFLICT, "執行裝置不符");
        }
    }
    match state.sessions.create_thread(input).await {
        Ok(thread) => (StatusCode::CREATED, Json(thread)).into_response(),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn handle_patch_thread(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let updated = state
        .sessions
        .patch_thread(
            &id,
            body.get("providerInstanceId")
                .and_then(|v| v.as_str())
                .map(String::from),
            body.get("title").and_then(|v| v.as_str()).map(String::from),
            body.get("unread").and_then(|v| v.as_bool()),
            body.get("model").and_then(|v| v.as_str()).map(String::from),
            body.get("thinkingLevel")
                .and_then(|v| v.as_str())
                .and_then(ThinkingLevel::from_str_opt),
            body.get("runtimeMode")
                .and_then(|v| v.as_str())
                .and_then(RuntimeMode::from_str_opt),
        )
        .await;
    match updated {
        Some(t) => Json(t).into_response(),
        None => err_json(StatusCode::NOT_FOUND, "Thread not found"),
    }
}

async fn handle_delete_thread(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if state.sessions.delete_thread(&id).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_json(StatusCode::NOT_FOUND, "Thread not found")
    }
}

async fn handle_change_queue(
    State(state): State<Arc<AppState>>,
    AxumPath((id, event_id)): AxumPath<(String, String)>,
    Json(body): Json<Value>,
) -> Response {
    let action = body["action"].as_str().unwrap_or_default();
    match state.sessions.change_queue(&id, &event_id, action, body["content"].as_str()).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(error) => err_json(StatusCode::CONFLICT, error),
    }
}

async fn handle_change_recovery(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let action = body["action"].as_str().unwrap_or_default();
    let version = body["version"].as_str().unwrap_or_default();
    match state.sessions.change_recovery(&id, action, version) {
        Ok(thread) => Json(thread).into_response(),
        Err(error) => err_json(StatusCode::CONFLICT, error),
    }
}

async fn handle_withdraw_queued(
    State(state): State<Arc<AppState>>,
    AxumPath((id, event_id)): AxumPath<(String, String)>,
) -> Response {
    match state.sessions.withdraw_queued_message(&id, &event_id) {
        Some(input) => Json(json!({
            "ok": true, "eventId": event_id, "content": input.content, "attachments": input.attachments,
        })).into_response(),
        None => err_json(StatusCode::CONFLICT, "訊息已開始處理，無法撤回"),
    }
}

async fn handle_queue_auto_resume(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let content = body.get("content").and_then(|v| v.as_str()).unwrap_or("");
    let attachments = body
        .get("attachments")
        .and_then(|v| serde_json::from_value(v.clone()).ok());
    let reason = body.get("reason").and_then(|v| v.as_str());
    let resume_at = body.get("resumeAt").and_then(|v| v.as_str());
    let detail = body.get("detail").and_then(|v| v.as_str());
    match state
        .sessions
        .queue_auto_resume(&id, content, attachments, reason, resume_at, detail)
    {
        Ok(Some(t)) => {
            // The app may have decided on an old reading. A new one sends the message if there is room.
            if let Some(schedule) = t.auto_resume.as_ref().filter(|s| s.reason != "manual") {
                let (st, account) = (state.clone(), schedule.provider_instance_id.clone());
                tokio::spawn(async move { st.usage.refresh_instance(&account).await });
            }
            Json(t).into_response()
        }
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Thread not found"),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn handle_cancel_auto_resume(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.sessions.cancel_auto_resume(&id) {
        Some(t) => Json(t).into_response(),
        None => err_json(StatusCode::NOT_FOUND, "Thread not found"),
    }
}

async fn handle_remove_auto_resume_item(
    State(state): State<Arc<AppState>>,
    AxumPath((id, item_id)): AxumPath<(String, String)>,
) -> Response {
    match state.sessions.remove_auto_resume_item(&id, &item_id) {
        Some(t) => Json(t).into_response(),
        None => err_json(StatusCode::CONFLICT, "訊息已送出或已移除，無法撤回"),
    }
}

/// Reads the quota a conversation waits for and acts on it at once.
async fn handle_check_auto_resume(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Some(thread) = state.store.get_thread(&id) else {
        return err_json(StatusCode::NOT_FOUND, "Thread not found");
    };
    let Some(schedule) = &thread.auto_resume else { return Json(thread).into_response() };
    if schedule.provider_instance_id != thread.provider_instance_id {
        return err_json(StatusCode::CONFLICT, "請先切回排程使用的供應商");
    }
    let asked_at = crate::db::now_iso();
    let snap = state.usage.refresh_instance(&schedule.provider_instance_id).await;
    match state.sessions.check_auto_resume(&id, &asked_at, snap.as_ref()).await {
        Ok(Some(t)) => Json(t).into_response(),
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Thread not found"),
        Err(e) => err_json(StatusCode::CONFLICT, e),
    }
}

async fn handle_trigger_auto_resume_now(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.sessions.trigger_auto_resume_now(&id).await {
        Ok(Some(t)) => Json(t).into_response(),
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Thread not found"),
        Err(e) => err_json(StatusCode::CONFLICT, e),
    }
}

async fn handle_thread_history(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let before = match q.get("before") {
        None => i64::MAX,
        Some(raw) => match raw.parse::<i64>() {
            Ok(n) if n > 0 => n,
            _ => return StatusCode::BAD_REQUEST.into_response(),
        },
    };
    let live = if before == i64::MAX {
        state.sessions.get_live_turn_events(&id).await
    } else {
        Vec::new()
    };
    let Some(json_bytes) = state.store.get_thread_page_json(&id, before, &live) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let accepts_gzip = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase().contains("gzip"))
        .unwrap_or(false);

    if accepts_gzip {
        let mut encoder = GzEncoder::new(Vec::with_capacity(json_bytes.len() / 2), Compression::fast());
        if encoder.write_all(&json_bytes).is_ok() {
            if let Ok(compressed) = encoder.finish() {
                return (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, "application/json"),
                        (header::CONTENT_ENCODING, "gzip"),
                        (header::CACHE_CONTROL, "private, no-store"),
                        (header::VARY, "Accept-Encoding"),
                    ],
                    compressed,
                )
                    .into_response();
            }
        }
    }

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "private, no-store"),
            (header::VARY, "Accept-Encoding"),
        ],
        json_bytes,
    )
        .into_response()
}

async fn handle_thread_events(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let after_seq = q
        .get("afterSeq")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let limit = q
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(500);
    let offset = q
        .get("offset")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let Some(json_bytes) = state
        .store
        .get_thread_events_json(&id, after_seq, limit, offset)
    else {
        return err_json(StatusCode::NOT_FOUND, "Thread not found");
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        json_bytes,
    )
        .into_response()
}

async fn handle_send_message(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<SendMessageInput>,
) -> Response {
    match state.sessions.send_message(&id, input).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn handle_stop_thread(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.sessions.stop_session(&id, "使用者手動停止").await {
        Some(t) => Json(t).into_response(),
        None => err_json(StatusCode::NOT_FOUND, "Thread not found"),
    }
}

async fn handle_stop_background_task(
    State(state): State<Arc<AppState>>,
    AxumPath((id, task_id)): AxumPath<(String, String)>,
) -> Response {
    match state.sessions.stop_background_task(&id, &task_id).await {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => err_json(StatusCode::CONFLICT, "背景工作已結束"),
        Err(e) => err_json(StatusCode::BAD_GATEWAY, e),
    }
}

async fn handle_answer_form(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(reply): Json<FormReply>,
) -> Response {
    if state.sessions.answer_form(&id, reply).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_json(StatusCode::CONFLICT, "表單已失效或回答格式不符")
    }
}

async fn handle_approve(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<ApprovalDecisionInput>,
) -> Response {
    if state.sessions.approve(&id, input).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_json(StatusCode::NOT_FOUND, "Pending approval request not found")
    }
}

async fn handle_submit_secret(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<SecretSubmissionInput>,
) -> Response {
    if state.sessions.submit_secret(&id, input) {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_json(StatusCode::NOT_FOUND, "Pending secret request not found")
    }
}

async fn handle_organize_thread(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let Some(action) = body.get("action").and_then(|v| v.as_str()) else {
        return err_json(StatusCode::BAD_REQUEST, "action is required");
    };
    let title = body.get("title").and_then(|v| v.as_str());
    // Only the client can change roles, never the agent's thread_organize tool.
    let result = match action {
        "bot" | "unbot" => state.sessions.set_bot(&id, action == "bot"),
        _ => state.sessions.organize_thread(&id, action, title),
    };
    match result {
        Ok(Some(t)) => Json(t).into_response(),
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Thread not found"),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn handle_thread_diff(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Some(thread) = state.store.get_thread(&id) else {
        return err_json(StatusCode::NOT_FOUND, "Thread not found");
    };
    let root = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
    let diff = state
        .git
        .get_diff_summary(root, thread.base_commit.as_deref())
        .await;
    state.sessions.record_diff(&thread, &diff);
    Json(diff).into_response()
}

async fn handle_thread_diff_file(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(thread) = state.store.get_thread(&id) else {
        return err_json(StatusCode::NOT_FOUND, "Thread not found");
    };
    let rel = q.get("path").map(|s| s.as_str()).unwrap_or("");
    let root = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
    match state
        .git
        .get_file_diff(root, rel, thread.base_commit.as_deref())
        .await
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_json(StatusCode::FORBIDDEN, e),
    }
}

async fn handle_thread_files(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(thread) = state.store.get_thread(&id) else {
        return err_json(StatusCode::NOT_FOUND, "Thread not found");
    };
    let dir = q.get("dir").map(|s| s.as_str()).unwrap_or("");
    let root = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
    match state.git.list_directory(root, dir) {
        Ok(entries) => Json(entries).into_response(),
        Err(e) => err_json(StatusCode::FORBIDDEN, e),
    }
}

async fn handle_thread_file_preview(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(thread) = state.store.get_thread(&id) else {
        return err_json(StatusCode::NOT_FOUND, "Thread not found");
    };
    let rel = q.get("path").map(|s| s.as_str()).unwrap_or("");
    let root = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
    match state.git.read_file_preview(root, rel, 512 * 1024) {
        Ok(preview) => Json(preview).into_response(),
        Err(e) => err_json(StatusCode::FORBIDDEN, e),
    }
}

async fn handle_thread_entry(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    serve_thread_entry(
        state,
        &id,
        None,
        q.get("path").map(|s| s.as_str()).unwrap_or(""),
        q.get("subpath").map(|s| s.as_str()).unwrap_or(""),
    )
}

async fn handle_thread_message_entry(
    State(state): State<Arc<AppState>>,
    AxumPath((id, event_id)): AxumPath<(String, String)>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    serve_thread_entry(
        state,
        &id,
        Some(&event_id),
        q.get("path").map(|s| s.as_str()).unwrap_or(""),
        q.get("subpath").map(|s| s.as_str()).unwrap_or(""),
    )
}

fn serve_thread_entry(
    state: Arc<AppState>,
    thread_id: &str,
    event_id: Option<&str>,
    requested: &str,
    subpath: &str,
) -> Response {
    let Some(thread) = state.store.get_thread(thread_id) else {
        return err_json(StatusCode::NOT_FOUND, "找不到對話或路徑");
    };
    if requested.is_empty() {
        return err_json(StatusCode::NOT_FOUND, "找不到對話或路徑");
    }
    let event = event_id.and_then(|eid| state.store.get_message_file_event(thread_id, eid));
    let resolved = match resolve_thread_target(
        &thread,
        event.as_ref(),
        event_id.is_some(),
        requested,
        subpath,
    ) {
        Ok(r) => r,
        Err((status, msg)) => return err_json(status, msg),
    };
    match inspect_thread_entry(&resolved) {
        Ok(data) => (
            StatusCode::OK,
            [(header::CACHE_CONTROL, "private, no-store")],
            Json(data),
        )
            .into_response(),
        Err((status, msg)) => err_json(status, msg),
    }
}

async fn handle_thread_file_raw(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    serve_thread_file(
        state,
        &id,
        None,
        q.get("path").map(|s| s.as_str()).unwrap_or(""),
        q.get("subpath").map(|s| s.as_str()).unwrap_or(""),
    )
    .await
}

async fn handle_thread_message_file(
    State(state): State<Arc<AppState>>,
    AxumPath((id, event_id)): AxumPath<(String, String)>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    serve_thread_file(
        state,
        &id,
        Some(&event_id),
        q.get("path").map(|s| s.as_str()).unwrap_or(""),
        q.get("subpath").map(|s| s.as_str()).unwrap_or(""),
    )
    .await
}

async fn serve_thread_file(
    state: Arc<AppState>,
    thread_id: &str,
    event_id: Option<&str>,
    requested: &str,
    subpath: &str,
) -> Response {
    let Some(thread) = state.store.get_thread(thread_id) else {
        return err_json(StatusCode::NOT_FOUND, "Thread not found");
    };
    if requested.is_empty() {
        return err_json(StatusCode::NOT_FOUND, "Path is required");
    }
    let event = event_id.and_then(|eid| state.store.get_message_file_event(thread_id, eid));
    let resolved = match resolve_thread_target(
        &thread,
        event.as_ref(),
        event_id.is_some(),
        requested,
        subpath,
    ) {
        Ok(r) => r,
        Err((status, msg)) => return err_json(status, msg),
    };
    let Ok(meta) = std::fs::metadata(&resolved.target) else {
        return err_json(StatusCode::NOT_FOUND, "找不到檔案");
    };
    if meta.is_dir() {
        return err_json(StatusCode::BAD_REQUEST, "此路徑為資料夾，請使用資料夾預覽");
    }
    send_local_file(&resolved.target).await
}

async fn send_local_file(file: &Path) -> Response {
    let Ok(target) = std::fs::canonicalize(file).map(|p| strip_win_verbatim(&p)) else {
        return err_json(StatusCode::NOT_FOUND, "找不到目標檔案");
    };
    if is_sensitive_relative_path(&file.to_string_lossy())
        || is_sensitive_relative_path(&target.to_string_lossy())
    {
        return err_json(StatusCode::FORBIDDEN, "禁止存取敏感檔案");
    }
    let Ok(meta) = std::fs::metadata(&target) else {
        return err_json(StatusCode::NOT_FOUND, "找不到目標檔案");
    };
    if !meta.is_file() {
        return err_json(StatusCode::NOT_FOUND, "目標不是檔案");
    }
    let Ok(bytes) = tokio::fs::read(&target).await else {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "讀取檔案失敗");
    };
    let mut headers = HeaderMap::new();
    headers.insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    if let Some(mime) = get_image_mime_type(&file.to_string_lossy()) {
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    } else {
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        let fname = file
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .replace('"', "_");
        if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{fname}\"")) {
            headers.insert(header::CONTENT_DISPOSITION, cd);
        }
    }
    (StatusCode::OK, headers, bytes).into_response()
}

async fn handle_clipboard_files(
    ConnectInfo(remote_addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    if !is_direct_local_request(&headers, remote_addr) {
        return err_json(StatusCode::FORBIDDEN, "僅限本機連線讀取剪貼簿檔案");
    }
    match read_local_clipboard_files().await {
        Ok(files) => Json(json!({ "files": files })).into_response(),
        Err(e) => err_json(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn handle_uploads_temp(
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let sanitize = |raw: &str| -> String {
        let base = Path::new(raw)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("attachment");
        let clean: String = base
            .chars()
            .map(|c| {
                if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                    || (c as u32) < 0x20
                {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let trimmed = clean.trim();
        if trimmed.is_empty() {
            "attachment".to_string()
        } else {
            trimmed.to_string()
        }
    };

    if !ct.to_ascii_lowercase().starts_with("application/json") {
        if body.len() > 100 * 1024 * 1024 {
            return err_json(StatusCode::PAYLOAD_TOO_LARGE, "檔案超過 100 MB 上限");
        }
        let raw_name = q.get("name").map(|s| s.as_str()).unwrap_or("attachment");
        let safe_name = sanitize(raw_name);
        let req_mime = q.get("mimeType").map(|s| s.trim()).unwrap_or("");
        let mime_type = if !req_mime.is_empty() && req_mime != "application/octet-stream" {
            req_mime.to_string()
        } else {
            mime_type_for_path(&safe_name)
        };
        let mut rnd = [0u8; 6];
        rand::thread_rng().fill_bytes(&mut rnd);
        let dir = std::env::temp_dir()
            .join("tavcode-uploads")
            .join(hex::encode(rnd));
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return err_json(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        let file_path = dir.join(&safe_name);
        if let Err(e) = tokio::fs::write(&file_path, &body).await {
            return err_json(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        return Json(json!({
            "files": [{
                "name": safe_name,
                "mimeType": mime_type,
                "path": file_path.to_string_lossy(),
            }]
        }))
        .into_response();
    }

    let Ok(val) = serde_json::from_slice::<Value>(&body) else {
        return err_json(StatusCode::BAD_REQUEST, "無效的 JSON 上傳資料");
    };
    let items: Vec<Value> = if let Some(arr) = val.get("files").and_then(|v| v.as_array()) {
        arr.clone()
    } else if val.get("dataUrl").is_some() {
        vec![val]
    } else {
        return err_json(StatusCode::BAD_REQUEST, "缺少上傳檔案資料");
    };

    let mut saved = Vec::new();
    for item in items {
        let Some(data_url) = item.get("dataUrl").and_then(|v| v.as_str()) else {
            continue;
        };
        let b64 = data_url.split_once(',').map(|(_, d)| d).unwrap_or(data_url);
        let Ok(bytes) = STANDARD.decode(b64) else {
            continue;
        };
        let raw_name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("attachment");
        let safe_name = sanitize(raw_name);
        let mut rnd = [0u8; 6];
        rand::thread_rng().fill_bytes(&mut rnd);
        let dir = std::env::temp_dir()
            .join("tavcode-uploads")
            .join(hex::encode(rnd));
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join(&safe_name);
        if tokio::fs::write(&file_path, &bytes).await.is_ok() {
            let req_mime = item.get("mimeType").and_then(|v| v.as_str()).unwrap_or("");
            let mime_type = if !req_mime.is_empty() && req_mime != "application/octet-stream" {
                req_mime.to_string()
            } else {
                mime_type_for_path(&safe_name)
            };
            saved.push(json!({
                "name": safe_name,
                "mimeType": mime_type,
                "path": file_path.to_string_lossy(),
            }));
        }
    }
    Json(json!({ "files": saved })).into_response()
}

async fn handle_voice_transcribe(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    let audio_b64 = body
        .get("audioBase64")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if audio_b64.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "缺少音訊資料");
    }
    let mime = body
        .get("mimeType")
        .and_then(|v| v.as_str())
        .unwrap_or("audio/webm");
    let allow_empty = body
        .get("allowEmpty")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let settings = state.store.get_app_settings();
    let api_key = state.store.get_voice_api_key();
    match transcribe_audio_with_gemini(
        &settings.voice_base_url,
        &api_key,
        &settings.voice_model,
        &settings.voice_thinking_level,
        &settings.voice_prompt,
        audio_b64,
        mime,
        allow_empty,
    )
    .await
    {
        Ok(text) => Json(json!({ "text": text })).into_response(),
        Err(e) => err_json(StatusCode::BAD_GATEWAY, e),
    }
}

async fn handle_get_usage(State(state): State<Arc<AppState>>) -> Response {
    Json(state.usage.list_cached()).into_response()
}

#[derive(Deserialize)]
struct RefreshUsageQuery {
    /// Set when a view opened, rather than a person asking for new numbers.
    #[serde(default)]
    automatic: bool,
}

async fn handle_refresh_usage(
    State(state): State<Arc<AppState>>,
    Query(query): Query<RefreshUsageQuery>,
) -> Response {
    let usage = if query.automatic {
        state.usage.refresh_older_than(crate::usage::WATCHED_AGE).await
    } else {
        state.usage.refresh_all().await
    };
    Json(usage).into_response()
}

#[derive(Deserialize)]
struct TokenUsageQuery {
    days: Option<u32>,
}

async fn handle_get_token_usage(
    State(state): State<Arc<AppState>>,
    Query(query): Query<TokenUsageQuery>,
) -> Response {
    Json(state.tokens.report(query.days.unwrap_or(30))).into_response()
}

async fn handle_refresh_token_usage(
    State(state): State<Arc<AppState>>,
    Query(query): Query<TokenUsageQuery>,
) -> Response {
    let tokens = state.tokens.clone();
    tokens.update_prices().await;
    let report = tokio::task::spawn_blocking(move || {
        tokens.scan();
        tokens.report(query.days.unwrap_or(30))
    });
    match report.await {
        Ok(report) => Json(report).into_response(),
        Err(e) => err_json(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn handle_list_processes(State(state): State<Arc<AppState>>) -> Response {
    state.tracker.scan().await;
    Json(state.tracker.list()).into_response()
}

async fn handle_kill_orphans(State(state): State<Arc<AppState>>) -> Response {
    let (killed, ids) = state.tracker.kill_all_orphans().await;
    Json(json!({ "killed": killed, "ids": ids })).into_response()
}

async fn handle_kill_process(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if state.tracker.kill_by_id(&id).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_json(StatusCode::NOT_FOUND, "Tracked process not found")
    }
}

async fn handle_list_peers(State(state): State<Arc<AppState>>) -> Response {
    Json(json!({
        "local": state.peers.get_local_environment().await,
        "peers": state.peers.list_peers(),
    }))
    .into_response()
}

async fn handle_create_pair_code(State(state): State<Arc<AppState>>) -> Response {
    Json(state.peers.create_pairing_bundle().await).into_response()
}

async fn handle_redeem_pair_code(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    let code = body
        .get("pairingCode")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    match state.peers.redeem_pairing_code(code).await {
        Ok(mut redeemed) => {
            if body.get("mobile").and_then(Value::as_bool) == Some(true) {
                redeemed.token = state.peers.enroll_mobile();
                if redeemed.token.is_empty() {
                    return err_json(StatusCode::INTERNAL_SERVER_ERROR, "無法建立裝置授權");
                }
            }
            let cookie = format!(
                "{}={}; HttpOnly; SameSite=Lax; Path=/",
                SESSION_COOKIE_NAME, redeemed.token
            );
            let mut headers = HeaderMap::new();
            if let Ok(hv) = HeaderValue::from_str(&cookie) {
                headers.insert(header::SET_COOKIE, hv);
            }
            (StatusCode::OK, headers, Json(redeemed)).into_response()
        }
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn handle_confirm_peer(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    if state.peers.group().revoked.contains(id) {
        return err_json(StatusCode::FORBIDDEN, "裝置授權已撤銷");
    }
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let token = body.get("token").and_then(|v| v.as_str()).unwrap_or("");
    let urls: Vec<String> = body
        .get("urls")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    match state.peers.accept_peer(id, name, &urls, token) {
        Ok(()) => Json(json!({ "token": state.peers.issue_access(id) })).into_response(),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PeerReport {
    environment_id: String,
    parent_thread_id: String,
    report: SubagentReport,
}

/// A thread that was delegated to a paired device finished a run there.
async fn handle_peer_report(
    State(state): State<Arc<AppState>>,
    Json(body): Json<PeerReport>,
) -> Response {
    let Some(peer) = state.store.get_peer(&body.environment_id) else {
        return err_json(StatusCode::FORBIDDEN, "尚未配對的裝置");
    };
    match state.sessions.receive_remote_report(&peer.peer, &body.parent_thread_id, body.report).await {
        ReportReceipt::Accepted => Json(json!({ "ok": true })).into_response(),
        ReportReceipt::Gone => err_json(StatusCode::GONE, "原對話已刪除"),
        ReportReceipt::Unknown => err_json(StatusCode::CONFLICT, "原對話沒有委派這項工作"),
    }
}

#[derive(Deserialize)]
struct CollectReports {
    done: Vec<i64>,
}

/// A paired device picks up its reports itself.
async fn handle_collect_reports(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<CollectReports>,
) -> Response {
    let mut reports: Vec<PendingReport> = state.store.list_pending_reports();
    reports.retain(|r| r.target.environment_id == id);
    reports.retain(|r| {
        let done = body.done.contains(&r.id);
        if done {
            state.store.remove_pending_report(r.id);
        }
        !done
    });
    Json(reports).into_response()
}

async fn handle_leave_group(
    State(state): State<Arc<AppState>>, ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap, uri: Uri,
) -> Response {
    let token = extract_auth_token(&headers, &uri).unwrap_or_default();
    if let Some(id) = crate::peers::group::mobile_id(&state.store, &token) {
        state.peers.revoke_member(&id);
    } else if is_direct_local_request(&headers, addr) {
        state.peers.leave_group();
    } else {
        return err_json(StatusCode::FORBIDDEN, "僅能讓自己的裝置離開群組");
    }
    state.drop_revoked_clients();
    Json(json!({"ok": true})).into_response()
}

async fn handle_group(State(state): State<Arc<AppState>>) -> Response {
    let group = state.peers.group();
    Json(json!({
        "groupId": group.group_id,
        "mobiles": group.mobiles,
        "revoked": group.revoked,
        "computers": state.peers.list_peers(),
        "local": state.peers.get_local_environment_fast()
    })).into_response()
}

async fn handle_group_sync(
    State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri,
    Json(sync): Json<crate::peers::group::Sync>,
) -> Response {
    let token = extract_auth_token(&headers, &uri).unwrap_or_default();
    match state.peers.receive_group(sync, &token) {
        Some(grants) => {
            state.drop_revoked_clients();
            ([(header::CACHE_CONTROL, "no-store")], Json(grants)).into_response()
        }
        None => err_json(StatusCode::FORBIDDEN, "需要群組電腦授權"),
    }
}

async fn handle_revoke_member(
    State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>,
) -> Response {
    if state.peers.group().mobiles.contains(&id) {
        state.peers.revoke_member(&id);
    } else if state.peers.delete_peer(&id, true) {
        state.peers.revoke_member(&id);
    } else {
        return err_json(StatusCode::NOT_FOUND, "找不到裝置");
    }
    state.drop_revoked_clients();
    Json(json!({"ok":true})).into_response()
}

async fn handle_peer_connections(
    State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri,
) -> Response {
    let token = extract_auth_token(&headers, &uri).unwrap_or_default();
    let mobile = crate::peers::group::mobile_id(&state.store, &token);
    if let Some(id) = &mobile {
        let peers = state.store.list_peers();
        futures_util::future::join_all(peers.iter().map(|peer| async {
            let key = format!("mobileGrant:{}:{id}", peer.peer.id);
            if state.store.get_kv(&key, String::new()).is_empty() {
                if let Some(url) = state.peers.race_peer_health(peer).await.and_then(|p| p.active_url) {
                    if let Err(error) = state.peers.sync_group(peer, &url).await {
                        eprintln!("could not enroll mobile on {}: {}", peer.peer.id, error.without_url());
                    }
                }
            }
        })).await;
    }
    let list: Vec<Value> = state
        .store
        .list_peers()
        .into_iter()
        .filter_map(|p| {
            let grant = match &mobile {
                Some(id) => state.store.get_kv(&format!("mobileGrant:{}:{id}", p.peer.id), String::new()),
                None => client_grant(&p.token?, &p.peer.id),
            };
            if grant.is_empty() { return None; }
            Some(json!({
                "id": p.peer.id,
                "urls": p.peer.urls,
                "token": grant,
            }))
        })
        .collect();
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(list),
    )
        .into_response()
}

async fn handle_link_peer(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    let urls: Vec<String> = if let Some(arr) = body.get("urls").and_then(|v| v.as_array()) {
        arr.iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect()
    } else if let Some(u) = body.get("url").and_then(|v| v.as_str()) {
        vec![u.to_string()]
    } else {
        vec![]
    };
    let code = body
        .get("pairingCode")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let expected = body.get("expectedEnvironmentId").and_then(|v| v.as_str());
    let name = body.get("name").and_then(|v| v.as_str());
    match state
        .peers
        .link_remote_peer(urls, code, expected, name)
        .await
    {
        Ok(peer) => (StatusCode::CREATED, Json(peer)).into_response(),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn handle_delete_peer(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let notify = q.get("notify").map(String::as_str) != Some("0");
    if state.peers.delete_peer(&id, notify) {
        if notify { state.peers.revoke_member(&id); }
        state.drop_revoked_clients();
        Json(json!({ "ok": true })).into_response()
    } else {
        err_json(StatusCode::NOT_FOUND, "Peer not found")
    }
}

async fn handle_maintenance_stats(State(state): State<Arc<AppState>>) -> Response {
    Json(state.collect_maintenance_stats().await).into_response()
}

async fn handle_maintenance_cleanup(
    State(state): State<Arc<AppState>>,
    body: Option<Json<Value>>,
) -> Response {
    let val = body.map(|b| b.0).unwrap_or_else(|| json!({}));
    let close_idle = val
        .get("closeIdleAgents")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let clean_temp = val
        .get("cleanTempUploads")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let idle_closed = if close_idle {
        state.sessions.close_idle_sessions_now().await
    } else {
        0
    };
    let active_ids = state.sessions.get_active_thread_ids().await;
    let report = state
        .store
        .compact_all(&active_ids, active_ids.is_empty(), true);
    let configured_hours = state.store.get_app_settings().auto_clean_temp_uploads_hours;
    let (temp_removed, temp_bytes) = if clean_temp {
        let hrs = if configured_hours > 0 {
            configured_hours.min(1)
        } else {
            1
        };
        clean_expired_temp_uploads(hrs)
    } else {
        (0, 0)
    };
    let _ = state.sessions.clean_expired_merged_worktrees().await;
    let res = MaintenanceCleanupResult {
        before_db_bytes: report.before_db_bytes,
        after_db_bytes: report.after_db_bytes,
        reclaimed_bytes: report.reclaimed_bytes,
        events_removed: report.events_removed,
        events_compacted: report.events_compacted,
        images_stripped: report.images_stripped,
        temp_files_removed: temp_removed,
        temp_bytes_reclaimed: temp_bytes,
        idle_sessions_closed: idle_closed,
        stats: state.collect_maintenance_stats().await,
    };
    Json(res).into_response()
}

async fn handle_close_idle_agents(State(state): State<Arc<AppState>>) -> Response {
    let closed = state.sessions.close_idle_sessions_now().await;
    Json(json!({
        "closed": closed,
        "stats": state.collect_maintenance_stats().await,
    }))
    .into_response()
}

async fn handle_get_settings(State(state): State<Arc<AppState>>) -> Response {
    let mut val = serde_json::to_value(state.store.get_app_settings()).unwrap_or_else(|_| json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "tunnel".to_string(),
            serde_json::to_value(state.tunnel.get_status().await).unwrap_or(Value::Null),
        );
    }
    Json(val).into_response()
}

async fn handle_patch_settings(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(value) = body.get("agentIdleShutdownMinutes") {
        if !matches!(value.as_u64(), Some(0..=10080)) {
            return err_json(StatusCode::BAD_REQUEST, "閒置時間須為 0 到 10080 的整數（分鐘）");
        }
    }
    let updated = state.store.update_app_settings(&body);
    if body.get("agentIdleShutdownMinutes").is_some() {
        state.sessions.idle_changed.notify_one();
    }
    if body.get("tunnelEnabled").and_then(Value::as_bool) == Some(false) {
        state.tunnel.stop().await;
    }
    if body.get("lanEnabled").is_some() {
        state.sync_lan(state.peers.port()).await;
    }
    state.broadcast(&WsServerMessage::SettingsUpdated {
        settings: updated.clone(),
    });
    let mut val = serde_json::to_value(updated).unwrap_or_else(|_| json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "tunnel".to_string(),
            serde_json::to_value(state.tunnel.get_status().await).unwrap_or(Value::Null),
        );
    }
    Json(val).into_response()
}

async fn handle_tunnel_restart(State(state): State<Arc<AppState>>) -> Response {
    Json(state.tunnel.restart().await).into_response()
}

async fn handle_shutdown(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote_addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !is_direct_local_request(&headers, remote_addr) {
        return err_json(
            StatusCode::FORBIDDEN,
            "Shutdown is only allowed from localhost",
        );
    }
    // No new work may start between the idle check and closing admission.
    let pending = state.pending_writes.lock();
    if q.get("forUpdate").map(|s| s.as_str()) == Some("1") {
        let has_active = [
            ThreadStatus::Running,
            ThreadStatus::WaitingSubagent,
            ThreadStatus::NeedsApproval,
        ]
        .iter()
        .any(|&st| {
            !state
                .store
                .list_threads(&ThreadListFilter {
                    status: Some(st),
                    limit: Some(1),
                    ..Default::default()
                })
                .is_empty()
        });
        if *pending > 0 || has_active {
            return err_json(StatusCode::CONFLICT, "工作進行中");
        }
    }
    state.stopping.store(true, Ordering::SeqCst);
    let st = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        st.shutdown_notify.notify_waiters();
    });
    Json(json!({ "ok": true })).into_response()
}

fn child_folder(parent: &Path, name: &str) -> Option<PathBuf> {
    if !parent.is_absolute() || name.trim().is_empty() || name.ends_with(['.', ' '])
        || name.contains(['/', '\\', ':', '\0']) || name.starts_with('$')
    {
        return None;
    }
    Some(parent.join(name))
}

async fn handle_create_folder(Json(body): Json<Value>) -> Response {
    let parent = Path::new(body["parent"].as_str().unwrap_or_default());
    let name = body["name"].as_str().unwrap_or_default();
    let Some(path) = child_folder(parent, name) else {
        return err_json(StatusCode::BAD_REQUEST, "請輸入單一資料夾名稱");
    };
    match tokio::fs::create_dir(&path).await {
        Ok(()) => handle_fs_browse(Query(HashMap::from([
            ("dir".into(), path.to_string_lossy().into_owned()),
            ("strict".into(), "true".into()),
        ]))).await,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists =>
            err_json(StatusCode::CONFLICT, "已有同名檔案或資料夾"),
        Err(e) => err_json(StatusCode::BAD_REQUEST, format!("無法新增資料夾：{e}")),
    }
}

#[tokio::test]
async fn create_only_one_new_child() {
    let temp = tempfile::tempdir().unwrap();
    let request = |name: &str| Json(json!({"parent": temp.path(), "name": name}));
    for invalid in ["", ".", "..", "../escape", r"a\b", "a/b", "D:other"] {
        assert_eq!(handle_create_folder(request(invalid)).await.status(), StatusCode::BAD_REQUEST);
    }
    assert_eq!(handle_create_folder(request("新專案")).await.status(), StatusCode::OK);
    assert!(temp.path().join("新專案").is_dir());
    assert_eq!(handle_create_folder(request("新專案")).await.status(), StatusCode::CONFLICT);
}

async fn handle_fs_browse(Query(q): Query<HashMap<String, String>>) -> Response {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    // Paths copied from the file explorer come in quotes.
    let raw_dir = q.get("dir").map(|s| s.trim().trim_matches('"')).unwrap_or("");
    let mut target = if raw_dir.is_empty() {
        home.clone()
    } else {
        PathBuf::from(crate::project_paths::expand_shell_path(raw_dir))
    };
    if !target.is_dir() {
        // Someone who typed a path wants to know, not to end up somewhere else.
        if q.get("strict").is_some_and(|v| v == "true") {
            return err_json(StatusCode::NOT_FOUND, "找不到這個資料夾");
        }
        target = home.clone();
    }
    let parent = target.parent().map(|p| p.to_string_lossy().into_owned());
    let mut roots = vec![home.to_string_lossy().into_owned()];
    #[cfg(windows)]
    {
        for letter in 'A'..='Z' {
            let drive = format!("{letter}:\\");
            if Path::new(&drive).exists() && !roots.contains(&drive) {
                roots.push(drive);
            }
        }
    }
    #[cfg(not(windows))]
    {
        if !roots.contains(&"/".to_string()) {
            roots.push("/".to_string());
        }
    }

    let mut entries = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&target) {
        for e in rd.flatten() {
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name == "." || name == ".." || name.starts_with('$') {
                continue;
            }
            entries.push(json!({
                "name": name,
                "path": e.path().to_string_lossy(),
            }));
        }
    }
    entries.sort_by(|a, b| {
        let an = a
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase();
        let bn = b
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase();
        an.cmp(&bn)
    });

    Json(json!({
        "dir": target.to_string_lossy(),
        "parent": parent,
        "roots": roots,
        "entries": entries,
    }))
    .into_response()
}

async fn handle_media(Query(q): Query<HashMap<String, String>>) -> Response {
    let raw = q.get("path").map(|s| s.as_str()).unwrap_or("");
    let Some(local_path) = normalize_local_file_path(raw) else {
        return err_json(
            StatusCode::BAD_REQUEST,
            "Valid absolute image path is required",
        );
    };
    if get_image_mime_type(&local_path).is_none() {
        return err_json(StatusCode::FORBIDDEN, "Only image files are supported");
    }
    send_local_file(Path::new(&local_path)).await
}

async fn handle_list_themes(State(state): State<Arc<AppState>>) -> Response {
    Json(state.themes.list()).into_response()
}

#[derive(Deserialize)]
struct HtmlPreviewRequest {
    html: String,
    width: Option<u64>,
    scale: Option<f64>,
    #[serde(default)]
    dark: bool,
    /// Set for a file of the user's. Leave out for a page an agent rendered.
    #[serde(default)]
    plain: bool,
}

/// Pictures of web pages, for the native app, which has no browser of its own.
async fn handle_html_preview(Json(body): Json<HtmlPreviewRequest>) -> Response {
    let page = crate::html_preview::PageOptions {
        width: body.width.unwrap_or(728),
        dark: body.dark,
        scale: body.scale.unwrap_or(1.0),
        max_height: 8000,
        plain: body.plain,
    };
    match crate::html_preview::render_page(&body.html, page).await {
        Ok(shot) => Json(json!({
            "png": shot.png_base64,
            "document": (!body.plain)
                .then(|| crate::html_preview::themed_document(&body.html, body.dark)),
        }))
        .into_response(),
        Err(e) => err_json(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn handle_import_theme(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    let payload = body.get("theme").unwrap_or(&body);
    let id_override = body.get("id").and_then(|v| v.as_str());
    match state.themes.import_theme(payload, id_override) {
        Ok(rec) => (StatusCode::CREATED, Json(rec)).into_response(),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

async fn handle_delete_theme(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.themes.remove(&id) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => err_json(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn handle_static_fallback(
    State(state): State<Arc<AppState>>,
    uri: Uri,
) -> Response {
    let req_path = uri.path();
    if req_path.starts_with("/api/") || req_path == "/mcp" {
        return err_json(StatusCode::NOT_FOUND, "Not found");
    }
    let Some(ref dist_dir) = state.web_dist_dir else {
        return (StatusCode::NOT_FOUND, "Web UI not built yet").into_response();
    };
    if !dist_dir.is_dir() {
        return (StatusCode::NOT_FOUND, "Web UI not built yet").into_response();
    }
    let Ok(canon_dist) = std::fs::canonicalize(dist_dir) else {
        return (StatusCode::NOT_FOUND, "Web UI not built yet").into_response();
    };
    let rel = req_path.trim_start_matches('/');
    let candidate = if rel.is_empty() {
        canon_dist.join("index.html")
    } else {
        canon_dist.join(rel)
    };
    let target = match std::fs::canonicalize(&candidate) {
        Ok(c) if c.starts_with(&canon_dist) && c.is_file() => c,
        _ => match std::fs::canonicalize(canon_dist.join("index.html")) {
            Ok(idx) if idx.starts_with(&canon_dist) && idx.is_file() => idx,
            _ => return (StatusCode::NOT_FOUND, "Web UI not built yet").into_response(),
        },
    };
    let Ok(bytes) = tokio::fs::read(&target).await else {
        return (StatusCode::NOT_FOUND, "Web UI not built yet").into_response();
    };
    let mime = mime_type_for_path(&target.to_string_lossy());
    let base = target.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let cache = if matches!(base, "index.html" | "sw.js" | "manifest.json") {
        "no-cache, no-store, must-revalidate"
    } else if target.to_string_lossy().contains("assets") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let mut headers = HeaderMap::new();
    if let Ok(hv) = HeaderValue::from_str(&mime) {
        headers.insert(header::CONTENT_TYPE, hv);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    (StatusCode::OK, headers, Body::from(bytes)).into_response()
}

// -------------------- WebSocket --------------------

async fn handle_ws(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote_addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    uri: Uri,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !is_authorized_request(&headers, &uri, remote_addr, &state.store) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let explicit_subs = q.get("subscriptions").map(|s| s.as_str()) == Some("explicit");
    let last_event_seq = q.get("lastEventSeq").and_then(|s| s.parse::<i64>().ok());
    let token = extract_auth_token(&headers, &uri).filter(|token| {
        token.starts_with("mobile_")
            || (!is_direct_local_request(&headers, remote_addr) && state.store.get_app_settings().remote_auth_enabled)
    });
    let lan = !is_loopback_ip(remote_addr.ip());
    ws.on_upgrade(move |socket| {
        ws_connection_loop(socket, state, explicit_subs, last_event_seq, token, lan)
    })
}

async fn ws_connection_loop(
    socket: WebSocket,
    state: Arc<AppState>,
    explicit_subscriptions: bool,
    last_event_seq: Option<i64>,
    token: Option<String>,
    lan: bool,
) {
    let revoked = Arc::new(tokio::sync::Notify::new());
    let client_id = state.next_ws_id.fetch_add(1, Ordering::Relaxed) as u64;
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    {
        state.ws_clients.lock().insert(
            client_id,
            WsClientEntry {
                tx: tx.clone(),
                subscribed_threads: HashSet::new(),
                explicit_subscriptions,
                token,
                revoked: revoked.clone(),
                lan,
            },
        );
    }

    let env = state.peers.get_local_environment().await;
    let hello = WsServerMessage::Hello {
        environment_id: env.id,
        environment_name: env.name,
        version: DAEMON_VERSION.to_string(),
        supports_thread_resync: Some(true),
    };
    if let Ok(s) = serde_json::to_string(&hello) {
        let _ = tx.send(s);
    }

    if let Some(after_seq) = last_event_seq.filter(|&n| n >= 0) {
        for ev in state.store.get_events_since(after_seq) {
            if let Ok(s) = serde_json::to_string(&WsServerMessage::ThreadEvent { event: ev }) {
                let _ = tx.send(s);
            }
        }
    }

    let (mut ws_sink, mut ws_stream) = socket.split();
    let send_task = tokio::spawn(async move {
        while let Some(text) = rx.recv().await {
            if ws_sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    loop {
        let msg = tokio::select! {
            _ = revoked.notified() => break,
            next = ws_stream.next() => match next {
                Some(Ok(msg)) => msg,
                _ => break,
            },
        };
        match msg {
            Message::Text(text) => {
                let Ok(client_msg) = serde_json::from_str::<WsClientMessage>(&text) else {
                    continue;
                };
                match client_msg {
                    WsClientMessage::Ping => {
                        if let Ok(s) = serde_json::to_string(&WsServerMessage::Pong) {
                            let _ = tx.send(s);
                        }
                    }
                    WsClientMessage::SubscribeThread {
                        thread_id,
                        after_seq,
                    } => {
                        if thread_id.is_empty() {
                            continue;
                        }
                        {
                            if let Some(entry) = state.ws_clients.lock().get_mut(&client_id) {
                                entry.subscribed_threads.insert(thread_id.clone());
                            }
                        }
                        if let Some(after) = after_seq {
                            let limit = if explicit_subscriptions { 1001 } else { 1000 };
                            let missed = state.store.get_thread_events(&thread_id, after, limit, 0);
                            if missed.len() > 1000 {
                                if let Some(entry) = state.ws_clients.lock().get_mut(&client_id) {
                                    entry.subscribed_threads.remove(&thread_id);
                                }
                                if let Ok(s) = serde_json::to_string(&WsServerMessage::ThreadResync {
                                    thread_id: thread_id.clone(),
                                }) {
                                    let _ = tx.send(s);
                                }
                                continue;
                            }
                            for ev in missed {
                                if let Ok(s) =
                                    serde_json::to_string(&WsServerMessage::ThreadEvent { event: ev })
                                {
                                    let _ = tx.send(s);
                                }
                            }
                        }
                        for live_ev in state.sessions.get_live_turn_events(&thread_id).await {
                            if let Ok(s) =
                                serde_json::to_string(&WsServerMessage::ThreadEvent { event: live_ev })
                            {
                                let _ = tx.send(s);
                            }
                        }
                    }
                    WsClientMessage::UnsubscribeThread { thread_id } => {
                        if let Some(entry) = state.ws_clients.lock().get_mut(&client_id) {
                            entry.subscribed_threads.remove(&thread_id);
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    state.ws_clients.lock().remove(&client_id);
    send_task.abort();
}

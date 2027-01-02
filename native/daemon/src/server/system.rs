use super::*;

pub(super) async fn handle_health(State(state): State<Arc<AppState>>) -> Response {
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

pub(super) async fn handle_bootstrap(State(state): State<Arc<AppState>>) -> Response {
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

pub(super) async fn handle_list_processes(State(state): State<Arc<AppState>>) -> Response {
    state.tracker.scan().await;
    Json(state.tracker.list()).into_response()
}

pub(super) async fn handle_kill_orphans(State(state): State<Arc<AppState>>) -> Response {
    let (killed, ids) = state.tracker.kill_all_orphans().await;
    Json(json!({ "killed": killed, "ids": ids })).into_response()
}

pub(super) async fn handle_kill_process(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if state.tracker.kill_by_id(&id).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_json(StatusCode::NOT_FOUND, "Tracked process not found")
    }
}

pub(super) async fn handle_maintenance_stats(State(state): State<Arc<AppState>>) -> Response {
    Json(state.collect_maintenance_stats().await).into_response()
}

pub(super) async fn handle_maintenance_cleanup(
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

pub(super) async fn handle_close_idle_agents(State(state): State<Arc<AppState>>) -> Response {
    let closed = state.sessions.close_idle_sessions_now().await;
    Json(json!({
        "closed": closed,
        "stats": state.collect_maintenance_stats().await,
    }))
    .into_response()
}

pub(super) async fn handle_get_settings(State(state): State<Arc<AppState>>) -> Response {
    let mut val = serde_json::to_value(state.store.get_app_settings()).unwrap_or_else(|_| json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "tunnel".to_string(),
            serde_json::to_value(state.tunnel.get_status().await).unwrap_or(Value::Null),
        );
    }
    Json(val).into_response()
}

pub(super) async fn handle_patch_settings(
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

pub(super) async fn handle_tunnel_restart(State(state): State<Arc<AppState>>) -> Response {
    Json(state.tunnel.restart().await).into_response()
}

pub(super) async fn handle_shutdown(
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

pub(super) async fn handle_list_themes(State(state): State<Arc<AppState>>) -> Response {
    Json(state.themes.list()).into_response()
}

pub(super) async fn handle_import_theme(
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

pub(super) async fn handle_delete_theme(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.themes.remove(&id) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => err_json(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

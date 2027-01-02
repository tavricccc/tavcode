use super::*;

pub(super) fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host.parse().is_ok_and(is_loopback_ip)
}

pub(super) fn build_router(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::very_permissive();

    let api_router = Router::new()
        .route("/mcp", post(handle_mcp))
        .route("/ws", get(handle_ws))
        .route("/api/push/key", get(handle_push_key))
        .route("/api/push", post(handle_push_post))
        .route("/api/push/relay", post(handle_push_relay))
        .route("/api/health", get(handle_health))
        .route("/api/bootstrap", get(handle_bootstrap))
        .route("/api/projects", post(handle_create_project))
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
        .layer(middleware::from_fn_with_state(state.clone(), compat::filter_drivers_middleware))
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

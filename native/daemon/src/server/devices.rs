use super::*;

pub(super) async fn handle_list_peers(State(state): State<Arc<AppState>>) -> Response {
    Json(json!({
        "local": state.peers.get_local_environment().await,
        "peers": state.peers.list_peers(),
    }))
    .into_response()
}

pub(super) async fn handle_create_pair_code(State(state): State<Arc<AppState>>) -> Response {
    Json(state.peers.create_pairing_bundle().await).into_response()
}

pub(super) async fn handle_redeem_pair_code(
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

pub(super) async fn handle_confirm_peer(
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
pub(crate) struct PeerReport {
    pub(super) environment_id: String,
    pub(super) parent_thread_id: String,
    pub(super) report: SubagentReport,
}

/// A thread that was delegated to a paired device finished a run there.
pub(super) async fn handle_peer_report(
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
pub(crate) struct CollectReports {
    pub(super) done: Vec<i64>,
}

/// A paired device picks up its reports itself.
pub(super) async fn handle_collect_reports(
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

pub(super) async fn handle_leave_group(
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

pub(super) async fn handle_group(State(state): State<Arc<AppState>>) -> Response {
    let group = state.peers.group();
    Json(json!({
        "groupId": group.group_id,
        "mobiles": group.mobiles,
        "revoked": group.revoked,
        "computers": state.peers.list_peers(),
        "local": state.peers.get_local_environment_fast()
    })).into_response()
}

pub(super) async fn handle_group_sync(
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

pub(super) async fn handle_revoke_member(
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

pub(super) async fn handle_peer_connections(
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

pub(super) async fn handle_link_peer(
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

pub(super) async fn handle_delete_peer(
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

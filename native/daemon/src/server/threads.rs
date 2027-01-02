use super::*;

pub(super) async fn handle_list_threads(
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

pub(super) async fn handle_search_threads(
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

pub(super) async fn handle_get_thread(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.store.get_thread(&id) {
        Some(t) => Json(t).into_response(),
        None => err_json(StatusCode::NOT_FOUND, "Thread not found"),
    }
}

pub(super) async fn handle_create_thread(
    State(state): State<Arc<AppState>>,
    Json(input): Json<CreateThreadInput>,
) -> Response {
    if let Some(ref env_id) = input.environment_id {
        if env_id != &state.store.get_environment_id() {
            return err_json(StatusCode::CONFLICT, "執行裝置不符");
        }
    }
    match state.sessions.create_thread(input, None).await {
        Ok(thread) => (StatusCode::CREATED, Json(thread)).into_response(),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

pub(super) async fn handle_patch_thread(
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
        Ok(Some(t)) => Json(t).into_response(),
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Thread not found"),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

pub(super) async fn handle_delete_thread(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if state.sessions.delete_thread(&id).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_json(StatusCode::NOT_FOUND, "Thread not found")
    }
}

pub(super) async fn handle_change_queue(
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

pub(super) async fn handle_change_recovery(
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

pub(super) async fn handle_withdraw_queued(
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

pub(super) async fn handle_queue_auto_resume(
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

pub(super) async fn handle_cancel_auto_resume(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.sessions.cancel_auto_resume(&id) {
        Some(t) => Json(t).into_response(),
        None => err_json(StatusCode::NOT_FOUND, "Thread not found"),
    }
}

pub(super) async fn handle_remove_auto_resume_item(
    State(state): State<Arc<AppState>>,
    AxumPath((id, item_id)): AxumPath<(String, String)>,
) -> Response {
    match state.sessions.remove_auto_resume_item(&id, &item_id) {
        Some(t) => Json(t).into_response(),
        None => err_json(StatusCode::CONFLICT, "訊息已送出或已移除，無法撤回"),
    }
}

/// Reads the quota a conversation waits for and acts on it at once.
pub(super) async fn handle_check_auto_resume(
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

pub(super) async fn handle_trigger_auto_resume_now(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.sessions.trigger_auto_resume_now(&id).await {
        Ok(Some(t)) => Json(t).into_response(),
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Thread not found"),
        Err(e) => err_json(StatusCode::CONFLICT, e),
    }
}

pub(super) async fn handle_thread_history(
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
    let reach = q.get("reach").and_then(|raw| raw.parse::<i64>().ok());
    let Some(json_bytes) = state.store.get_thread_page_json(&id, before, reach, &live) else {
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

pub(super) async fn handle_thread_events(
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

pub(super) async fn handle_send_message(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<SendMessageInput>,
) -> Response {
    match state.sessions.send_message(&id, input).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

pub(super) async fn handle_stop_thread(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.sessions.stop_session(&id, "使用者手動停止").await {
        Some(t) => Json(t).into_response(),
        None => err_json(StatusCode::NOT_FOUND, "Thread not found"),
    }
}

pub(super) async fn handle_stop_background_task(
    State(state): State<Arc<AppState>>,
    AxumPath((id, task_id)): AxumPath<(String, String)>,
) -> Response {
    match state.sessions.stop_background_task(&id, &task_id).await {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => err_json(StatusCode::CONFLICT, "背景工作已結束"),
        Err(e) => err_json(StatusCode::BAD_GATEWAY, e),
    }
}

pub(super) async fn handle_answer_form(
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

pub(super) async fn handle_approve(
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

pub(super) async fn handle_submit_secret(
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

pub(super) async fn handle_organize_thread(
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

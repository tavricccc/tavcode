use super::*;

pub(super) async fn handle_list_instances(State(state): State<Arc<AppState>>) -> Response {
    Json(state.instances.list()).into_response()
}

pub(super) async fn handle_create_instance(
    State(state): State<Arc<AppState>>,
    Json(input): Json<CreateInstanceInput>,
) -> Response {
    match state.instances.create(input) {
        Ok(created) => (StatusCode::CREATED, Json(created)).into_response(),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e),
    }
}

pub(super) async fn handle_update_instance(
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

pub(super) async fn handle_delete_instance(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if state.instances.remove(&id) {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_json(StatusCode::NOT_FOUND, "Instance not found")
    }
}

pub(super) async fn handle_discover_models(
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

pub(super) async fn handle_login_instance(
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

pub(super) async fn handle_refresh_instance(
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

pub(super) async fn handle_instance_storage(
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

pub(super) async fn handle_list_tools(State(state): State<Arc<AppState>>) -> Response {
    list_tools(&state).await
}

pub(super) async fn handle_install_tool(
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
pub(crate) struct UpdateRuntimeQuery {
    /// Also install Node.js when the host lacks a suitable one.
    #[serde(default)]
    install_node: bool,
    /// Return at once instead of when the install ends; progress is in the runtime list.
    #[serde(default)]
    pub(super) background: bool,
}

pub(super) async fn handle_list_runtimes(State(state): State<Arc<AppState>>) -> Response {
    Json(state.runtimes.list()).into_response()
}

pub(super) async fn handle_check_runtime(
    State(state): State<Arc<AppState>>,
    AxumPath(driver): AxumPath<String>,
) -> Response {
    let Some(d) = DriverKind::from_str_opt(&driver) else {
        return err_json(StatusCode::BAD_REQUEST, format!("Unknown driver: {driver}"));
    };
    Json(state.runtimes.check(d).await).into_response()
}

pub(super) async fn handle_update_runtime(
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

pub(super) async fn handle_patch_runtime(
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

pub(super) async fn handle_get_usage(State(state): State<Arc<AppState>>) -> Response {
    Json(state.usage.list_cached()).into_response()
}

#[derive(Deserialize)]
pub(crate) struct RefreshUsageQuery {
    /// Set when a view opened, rather than a person asking for new numbers.
    #[serde(default)]
    automatic: bool,
}

pub(super) async fn handle_refresh_usage(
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
pub(crate) struct TokenUsageQuery {
    days: Option<u32>,
}

pub(super) async fn handle_get_token_usage(
    State(state): State<Arc<AppState>>,
    Query(query): Query<TokenUsageQuery>,
) -> Response {
    Json(state.tokens.report(query.days.unwrap_or(30))).into_response()
}

pub(super) async fn handle_refresh_token_usage(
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

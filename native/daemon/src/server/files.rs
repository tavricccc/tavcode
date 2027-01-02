use super::*;

pub(super) async fn handle_thread_diff(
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

pub(super) async fn handle_thread_diff_file(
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

pub(super) async fn handle_thread_files(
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

pub(super) async fn handle_thread_file_preview(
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

pub(super) async fn handle_thread_entry(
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

pub(super) async fn handle_thread_message_entry(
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

pub(super) async fn handle_thread_file_raw(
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

pub(super) async fn handle_thread_message_file(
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

pub(super) async fn handle_clipboard_files(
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

pub(super) async fn handle_uploads_temp(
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

pub(super) async fn handle_voice_transcribe(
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

fn child_folder(parent: &Path, name: &str) -> Option<PathBuf> {
    if !parent.is_absolute() || name.trim().is_empty() || name.ends_with(['.', ' '])
        || name.contains(['/', '\\', ':', '\0']) || name.starts_with('$')
    {
        return None;
    }
    Some(parent.join(name))
}

pub(super) async fn handle_create_folder(Json(body): Json<Value>) -> Response {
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

#[derive(Deserialize)]
pub(super) struct CreateProjectRequest {
    path: String,
}

fn register_project(store: &DaemonStore, raw_path: &str) -> Result<Project, (StatusCode, &'static str)> {
    let raw = raw_path.trim().trim_matches('"');
    if raw.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "path is required"));
    }
    let expanded = crate::project_paths::expand_shell_path(raw);
    if !Path::new(&expanded).is_dir() {
        return Err((StatusCode::NOT_FOUND, "找不到這個資料夾"));
    }
    let env_id = store.get_environment_id();
    Ok(store.ensure_project_for_cwd(&env_id, &expanded))
}

pub(super) async fn handle_create_project(
    State(state): State<Arc<AppState>>,
    Json(body): Json<CreateProjectRequest>,
) -> Response {
    let mut project = match register_project(&state.store, &body.path) {
        Ok(project) => project,
        Err((status, msg)) => return err_json(status, msg),
    };
    if let Some(ident) = state.git.identify_project(&project.path).await {
        project.name = ident.name;
        project.repo_key = Some(ident.repo_key);
    }
    Json(project).into_response()
}

#[test]
fn register_project_requires_an_existing_folder() {
    let temp = tempfile::tempdir().unwrap();
    let store = DaemonStore::open(&temp.path().join("daemon.db")).unwrap();
    assert_eq!(register_project(&store, "   ").unwrap_err().0, StatusCode::BAD_REQUEST);
    let missing = temp.path().join("does-not-exist");
    assert_eq!(
        register_project(&store, &missing.to_string_lossy()).unwrap_err().0,
        StatusCode::NOT_FOUND,
    );
    let project_dir = temp.path().join("repo");
    std::fs::create_dir(&project_dir).unwrap();
    let first = register_project(&store, &project_dir.to_string_lossy()).unwrap();
    let second = register_project(&store, &project_dir.to_string_lossy()).unwrap();
    assert_eq!(first.id, second.id);
    assert_eq!(first.name, "repo");
}

pub(super) async fn handle_fs_browse(Query(q): Query<HashMap<String, String>>) -> Response {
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

pub(super) async fn handle_media(Query(q): Query<HashMap<String, String>>) -> Response {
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

#[derive(Deserialize)]
pub(crate) struct HtmlPreviewRequest {
    pub(super) html: String,
    width: Option<u64>,
    scale: Option<f64>,
    #[serde(default)]
    dark: bool,
    /// Set for a file of the user's. Leave out for a page an agent rendered.
    #[serde(default)]
    plain: bool,
}

/// Pictures of web pages, for the native app, which has no browser of its own.
pub(super) async fn handle_html_preview(Json(body): Json<HtmlPreviewRequest>) -> Response {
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

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tavcode_client_core::api::ApiClient;
use tavcode_client_core::file_ref::{PreviewCapabilities, RefKind, parse_file_ref, resolve_within_workspace};
use tavcode_client_core::protocol::{
    DriverKind, RuntimeMode, SendMessageInput, ThinkingLevel, ThreadEvent, WsClientMessage,
    WsServerMessage,
};
use tavcode_client_core::timeline::{build_timeline_blocks, merge_thread_event, TimelineBlock};
use tavcode_client_core::ws::{WsCommand, WsConnectionState, WsEvent, spawn_daemon_socket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn paired_socket_checks_identity_before_authorization_and_stops_on_rejection() {
    use std::time::Duration;
    use tavcode_client_core::ws::spawn_socket;
    for identity_matches in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let token = Some("test-credential".to_string());
        let api = ApiClient::new(&base, token.clone());
        let (_commands, mut events) = spawn_socket(
            &tokio::runtime::Handle::current(),
            base,
            token,
            Some((api, "expected".into())),
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            let id = if identity_matches { "expected" } else { "other" };
            let health = json!({"ok": true, "environmentId": id}).to_string();
            for (path, status, body) in [
                ("/api/health", "200 OK", health.as_str()),
                ("/api/peers", "401 Unauthorized", "{}"),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = String::new();
                while !request.ends_with("\r\n\r\n") {
                    request.push(stream.read_u8().await.unwrap() as char);
                }
                assert!(request.starts_with(&format!("GET {path} ")));
                assert_eq!(request.contains("test-credential"), path == "/api/peers");
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
                if !identity_matches {
                    break;
                }
            }
            assert!(matches!(events.recv().await, Some(WsEvent::State(WsConnectionState::Connecting))));
            assert!(matches!(events.recv().await, Some(WsEvent::PairingRejected)));
            assert!(events.recv().await.is_none());
        }).await.unwrap();
    }
}

#[tokio::test]
async fn rest_api_bootstrap_threads_and_files_roundtrip() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        for _ in 0..4 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            let first_line = req.lines().next().unwrap_or("");
            let body = if first_line.starts_with("GET /api/health") {
                json!({
                    "ok": true,
                    "pid": 1234,
                    "version": "0.2.0",
                    "environmentId": "env_local",
                    "supportsIdleShutdown": true
                })
                .to_string()
            } else if first_line.starts_with("GET /api/bootstrap") {
                json!({
                    "environment": { "id": "env_local", "name": "Workstation", "isLocal": true, "urls": [], "status": "online", "tunnelRunning": false },
                    "peers": [],
                    "settings": { "environmentName": "Workstation", "appearance": "light", "activeThemeId": "default" },
                    "instances": [],
                    "runtimes": [],
                    "threads": [],
                    "usage": [],
                    "processes": []
                })
                .to_string()
            } else if first_line.starts_with("GET /api/threads/thr_1/files") {
                json!([
                    { "name": "src", "path": "src", "isDirectory": true },
                    { "name": "Makefile", "path": "Makefile", "isDirectory": false, "size": 512 }
                ])
                .to_string()
            } else if first_line.starts_with("POST /api/threads/thr_1/messages") {
                json!({ "ok": true }).to_string()
            } else {
                "{}".to_string()
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        }
    });

    let client = ApiClient::new(format!("http://{addr}"), None);
    let health = client.health(None).await.unwrap();
    assert!(health.ok);
    assert_eq!(health.environment_id.as_deref(), Some("env_local"));
    assert_eq!(health.supports_idle_shutdown, Some(true));

    let snap = client.bootstrap(None).await.unwrap();
    assert_eq!(snap.environment.name, "Workstation");
    assert!(snap.environment.is_local);

    let files = client.list_files("thr_1", Some("src"), None).await.unwrap();
    assert_eq!(files.len(), 2);
    assert!(files[0].is_directory);
    assert_eq!(files[1].name, "Makefile");

    let send_res = client
        .send_message(
            "thr_1",
            &SendMessageInput {
                id: None,
                content: "hello".to_string(),
                expected_selection: None,
                attachments: None,
                model: Some("claude-sonnet-4-5".to_string()),
                thinking_level: Some(ThinkingLevel::Medium),
                runtime_mode: Some(RuntimeMode::AutoAcceptEdits),
                provider_instance_id: Some("inst_1".to_string()),
                mode: None,
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(send_res.get("ok").and_then(|v| v.as_bool()), Some(true));

    server.await.unwrap();
}

#[tokio::test]
async fn websocket_hello_subscribe_and_streaming_event() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();

        let hello = WsServerMessage::Hello {
            environment_id: "env_local".to_string(),
            environment_name: "Workstation".to_string(),
            version: "0.2.0".to_string(),
            supports_thread_resync: true,
        };
        ws.send(Message::Text(serde_json::to_string(&hello).unwrap().into()))
            .await
            .unwrap();

        if let Some(Ok(Message::Text(txt))) = ws.next().await {
            let cmd: WsClientMessage = serde_json::from_str(&txt).unwrap();
            match cmd {
                WsClientMessage::SubscribeThread { thread_id, after_seq } => {
                    assert_eq!(thread_id, "thr_abc");
                    assert_eq!(after_seq, Some(5));
                }
                _ => panic!("expected subscribe_thread"),
            }
        }

        let ev = ThreadEvent {
            seq: 0,
            id: "ev_delta".to_string(),
            thread_id: "thr_abc".to_string(),
            kind: "assistant_delta".to_string(),
            payload: [("content".to_string(), json!("Streaming native GPUI!"))]
                .into_iter()
                .collect(),
            created_at: "2026-12-29T00:00:00Z".to_string(),
        };
        let msg = WsServerMessage::ThreadEvent { event: ev };
        ws.send(Message::Text(serde_json::to_string(&msg).unwrap().into()))
            .await
            .unwrap();
    });

    let handle = tokio::runtime::Handle::current();
    let (cmd_tx, mut ev_rx) =
        spawn_daemon_socket(&handle, format!("http://{addr}"), None);
    cmd_tx
        .send(WsCommand::SubscribeThread {
            thread_id: "thr_abc".to_string(),
            after_seq: 5,
        })
        .unwrap();

    let mut saw_connected = false;
    let mut saw_delta = false;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline && !(saw_connected && saw_delta) {
        if let Ok(Some(ev)) = tokio::time::timeout(std::time::Duration::from_secs(2), ev_rx.recv()).await {
            match ev {
                WsEvent::State(WsConnectionState::Connected) => saw_connected = true,
                WsEvent::Message(WsServerMessage::ThreadEvent { event }) => {
                    if event.kind == "assistant_delta" {
                        saw_delta = true;
                    }
                }
                _ => {}
            }
        }
    }

    let _ = cmd_tx.send(WsCommand::Shutdown);
    assert!(saw_connected);
    assert!(saw_delta);
    server.await.unwrap();
}

#[test]
fn timeline_coalesces_deltas_and_groups_work() {
    let mut events = Vec::new();
    merge_thread_event(
        &mut events,
        ThreadEvent {
            seq: 1,
            id: "u1".to_string(),
            thread_id: "t1".to_string(),
            kind: "user_message".to_string(),
            payload: [("content".to_string(), json!("Check rate limit"))].into_iter().collect(),
            created_at: "2026-12-29T00:00:00Z".to_string(),
        },
    );
    merge_thread_event(
        &mut events,
        ThreadEvent {
            seq: 2,
            id: "tc1".to_string(),
            thread_id: "t1".to_string(),
            kind: "tool_call".to_string(),
            payload: [("name".to_string(), json!("read_file"))].into_iter().collect(),
            created_at: "2026-12-29T00:00:01Z".to_string(),
        },
    );
    merge_thread_event(
        &mut events,
        ThreadEvent {
            seq: 0,
            id: "d1".to_string(),
            thread_id: "t1".to_string(),
            kind: "assistant_delta".to_string(),
            payload: [("content".to_string(), json!("Hello "))].into_iter().collect(),
            created_at: "2026-12-29T00:00:02Z".to_string(),
        },
    );
    merge_thread_event(
        &mut events,
        ThreadEvent {
            seq: 0,
            id: "d2".to_string(),
            thread_id: "t1".to_string(),
            kind: "assistant_delta".to_string(),
            payload: [("content".to_string(), json!("world"))].into_iter().collect(),
            created_at: "2026-12-29T00:00:02Z".to_string(),
        },
    );
    assert_eq!(events.len(), 3);
    assert_eq!(
        events[2].payload.get("content").and_then(|v| v.as_str()),
        Some("Hello world")
    );

    let blocks = build_timeline_blocks(&events, true);
    assert_eq!(blocks.len(), 3);
    assert!(matches!(blocks[1], TimelineBlock::Work { .. }));
    let _ = DriverKind::Claude;
}

#[test]
fn quick_look_file_ref_and_policy_matrix() {
    let f = parse_file_ref("file:///C:/Users/tav/%E6%96%87%E4%BB%B6/notes.md#L12-L20", "").unwrap();
    assert_eq!(f.path, "C:/Users/tav/文件/notes.md");
    assert_eq!(f.line, Some(12));
    assert_eq!(f.end_line, Some(20));
    assert_eq!(f.kind, RefKind::File);

    let dir = parse_file_ref("docs/screenshots/", "").unwrap();
    assert_eq!(dir.kind, RefKind::Folder);

    assert!(resolve_within_workspace("C:/ws", "../../etc/passwd").is_none());
    let local_caps = PreviewCapabilities::for_target("env_1", Some("env_1"), false);
    assert!(local_caps.can_open_in_os && local_caps.can_reveal_in_explorer && !local_caps.can_download);
    let remote_caps = PreviewCapabilities::for_target("env_2", Some("env_1"), false);
    assert!(!remote_caps.can_open_in_os && !remote_caps.can_reveal_in_explorer && remote_caps.can_download);
}

#[tokio::test]
async fn inspect_entry_and_subpath_drilldown_contract() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");
            let body = if first.contains("/messages/ev_9/entry") && first.contains("subpath=nested") {
                json!({
                    "kind": "file",
                    "name": "Makefile",
                    "path": "C:/external-output/nested/Makefile",
                    "rootPath": "C:/external-output",
                    "subpath": "nested/Makefile",
                    "parentSubpath": "nested",
                    "size": 128,
                    "mimeType": "text/plain",
                    "isImage": false
                })
                .to_string()
            } else {
                json!({
                    "kind": "directory",
                    "name": "external-output",
                    "path": "C:/external-output",
                    "rootPath": "C:/external-output",
                    "subpath": "",
                    "parentSubpath": null,
                    "entries": [
                        { "name": "nested", "subpath": "nested", "path": "C:/external-output/nested", "isDirectory": true },
                        { "name": "Makefile", "subpath": "Makefile", "path": "C:/external-output/Makefile", "isDirectory": false, "size": 64 }
                    ]
                })
                .to_string()
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        }
    });

    let client = ApiClient::new(format!("http://{addr}"), None);
    let root = client
        .inspect_entry("thr_1", Some("ev_9"), "C:/external-output", None, None)
        .await
        .unwrap();
    assert_eq!(root.kind, "directory");
    assert_eq!(root.entries.as_ref().unwrap().len(), 2);

    let child = client
        .inspect_entry("thr_1", Some("ev_9"), "C:/external-output", Some("nested/Makefile"), None)
        .await
        .unwrap();
    assert_eq!(child.kind, "file");
    assert_eq!(child.name, "Makefile");
    assert_eq!(child.parent_subpath.as_deref(), Some("nested"));

    server.await.unwrap();
}

#[tokio::test]
async fn per_origin_auth_never_leaks_local_token_to_remote_peer() {
    let remote_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let remote_addr = remote_listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut sock, _) = remote_listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = sock.read(&mut buf).await.unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        assert!(
            !req.to_ascii_lowercase().contains("authorization:"),
            "Local daemon token leaked to remote peer! Request:\n{req}"
        );
        let body = r#"{"ok":true,"environmentId":"env_remote"}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        sock.write_all(resp.as_bytes()).await.unwrap();
    });

    // Local daemon is on port 4380 with a secret token; remote peer is on `remote_addr` (different port/origin)
    let client = ApiClient::new("http://127.0.0.1:4380", Some("local_secret_tok".to_string()));
    let remote_url = format!("http://{remote_addr}");
    assert!(client.token_for_url("http://127.0.0.1:4380/api/health").is_some());
    assert!(client.token_for_url(&remote_url).is_none());

    let health = client.health(Some(&remote_url)).await.unwrap();
    assert!(health.ok);
    server.await.unwrap();
}

#[tokio::test]
async fn voice_transcribe_with_synthetic_wav_and_retry_flow() {
    use tavcode_client_core::voice::{build_synthetic_wav, encode_base64};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        // First request fails (503), second retry succeeds (200)
        for attempt in 0..2 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 32768];
            let _ = sock.read(&mut buf).await.unwrap();
            let (status, body) = if attempt == 0 {
                ("503 Service Unavailable", r#"{"error":"temporary transcribe error"}"#)
            } else {
                ("200 OK", r#"{"text":"測試合成語音轉寫成功"}"#)
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        }
    });

    let wav = build_synthetic_wav(120);
    let b64 = encode_base64(&wav);
    let client = ApiClient::new(format!("http://{addr}"), None);

    // First attempt fails
    let first = client.transcribe_voice(&b64, "audio/wav", false, None).await;
    assert!(first.is_err());

    // Retry with same captured WAV buffer succeeds
    let second = client.transcribe_voice(&b64, "audio/wav", false, None).await.unwrap();
    assert_eq!(second, "測試合成語音轉寫成功");
    server.await.unwrap();
}

#[tokio::test]
async fn two_isolated_endpoints_peer_grants_env_verification_and_remote_file_fetch() {
    use std::sync::{Arc, Mutex};
    let remote_auth_seen = Arc::new(Mutex::new(Vec::<Option<String>>::new()));

    // Start Remote Peer endpoint (env-remote) with its own distinct token
    let remote_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let remote_addr = remote_listener.local_addr().unwrap();
    let remote_url = format!("http://127.0.0.1:{}", remote_addr.port());
    let remote_seen_bg = remote_auth_seen.clone();

    tokio::spawn(async move {
        for _ in 0..4 {
            let Ok((mut stream, _)) = remote_listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first = req.lines().next().unwrap_or("");
            let auth = req
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                .map(|l| l.split_once(':').unwrap().1.trim().to_string());
            remote_seen_bg.lock().unwrap().push(auth.clone());

            let (status, body) = if first.starts_with("GET /api/health") {
                ("200 OK", json!({ "ok": true, "environmentId": "env-remote" }).to_string())
            } else if auth.as_deref() != Some("Bearer remote-secret-token") {
                ("401 Unauthorized", json!({ "error": "Unauthorized" }).to_string())
            } else if first.starts_with("GET /api/bootstrap") {
                (
                    "200 OK",
                    json!({
                        "environment": { "id": "env-remote", "name": "Remote Mac", "isLocal": false, "urls": [], "status": "online" },
                        "peers": [],
                        "settings": {},
                        "instances": [],
                        "runtimes": [],
                        "projects": [],
                        "threads": [{
                            "id": "thr_remote_1",
                            "environmentId": "env-remote",
                            "environmentName": "Remote Mac",
                            "title": "Remote task",
                            "cwd": "/Users/mac/repo",
                            "providerInstanceId": "inst_1",
                            "providerDriver": "claude",
                            "model": "claude-sonnet-4-5"
                        }],
                        "usage": [],
                        "processes": []
                    })
                    .to_string(),
                )
            } else if first.starts_with("GET /api/threads/thr_remote_1/messages/ev_r1/entry") {
                (
                    "200 OK",
                    json!({
                        "kind": "file",
                        "name": "remote.txt",
                        "path": "/Users/mac/repo/remote.txt",
                        "rootPath": "/Users/mac/repo/remote.txt",
                        "subpath": "",
                        "size": 12,
                        "isImage": false
                    })
                    .to_string(),
                )
            } else {
                ("404 Not Found", "{}".to_string())
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    });

    // Start Primary endpoint (env-local) serving `/api/peers/connections`
    let primary_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_addr = primary_listener.local_addr().unwrap();
    let primary_url = format!("http://127.0.0.1:{}", primary_addr.port());
    let remote_url_for_grant = remote_url.clone();

    tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut stream, _)) = primary_listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first = req.lines().next().unwrap_or("");
            let body = if first.starts_with("GET /api/peers/connections") {
                json!([{
                    "id": "env-remote",
                    "urls": [remote_url_for_grant],
                    "token": "remote-secret-token"
                }])
                .to_string()
            } else {
                "{}".to_string()
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    });

    let api = ApiClient::new(primary_url, Some("local-only-token".to_string()));
    let grants = api.get_peer_connections().await.unwrap();
    assert_eq!(grants.len(), 1);
    for g in &grants {
        for u in &g.urls {
            api.set_origin_token(u, g.token.clone());
        }
    }

    // Mismatched environmentId must fail probe
    assert!(api.probe_peer_url("env-wrong", &remote_url).await.is_err());

    // Matching environmentId succeeds
    let verified = api.probe_peer_url("env-remote", &remote_url).await.unwrap();
    assert_eq!(verified, remote_url);

    // Remote bootstrap & Quick Look inspect succeed using remote-secret-token (NOT local-only-token)
    let snap = api.bootstrap(Some(&verified)).await.unwrap();
    assert_eq!(snap.threads.len(), 1);
    assert_eq!(snap.threads[0].id, "thr_remote_1");

    let entry = api
        .inspect_entry("thr_remote_1", Some("ev_r1"), "remote.txt", None, Some(&verified))
        .await
        .unwrap();
    assert_eq!(entry.name, "remote.txt");

    // Verify local-only-token NEVER reached remote peer
    let remote_tokens = remote_auth_seen.lock().unwrap();
    assert!(
        remote_tokens
            .iter()
            .all(|t| t.as_deref() != Some("Bearer local-only-token")),
        "Local token leaked to remote peer: {:?}",
        *remote_tokens
    );

    // Verify PreviewCapabilities for directly connected remote daemon (`local_env_id = None`)
    let direct_remote_caps = PreviewCapabilities::for_target("env-remote", None, false);
    assert!(!direct_remote_caps.is_local_device);
    assert!(direct_remote_caps.can_download);
    assert!(!direct_remote_caps.can_open_in_os);

    // Verify disabled capabilities during Loading/Error
    let loading_caps = PreviewCapabilities::disabled(true);
    assert!(!loading_caps.can_open_in_os);
    assert!(!loading_caps.can_reveal_in_explorer);
    assert!(!loading_caps.can_open_folder_in_explorer);
    assert!(!loading_caps.can_download);
}

#[tokio::test]
async fn search_auto_resume_maintenance_and_tunnel_api_roundtrip() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        for _ in 0..6 {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first = req.lines().next().unwrap_or("");
            let body = if first.starts_with("GET /api/threads/search?q=rateLimit") {
                json!([{
                    "threadId": "thr_1",
                    "snippet": "Update src/rateLimit.ts",
                    "matchCount": 2
                }])
                .to_string()
            } else if first.starts_with("POST /api/threads/thr_1/auto-resume/now")
                || first.starts_with("DELETE /api/threads/thr_1/auto-resume")
            {
                json!({
                    "id": "thr_1",
                    "environmentId": "env_local",
                    "title": "Test",
                    "providerInstanceId": "inst_1",
                    "providerDriver": "claude"
                })
                .to_string()
            } else if first.starts_with("GET /api/maintenance/stats") {
                json!({
                    "idleAgentSessions": 2,
                    "activeAgentSessions": 1,
                    "tempUploadsCount": 5,
                    "tempUploadsBytes": 4096,
                    "worktreesCount": 3
                })
                .to_string()
            } else if first.starts_with("POST /api/maintenance/cleanup") {
                json!({
                    "idleSessionsClosed": 2,
                    "tempFilesRemoved": 5,
                    "tempBytesReclaimed": 4096
                })
                .to_string()
            } else if first.starts_with("POST /api/tunnel/restart") {
                json!({ "ok": true, "running": true, "hostname": "dev.example.com" }).to_string()
            } else {
                "{}".to_string()
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    });

    let api = ApiClient::new(format!("http://{addr}"), None);
    let hits = api.search_threads("rateLimit", None).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].thread_id, "thr_1");

    let t1 = api.trigger_auto_resume_now("thr_1", None).await.unwrap();
    assert_eq!(t1.id, "thr_1");
    let t2 = api.cancel_auto_resume("thr_1", None).await.unwrap();
    assert_eq!(t2.id, "thr_1");

    let stats = api.get_maintenance_stats(None).await.unwrap();
    assert_eq!(stats.idle_agent_sessions, 2);
    assert_eq!(stats.temp_uploads_count, 5);

    let cleaned = api.run_maintenance_cleanup(true, true, None).await.unwrap();
    assert_eq!(cleaned.idle_sessions_closed, 2);

    let tun = api.restart_tunnel().await.unwrap();
    assert!(tun.ok);
    assert_eq!(tun.running, Some(true));
}

#[tokio::test]
async fn list_endpoints_skip_unrecognized_drivers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        for _ in 0..5 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");
            let body = if first.starts_with("GET /api/instances") {
                json!([
                    { "id": "i1", "name": "opencode", "displayName": "OpenCode", "badge": "OC", "driver": "opencode", "configMode": "shared" },
                    { "id": "i2", "name": "future", "displayName": "Future", "badge": "FU", "driver": "future_agent", "configMode": "shared" }
                ])
                .to_string()
            } else if first.starts_with("GET /api/runtimes") {
                json!([
                    { "driver": "pi", "label": "Pi ACP", "packageName": "pi-acp", "installedVersion": null, "latestVersion": null, "binaryPath": null, "customBinaryPath": null, "status": "missing", "lastCheckedAt": null },
                    { "driver": "grok", "label": "Grok Build ACP", "packageName": "@xai-official/grok", "installedVersion": null, "latestVersion": null, "binaryPath": null, "customBinaryPath": null, "status": "missing", "lastCheckedAt": null },
                    { "driver": "future_agent", "label": "Future ACP", "packageName": "future", "installedVersion": null, "latestVersion": null, "binaryPath": null, "customBinaryPath": null, "status": "missing", "lastCheckedAt": null }
                ])
                .to_string()
            } else if first.starts_with("GET /api/threads") {
                json!([
                    { "id": "t1", "environmentId": "env_1", "projectId": null, "projectName": null, "projectMonogram": null, "parentThreadId": null, "title": "Grok chat", "providerInstanceId": "i1", "providerDriver": "grok", "acpSessionId": null, "autoResume": null, "worktreePath": null, "branch": null },
                    { "id": "t2", "environmentId": "env_1", "projectId": null, "projectName": null, "projectMonogram": null, "parentThreadId": null, "title": "Future chat", "providerInstanceId": "i2", "providerDriver": "future_agent", "acpSessionId": null, "autoResume": null, "worktreePath": null, "branch": null }
                ])
                .to_string()
            } else if first.starts_with("POST /api/usage/refresh") {
                json!([
                    { "environmentId": "env_1", "environmentName": "Host", "providerInstanceId": "i1", "providerInstanceName": "claude", "driver": "claude", "displayName": "Claude" },
                    { "environmentId": "env_1", "environmentName": "Host", "providerInstanceId": "i2", "providerInstanceName": "future", "driver": "future_agent", "displayName": "Future" }
                ])
                .to_string()
            } else if first.starts_with("GET /api/bootstrap") {
                json!({
                    "environment": { "id": "env_1", "name": "Host", "isLocal": false, "urls": [], "status": "online", "tunnelRunning": false },
                    "instances": [
                        { "id": "i1", "name": "pi", "displayName": "Pi", "badge": "PI", "driver": "pi", "configMode": "shared" },
                        { "id": "i2", "name": "future", "displayName": "Future", "badge": "FU", "driver": "future_agent", "configMode": "shared" }
                    ],
                    "runtimes": [
                        { "driver": "opencode", "label": "OpenCode ACP", "packageName": "@opencode/cli", "installedVersion": null, "latestVersion": null, "binaryPath": null, "customBinaryPath": null, "status": "missing", "lastCheckedAt": null },
                        { "driver": "future_agent", "label": "Future ACP", "packageName": "future", "installedVersion": null, "latestVersion": null, "binaryPath": null, "customBinaryPath": null, "status": "missing", "lastCheckedAt": null }
                    ],
                    "threads": [],
                    "usage": []
                })
                .to_string()
            } else {
                "{}".to_string()
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let api = ApiClient::new(format!("http://{addr}"), None);
    let insts = api.list_instances(None).await.unwrap();
    assert_eq!(insts.len(), 1);
    assert_eq!(insts[0].driver, DriverKind::Opencode);

    let rts = api.list_runtimes(None).await.unwrap();
    assert_eq!(rts.len(), 2);
    assert_eq!(rts[0].driver, DriverKind::Pi);
    assert_eq!(rts[1].driver, DriverKind::Grok);

    let threads = api.list_threads(None).await.unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].provider_driver, DriverKind::Grok);

    let usage = api.refresh_usage(None).await.unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].driver, DriverKind::Claude);

    let snap = api.bootstrap(None).await.unwrap();
    assert_eq!(snap.instances.len(), 1);
    assert_eq!(snap.instances[0].driver, DriverKind::Pi);
    assert_eq!(snap.runtimes.len(), 1);
    assert_eq!(snap.runtimes[0].driver, DriverKind::Opencode);

    server.await.unwrap();
}

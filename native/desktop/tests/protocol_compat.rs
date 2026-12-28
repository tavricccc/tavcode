use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tavcode_desktop::api::ApiClient;
use tavcode_desktop::file_ref::{PreviewCapabilities, RefKind, parse_file_ref, resolve_within_workspace};
use tavcode_desktop::protocol::{
    DriverKind, RuntimeMode, SendMessageInput, ThinkingLevel, ThreadEvent, WsClientMessage,
    WsServerMessage,
};
use tavcode_desktop::timeline::{build_timeline_blocks, merge_thread_event, TimelineBlock};
use tavcode_desktop::ws::{WsCommand, WsConnectionState, WsEvent, spawn_daemon_socket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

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

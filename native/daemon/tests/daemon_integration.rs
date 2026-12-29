use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use tavcode_daemon::bash_script::{needs_file, prepare_bash};
use tavcode_daemon::db::{CreateThreadRecordInput, DaemonStore, ThreadPatch};
use tavcode_daemon::scheduler::compute_next_cron_run;
use tavcode_daemon::server::{start_daemon, DaemonServerOptions};
use tavcode_daemon::shared::{mentions_file, message_files, parse_file_ref};
use tavcode_daemon::types::*;
use tavcode_daemon::web_notifications::{
    build_vapid_auth_header, encrypt_web_push_payload, resolve_vapid_subject, valid_subscription,
    PushSendError, PushSubscription, PushSubscriptionKeys, WebNotifications, WebPushKind,
    WebPushPayload, MAX_PUSH_SUBSCRIPTIONS,
};
use tempfile::TempDir;
use tokio_tungstenite::tungstenite::Message;

fn isolated_options(dir: &TempDir) -> DaemonServerOptions {
    DaemonServerOptions {
        app_data_dir: Some(dir.path().to_path_buf()),
        host: "127.0.0.1".to_string(),
        port: 0,
        web_dist_dir: None,
        extra_theme_dirs: vec![],
        enable_background_timers: false,
    }
}

#[tokio::test]
async fn test_health_bootstrap_settings_themes_and_auth() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(isolated_options(&dir)).await.unwrap();
    let client = reqwest::Client::new();

    // Health
    let health: Value = client
        .get(format!("{}/api/health", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ok"], true);
    assert_eq!(health["supportsIdleShutdown"], true);
    assert!(!health["environmentId"].as_str().unwrap().is_empty());

    // Bootstrap
    let boot: Value = client
        .get(format!("{}/api/bootstrap", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(boot["instances"].as_array().unwrap().len(), 3);
    assert_eq!(boot["runtimes"].as_array().unwrap().len(), 3);

    // Remote auth check: forwarded header without token -> 401
    let unauth = client
        .get(format!("{}/api/bootstrap", daemon.url))
        .header("x-forwarded-for", "203.0.113.10")
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 401);

    // With valid bearer token -> 200
    let token = daemon.state.store.get_remote_auth_token();
    let authed = client
        .get(format!("{}/api/bootstrap", daemon.url))
        .header("x-forwarded-for", "203.0.113.10")
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(authed.status().as_u16(), 200);

    // Remote shutdown blocked -> 403
    let rem_shut = client
        .post(format!("{}/api/shutdown", daemon.url))
        .header("x-forwarded-for", "203.0.113.10")
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(rem_shut.status().as_u16(), 403);

    // Settings PATCH
    let patched: Value = client
        .patch(format!("{}/api/settings", daemon.url))
        .json(&json!({ "appearance": "dark", "environmentName": "test-box" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["appearance"], "dark");
    assert_eq!(patched["environmentName"], "test-box");

    // Theme import & list
    let imp_resp = client
        .post(format!("{}/api/themes/import", daemon.url))
        .json(&json!({
            "version": 1,
            "name": "Nord Test",
            "appearance": "dark",
            "colors": { "background": "#2e3440" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(imp_resp.status().as_u16(), 201);
    let themes: Value = client
        .get(format!("{}/api/themes", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(themes.as_array().unwrap().len(), 1);

    daemon.close().await;
}

#[tokio::test]
async fn test_web_notifications_full_parity() {
    assert_eq!(
        resolve_vapid_subject(Some("pc.example.com"), Some("mailto:ops@example.com")),
        "mailto:ops@example.com"
    );
    assert_eq!(
        resolve_vapid_subject(Some("https://pc.example.com/"), Some("")),
        "https://pc.example.com"
    );
    assert_eq!(
        resolve_vapid_subject(Some("localhost"), Some("http://insecure.example.com")),
        "https://github.com/tavricccc/tavcode"
    );

    let mk_sub = |ep: &str, p256dh: String, auth: String| PushSubscription {
        endpoint: ep.to_string(),
        keys: PushSubscriptionKeys { auth, p256dh },
    };
    assert!(valid_subscription(&mk_sub(
        "https://fcm.googleapis.com/fcm/send/abc",
        "b".repeat(87),
        "a".repeat(22)
    )));
    assert!(valid_subscription(&mk_sub(
        "https://web.push.apple.com/abc",
        "b".repeat(87),
        "a".repeat(22)
    )));
    assert!(!valid_subscription(&mk_sub(
        "https://evil.example.com/push",
        "b".repeat(87),
        "a".repeat(22)
    )));
    assert!(!valid_subscription(&mk_sub(
        "https://fcm.googleapis.com:8443/abc",
        "b".repeat(87),
        "a".repeat(22)
    )));

    // HTTP endpoints & remote auth
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(isolated_options(&dir)).await.unwrap();
    let client = reqwest::Client::new();

    let key_resp: Value = client
        .get(format!("{}/api/push/key", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pub_key = key_resp["key"].as_str().unwrap().to_string();
    assert_eq!(pub_key.len(), 87);

    // RFC 8291 encryption & RFC 8292 VAPID signing smoke test
    let keys = daemon.state.notifications.keys();
    let valid_auth = "BwcHBwcHBwcHBwcHBwcHBw"; // 16 bytes base64url (22 chars)
    let enc = encrypt_web_push_payload(&pub_key, valid_auth, b"{\"hello\":\"world\"}").unwrap();
    assert!(enc.len() > 86);
    let vapid_hdr = build_vapid_auth_header(
        "https://fcm.googleapis.com/fcm/send/abc",
        "https://github.com/tavricccc/tavcode",
        &keys,
    )
    .unwrap();
    assert!(vapid_hdr.starts_with("vapid t="));

    // Remote push endpoints require auth
    assert_eq!(
        client
            .get(format!("{}/api/push/key", daemon.url))
            .header("x-forwarded-for", "203.0.113.10")
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        401
    );

    // Enable -> check -> disable -> check
    for (action, expected) in [("enable", true), ("check", true), ("disable", false), ("check", false)] {
        let resp: Value = client
            .post(format!("{}/api/push", daemon.url))
            .json(&json!({
                "action": action,
                "subscription": {
                    "endpoint": "https://web.push.apple.com/test",
                    "keys": { "auth": "a".repeat(22), "p256dh": pub_key }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["enabled"], expected);
    }

    // Logic tests: dedup, payload fields, subagent skip, 410 cleanup, cap at 50
    let store = daemon.state.store.clone();
    let clock = Arc::new(AtomicI64::new(1_000));
    let sent: Arc<Mutex<Vec<(String, WebPushPayload)>>> = Arc::new(Mutex::new(Vec::new()));
    let sent_clone = sent.clone();
    let gone_url = "https://fcm.googleapis.com/fcm/send/gone".to_string();
    let gone_clone = gone_url.clone();

    let sender = Arc::new(move |sub: PushSubscription, raw: String| {
        let sent_c = sent_clone.clone();
        let gone_c = gone_clone.clone();
        Box::pin(async move {
            if sub.endpoint == gone_c {
                return Err(PushSendError {
                    status_code: Some(410),
                    code: None,
                });
            }
            let payload: WebPushPayload = serde_json::from_str(&raw).unwrap();
            sent_c.lock().push((sub.endpoint, payload));
            Ok(())
        }) as std::pin::Pin<Box<dyn std::future::Future<Output = _> + Send>>
    });

    let clock_c = clock.clone();
    let notif = WebNotifications::with_options(
        store.clone(),
        Some(sender),
        Arc::new(move || clock_c.load(Ordering::SeqCst)),
        5_000,
    );
    let sub1 = mk_sub(
        "https://fcm.googleapis.com/fcm/send/dev-1",
        pub_key.clone(),
        "a".repeat(22),
    );
    let sub_gone = mk_sub(&gone_url, pub_key.clone(), "a".repeat(22));
    notif.update(&sub1.endpoint, Some(sub1.clone()));
    notif.update(&gone_url, Some(sub_gone));

    store.update_app_settings(&json!({
        "notificationsEnabled": true,
        "onlyNotifyWhenNeedsYou": true
    }));

    let mk_thread = |id: &str, parent: Option<&str>, status: ThreadStatus| Thread {
        id: id.to_string(),
        environment_id: store.get_environment_id(),
        environment_name: "local".to_string(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: parent.map(String::from),
        title: "TOP_SECRET_TOKEN_TITLE".to_string(),
        cwd: ".".to_string(),
        worktree_path: None,
        branch: None,
        base_commit: None,
        provider_instance_id: "inst_claude_shared".to_string(),
        provider_instance_name: "claude".to_string(),
        provider_driver: DriverKind::Claude,
        provider_badge: "CL".to_string(),
        model: "default".to_string(),
        thinking_level: ThinkingLevel::Medium,
        runtime_mode: RuntimeMode::Auto,
        acp_session_id: None,
        status,
        settled: false,
        unread: false,
        auto_resume: None,
        diff_added: 0,
        diff_removed: 0,
        active_subagents: 0,
        total_subagents: 0,
        context_used: -1,
        context_max: 0,
        created_at: String::new(),
        updated_at: String::new(),
        last_message_at: String::new(),
    };

    notif.changed(&mk_thread("thr-1", None, ThreadStatus::Running));
    notif.changed(&mk_thread("thr-1", None, ThreadStatus::Idle));
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(sent.lock().len(), 0);

    notif.changed(&mk_thread("thr-1", None, ThreadStatus::NeedsApproval));
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    {
        let s = sent.lock();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].1.thread_id, "thr-1");
        assert_eq!(s[0].1.environment_id, store.get_environment_id());
        assert_eq!(s[0].1.kind, WebPushKind::NeedsApproval);
        assert_eq!(s[0].1.tag, format!("tavcode:{}:thr-1", store.get_environment_id()));
        assert_eq!(s[0].1.body, "等待核准");
        assert!(!serde_json::to_string(&s[0].1)
            .unwrap()
            .contains("TOP_SECRET_TOKEN_TITLE"));
    }
    // 410 subscription was automatically removed
    assert_eq!(notif.subscriptions().len(), 1);

    // Dedup form_request by requestId
    notif.notify_form_request("thr-1", Some("req-1"));
    notif.notify_form_request("thr-1", Some("req-1"));
    notif.notify_form_request("thr-1", Some("req-2"));
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    assert_eq!(sent.lock().len(), 3);

    // Cap at MAX_PUSH_SUBSCRIPTIONS (50)
    for i in 0..(MAX_PUSH_SUBSCRIPTIONS + 5) {
        let ep = format!("https://fcm.googleapis.com/fcm/send/cap-{i}");
        notif.update(&ep, Some(mk_sub(&ep, pub_key.clone(), "a".repeat(22))));
    }
    assert_eq!(notif.subscriptions().len(), MAX_PUSH_SUBSCRIPTIONS);

    daemon.close().await;
}

#[tokio::test]
async fn test_bidirectional_peer_pairing() {
    let dir_a = TempDir::new().unwrap();
    let dir_b = TempDir::new().unwrap();
    let daemon_a = start_daemon(isolated_options(&dir_a)).await.unwrap();
    let daemon_b = start_daemon(isolated_options(&dir_b)).await.unwrap();
    let client = reqwest::Client::new();

    let bundle: Value = client
        .post(format!("{}/api/peers/pair-code", daemon_b.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let code = bundle["pairingCode"].as_str().unwrap();

    let linked = client
        .post(format!("{}/api/peers/link", daemon_a.url))
        .json(&json!({
            "urls": [daemon_b.url],
            "pairingCode": code,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(linked.status().as_u16(), 201);
    let peer: Value = linked.json().await.unwrap();
    assert_eq!(peer["id"], daemon_b.state.store.get_environment_id());
    assert_eq!(peer["status"], "online");

    // Both daemons now know about each other
    let conns_a: Value = client
        .get(format!("{}/api/peers/connections", daemon_a.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(conns_a.as_array().unwrap().len(), 1);

    let peers_b: Value = client
        .get(format!("{}/api/peers", daemon_b.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(peers_b["peers"].as_array().unwrap().len(), 1);

    daemon_a.close().await;
    daemon_b.close().await;
}

#[tokio::test]
async fn test_files_security_paths_and_message_refs() {
    // Path parsing checks (Win/POSIX, spaces, Chinese, percent-encoding, extensionless, folders, reject URLs)
    assert!(parse_file_ref("https://example.com/foo.png", "").is_none());
    assert!(parse_file_ref("Makefile", "").is_some());
    let win_space = parse_file_ref(r"file:///C:/Users/tav/我的文件/hello%20world.ts#L10-L20", "").unwrap();
    assert_eq!(win_space.path, "C:/Users/tav/我的文件/hello world.ts");
    assert_eq!(win_space.line, Some(10));
    assert_eq!(win_space.end_line, Some(20));

    let folder = parse_file_ref("src/components/", "").unwrap();
    assert_eq!(folder.path, "src/components");

    let md_files = message_files("See `src/main.rs` and [docs](docs/guide.md) and https://example.com/a.png");
    assert!(md_files.contains("src/main.rs"));
    assert!(md_files.contains("docs/guide.md"));
    assert!(!md_files.contains("https://example.com/a.png"));

    // Live daemon file endpoint checks
    let dir = TempDir::new().unwrap();
    let workspace = TempDir::new().unwrap();
    std::fs::write(workspace.path().join("hello.txt"), "hello rust daemon").unwrap();
    std::fs::write(workspace.path().join(".env"), "SECRET=123").unwrap();
    std::fs::create_dir_all(workspace.path().join("sub")).unwrap();
    std::fs::write(workspace.path().join("sub").join("Makefile"), "all:\n\techo hi\n").unwrap();

    let daemon = start_daemon(isolated_options(&dir)).await.unwrap();
    let thread = daemon.state.store.create_thread(CreateThreadRecordInput {
        id: None,
        environment_id: daemon.state.store.get_environment_id(),
        environment_name: "local".to_string(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: None,
        title: "file-test".to_string(),
        cwd: workspace.path().to_string_lossy().into_owned(),
        worktree_path: None,
        branch: None,
        base_commit: None,
        provider_instance_id: "inst_claude_shared".to_string(),
        provider_instance_name: "claude".to_string(),
        provider_driver: DriverKind::Claude,
        provider_badge: "CL".to_string(),
        model: "default".to_string(),
        thinking_level: ThinkingLevel::Medium,
        runtime_mode: RuntimeMode::Auto,
        acp_session_id: None,
        status: Some(ThreadStatus::Idle),
    });

    let ev = daemon.state.store.append_event(
        &thread.id,
        "assistant_message",
        json!({ "content": "Check [hello.txt](hello.txt) and `sub/Makefile` (not `/plan` or `obj.prop`)" }),
        None,
    );
    assert!(mentions_file(&ev, "hello.txt"));
    assert!(mentions_file(&ev, "sub/Makefile"));
    assert!(!mentions_file(&ev, "/plan"));
    assert!(!mentions_file(&ev, "obj.prop"));
    assert!(!mentions_file(&ev, ".env"));

    let client = reqwest::Client::new();
    // List files hides .env
    let files: Value = client
        .get(format!("{}/api/threads/{}/files", daemon.url, thread.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<&str> = files
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"hello.txt"));
    assert!(names.contains(&"sub"));
    assert!(!names.contains(&".env"));

    // Preview & raw file
    let raw = client
        .get(format!(
            "{}/api/threads/{}/messages/{}/file?path=hello.txt",
            daemon.url, thread.id, ev.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(raw.status().as_u16(), 200);
    assert_eq!(raw.headers()["x-content-type-options"], "nosniff");
    assert_eq!(raw.text().await.unwrap(), "hello rust daemon");

    // Traversal & sensitive blocked
    assert_eq!(
        client
            .get(format!(
                "{}/api/threads/{}/file/raw?path=.env",
                daemon.url, thread.id
            ))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        client
            .get(format!(
                "{}/api/threads/{}/file/raw?path=../../windows/win.ini",
                daemon.url, thread.id
            ))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );

    // Folder entry & safe drill-down for a folder OUTSIDE workspace mentioned by assistant
    let outside_dir = TempDir::new().unwrap();
    std::fs::create_dir_all(outside_dir.path().join("nested")).unwrap();
    std::fs::write(outside_dir.path().join("nested").join("Makefile"), "build:\n\t@true\n").unwrap();
    std::fs::write(outside_dir.path().join(".env"), "TOP_SECRET=1").unwrap();
    let outside_posix = outside_dir.path().to_string_lossy().replace('\\', "/");

    let ev_ext = daemon.state.store.append_event(
        &thread.id,
        "assistant_message",
        json!({ "content": format!("Outputs are in `{outside_posix}/`") }),
        None,
    );
    assert!(mentions_file(&ev_ext, &outside_posix));

    let enc_outside = percent_encoding::utf8_percent_encode(
        &outside_posix,
        percent_encoding::NON_ALPHANUMERIC,
    )
    .to_string();

    // 1. Inspect external folder root via /messages/:eventId/entry
    let entry_res: Value = client
        .get(format!(
            "{}/api/threads/{}/messages/{}/entry?path={}",
            daemon.url, thread.id, ev_ext.id, enc_outside
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(entry_res["kind"], "directory");
    assert!(entry_res["parentSubpath"].is_null());
    let ext_entries = entry_res["entries"].as_array().unwrap();
    assert!(ext_entries.iter().any(|e| e["name"] == "nested" && e["isDirectory"] == true));
    assert!(!ext_entries.iter().any(|e| e["name"] == ".env"));

    // 2. Drill down into subpath=nested
    let sub_res: Value = client
        .get(format!(
            "{}/api/threads/{}/messages/{}/entry?path={}&subpath=nested",
            daemon.url, thread.id, ev_ext.id, enc_outside
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sub_res["kind"], "directory");
    assert_eq!(sub_res["subpath"], "nested");
    assert_eq!(sub_res["parentSubpath"], "");
    assert!(sub_res["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["name"] == "Makefile" && e["subpath"] == "nested/Makefile"));

    // 3. Read file inside external folder via path + subpath
    let sub_file = client
        .get(format!(
            "{}/api/threads/{}/messages/{}/file?path={}&subpath=nested/Makefile",
            daemon.url, thread.id, ev_ext.id, enc_outside
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(sub_file.status().as_u16(), 200);
    assert!(sub_file.text().await.unwrap().contains("build:"));

    // 4. Calling /file on a directory returns 400 with clear message
    let dir_as_file = client
        .get(format!(
            "{}/api/threads/{}/messages/{}/file?path={}",
            daemon.url, thread.id, ev_ext.id, enc_outside
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(dir_as_file.status().as_u16(), 400);

    // 5. Reject traversal & absolute subpath on external folder
    assert_eq!(
        client
            .get(format!(
                "{}/api/threads/{}/messages/{}/entry?path={}&subpath=../",
                daemon.url, thread.id, ev_ext.id, enc_outside
            ))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        client
            .get(format!(
                "{}/api/threads/{}/messages/{}/entry?path={}&subpath=/etc/passwd",
                daemon.url, thread.id, ev_ext.id, enc_outside
            ))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );

    // 6. Unanchored /api/threads/:id/entry cannot access outside_dir (403)
    assert_eq!(
        client
            .get(format!(
                "{}/api/threads/{}/entry?path={}",
                daemon.url, thread.id, enc_outside
            ))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );

    // 7. Block UNC network paths, Windows device names, and disk root directory
    assert_eq!(
        client
            .get(format!(
                "{}/api/threads/{}/entry?path=%5C%5Cserver%5Cshare",
                daemon.url, thread.id
            ))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        client
            .get(format!(
                "{}/api/threads/{}/entry?path=CON",
                daemon.url, thread.id
            ))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );
    let ev_root = daemon.state.store.append_event(
        &thread.id,
        "assistant_message",
        json!({ "content": "Drive root `C:/` should be blocked" }),
        None,
    );
    assert_eq!(
        client
            .get(format!(
                "{}/api/threads/{}/messages/{}/entry?path=C%3A%2F",
                daemon.url, thread.id, ev_root.id
            ))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        403
    );

    daemon.close().await;
}

#[tokio::test]
async fn test_mcp_protocol_and_ws_sync() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(isolated_options(&dir)).await.unwrap();
    let client = reqwest::Client::new();

    // Unauthenticated MCP -> 401
    let unauth = client
        .post(format!("{}/mcp", daemon.url))
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 401);

    let thread = daemon.state.store.create_thread(CreateThreadRecordInput {
        id: None,
        environment_id: daemon.state.store.get_environment_id(),
        environment_name: "local".to_string(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: None,
        title: "mcp-parent".to_string(),
        cwd: dir.path().to_string_lossy().into_owned(),
        worktree_path: None,
        branch: None,
        base_commit: None,
        provider_instance_id: "inst_claude_shared".to_string(),
        provider_instance_name: "claude".to_string(),
        provider_driver: DriverKind::Claude,
        provider_badge: "CL".to_string(),
        model: "default".to_string(),
        thinking_level: ThinkingLevel::Medium,
        runtime_mode: RuntimeMode::Auto,
        acp_session_id: None,
        status: Some(ThreadStatus::Idle),
    });
    let mcp_token = daemon.state.sessions.issue_mcp_token(&thread.id);

    // tools/list returns 6 eager tools, delegate_task requires ["instance", "task"]
    let list_res: Value = client
        .post(format!("{}/mcp", daemon.url))
        .bearer_auth(&mcp_token)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tools = list_res["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 6);
    let del = tools.iter().find(|t| t["name"] == "delegate_task").unwrap();
    assert_eq!(del["inputSchema"]["required"], json!(["instance", "task"]));

    // tool_search finds html_preview and html_render
    let search_res: Value = client
        .post(format!("{}/mcp", daemon.url))
        .bearer_auth(&mcp_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "tool_search", "arguments": { "query": "html" } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let search_text = search_res["result"]["content"][0]["text"].as_str().unwrap();
    assert!(search_text.contains("html_preview"));
    assert!(search_text.contains("html_render"));

    // html_render via tool_call emits event on caller thread
    let render_res: Value = client
        .post(format!("{}/mcp", daemon.url))
        .bearer_auth(&mcp_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "tool_call",
                "arguments": {
                    "name": "html_render",
                    "arguments": { "title": "Demo Chart", "height": 320, "html": "<div>Hello</div>" }
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(render_res["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Demo Chart"));

    // WebSocket hello + ping/pong + subscribe_thread
    let ws_url = format!(
        "{}/ws?subscriptions=explicit",
        daemon.url.replace("http://", "ws://")
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&ws_url).await.unwrap();
    let hello_msg = ws.next().await.unwrap().unwrap();
    let hello: Value = serde_json::from_str(hello_msg.to_text().unwrap()).unwrap();
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["supportsThreadResync"], true);

    ws.send(Message::Text(r#"{"type":"ping"}"#.into()))
        .await
        .unwrap();
    let pong_msg = ws.next().await.unwrap().unwrap();
    let pong: Value = serde_json::from_str(pong_msg.to_text().unwrap()).unwrap();
    assert_eq!(pong["type"], "pong");

    // Verify shutdown forUpdate=1 returns 409 when thread is running
    let _ = daemon.state.store.update_thread(
        &thread.id,
        ThreadPatch {
            status: Some(ThreadStatus::Running),
            ..Default::default()
        },
    );
    let busy_shut = client
        .post(format!("{}/api/shutdown?forUpdate=1", daemon.url))
        .send()
        .await
        .unwrap();
    assert_eq!(busy_shut.status().as_u16(), 409);

    // Bash script & cron utilities
    assert!(needs_file(r"echo a\\b"));
    let (f, cmd) = prepare_bash("echo hello", Some(dir.path())).unwrap();
    assert!(f.exists());
    assert!(cmd.starts_with("source '"));
    assert!(compute_next_cron_run("*/5 * * * *", chrono::Local::now()).is_some());

    daemon.close().await;
}

#[test]
fn test_store_compaction_and_history_paging() {
    let dir = TempDir::new().unwrap();
    let store = DaemonStore::open(&dir.path().join("test.db")).unwrap();
    let t = store.create_thread(CreateThreadRecordInput {
        id: None,
        environment_id: store.get_environment_id(),
        environment_name: "local".to_string(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: None,
        title: "paging".to_string(),
        cwd: ".".to_string(),
        worktree_path: None,
        branch: None,
        base_commit: None,
        provider_instance_id: "inst_claude_shared".to_string(),
        provider_instance_name: "claude".to_string(),
        provider_driver: DriverKind::Claude,
        provider_badge: "CL".to_string(),
        model: "default".to_string(),
        thinking_level: ThinkingLevel::Medium,
        runtime_mode: RuntimeMode::Auto,
        acp_session_id: None,
        status: Some(ThreadStatus::Idle),
    });

    for i in 0..6 {
        store.append_event(&t.id, "user_message", json!({ "content": format!("turn {i}") }), None);
        store.append_event(&t.id, "assistant_delta", json!({ "text": "part1 " }), None);
        store.append_event(&t.id, "assistant_delta", json!({ "text": "part2" }), None);
        store.append_event(&t.id, "assistant_message", json!({ "content": "part1 part2" }), None);
    }

    let page = store.get_thread_page(&t.id, i64::MAX);
    assert!(page.before > 0);
    assert_eq!(page.turns.len(), 2); // 6 turns total, initial page returns last 4 -> 2 earlier turns

    let counts = store.compact_thread_turn(&t.id, 0, true);
    assert_eq!(counts.events_removed, 6); // 6 duplicate assistant_delta merged
    assert_eq!(counts.events_compacted, 6);
}

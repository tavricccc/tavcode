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
        host_home: dir.path().join("host-home"),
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
        "https://github.com/tavcode-dev/tavcode"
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
        "https://github.com/tavcode-dev/tavcode",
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
        title: "推播".to_string(),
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
        dismissed: false,
        bot: false,
        unread: false,
        auto_resume: None,
        diff_added: 0,
        diff_removed: 0,
        active_subagents: 0,
        total_subagents: 0,
        context_used: -1,
        context_max: 0,
        background_tasks: vec![],
        asks: false,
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
    }
    // 410 subscription was automatically removed
    assert_eq!(notif.subscriptions().len(), 1);

    // Dedup form_request by requestId
    notif.notify_form_request("thr-1", Some("req-1"));
    notif.notify_form_request("thr-1", Some("req-1"));
    notif.notify_form_request("thr-1", Some("req-2"));
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    assert_eq!(sent.lock().len(), 3);

    // The wait a question causes does not replace it with "等待核准"
    notif.changed(&mk_thread("thr-1", None, ThreadStatus::Running));
    notif.changed(&mk_thread("thr-1", None, ThreadStatus::NeedsApproval));
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    assert_eq!(sent.lock().len(), 3);

    // A finished conversation sends its title and final reply, to push and to open clients
    store.update_app_settings(&json!({ "onlyNotifyWhenNeedsYou": false }));
    let record = store.create_thread(CreateThreadRecordInput {
        id: None,
        environment_id: store.get_environment_id(),
        environment_name: "local".to_string(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: None,
        title: "修通知".to_string(),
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
        status: Some(ThreadStatus::Running),
    });
    let finish = || {
        notif.changed(&mk_thread(&record.id, None, ThreadStatus::Running));
        notif.changed(&mk_thread(&record.id, None, ThreadStatus::Idle))
    };
    store.append_event(&record.id, "assistant_message", json!({ "content": "**好了**，都通過。" }), None);
    assert_eq!(finish().as_deref(), Some("好了，都通過。"));
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    {
        let s = sent.lock();
        let last = &s.last().unwrap().1;
        assert_eq!((last.title.as_deref(), last.body.as_str()), (Some("修通知"), "好了，都通過。"));
    }
    store.append_event(&record.id, "user_message", json!({ "content": "再來" }), None);
    assert_eq!(finish(), None);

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

    // A folder of another device is refused before anything is saved here.
    let instances: Value = client
        .get(format!("{}/api/instances", daemon_a.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let missing = dir_a.path().join("only-on-the-other-device");
    let refused = client
        .post(format!("{}/api/threads", daemon_a.url))
        .json(&json!({ "cwd": missing, "providerInstanceId": instances[0]["id"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status().as_u16(), 400);
    let body: Value = refused.json().await.unwrap();
    assert!(body["error"].as_str().unwrap().contains("沒有這個資料夾"), "{body}");
    let snapshot = |url: String| async { reqwest::get(url).await.unwrap().json::<Value>().await.unwrap() };
    let boot = snapshot(format!("{}/api/bootstrap", daemon_a.url)).await;
    assert_eq!(boot["projects"].as_array().unwrap().len(), 0);

    // A project whose folder is gone is reported as such, not offered as usable.
    std::fs::create_dir(&missing).unwrap();
    let env_a = daemon_a.state.store.get_environment_id();
    daemon_a.state.store.ensure_project_for_cwd(&env_a, &missing.to_string_lossy());
    let boot = snapshot(format!("{}/api/bootstrap", daemon_a.url)).await;
    assert!(boot["projects"][0]["missing"].is_null());
    std::fs::remove_dir(&missing).unwrap();
    let boot = snapshot(format!("{}/api/bootstrap", daemon_a.url)).await;
    assert_eq!(boot["projects"][0]["missing"], true);

    // Work for another device needs a folder there. The caller's own is no substitute.
    let env_b = daemon_b.state.store.get_environment_id();
    let refused = daemon_a
        .state
        .peers
        .forward_mcp_tool_call(&env_b, "thread_create", &json!({ "prompt": "hi" }), None)
        .await;
    assert!(refused.unwrap_err().contains("cwd is required"));

    // A dead address must not hide the one that works.
    let mut stored = daemon_a.state.store.get_peer(&env_b).unwrap();
    stored.peer.urls = vec!["http://127.0.0.1:9".into(), daemon_b.url.clone()];
    stored.peer.active_url = Some("http://127.0.0.1:9".into());
    let stored = daemon_a.state.store.upsert_peer(&stored);
    assert_eq!(stored.peer.urls.len(), 2);
    let stored = daemon_a.state.store.get_peer(&env_b).unwrap();
    let checked = daemon_a.state.peers.race_peer_health(&stored).await.unwrap();
    assert_eq!(checked.active_url, Some(daemon_b.url.clone()));

    daemon_a.close().await;
    daemon_b.close().await;
}

#[tokio::test]
async fn test_paired_devices_follow_changes_and_removal() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let (dir_a, dir_b) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let daemon_a = start_daemon(isolated_options(&dir_a)).await.unwrap();
    let daemon_b = start_daemon(isolated_options(&dir_b)).await.unwrap();
    let (store_a, store_b) = (&daemon_a.state.store, &daemon_b.state.store);
    let (env_a, env_b) = (store_a.get_environment_id(), store_b.get_environment_id());
    let bundle = daemon_b.state.peers.create_pairing_bundle().await;
    daemon_a.state.peers.link_remote_peer(vec![daemon_b.url.clone()], &bundle.pairing_code, None, None).await.unwrap();
    // B only knows the public addresses of A. This test has none, so give it the local one.
    let mut a_at_b = store_b.get_peer(&env_a).unwrap();
    a_at_b.peer.urls = vec![daemon_a.url.clone()];
    store_b.upsert_peer(&a_at_b);

    // A new name and address reach the other device, which keeps the address that works.
    store_b.update_app_settings(&json!({ "environmentName": "書房", "tunnelEnabled": true, "tunnelHostname": "b.example.com" }));
    daemon_b.state.peers.refresh_peer(&store_b.get_peer(&env_a).unwrap()).await;
    let b_at_a = store_a.get_peer(&env_b).unwrap().peer;
    assert_eq!(b_at_a.name, "書房");
    assert_eq!(b_at_a.urls, ["https://b.example.com".to_string(), daemon_b.url.clone()]);
    assert_eq!((b_at_a.status.as_str(), b_at_a.active_url), ("online", Some(daemon_b.url.clone())));

    // A tunnel that is turned off is no address any more, though its name stays saved.
    store_b.update_app_settings(&json!({ "tunnelEnabled": false }));
    daemon_b.state.peers.refresh_peer(&store_b.get_peer(&env_a).unwrap()).await;
    assert_eq!(store_a.get_peer(&env_b).unwrap().peer.urls, [daemon_b.url.clone()]);
    assert!(daemon_b.state.peers.create_pairing_bundle().await.urls.iter().all(|url| !url.contains("example.com")));

    // A name typed on this device stays.
    let mut named = store_a.get_peer(&env_b).unwrap();
    named.peer.name = "我的筆電".into();
    store_a.upsert_peer(&named);
    store_b.update_app_settings(&json!({ "environmentName": "客廳" }));
    daemon_a.state.peers.refresh_peer(&store_a.get_peer(&env_b).unwrap()).await;
    assert_eq!(store_a.get_peer(&env_b).unwrap().peer.name, "我的筆電");

    // Only a paired device can hand over notifications.
    let client = reqwest::Client::new();
    let relay = |env: String| client.post(format!("{}/api/push/relay", daemon_a.url)).json(&json!({
        "threadId": "thr_1", "body": "已完成", "environmentId": env, "kind": "completed", "tag": "t", "timestamp": 1
    })).send();
    assert_eq!(relay(env_b.clone()).await.unwrap().status().as_u16(), 200);
    assert_eq!(relay("env_unknown".into()).await.unwrap().status().as_u16(), 403);

    // Removing a device ends its live connection and the pairing on both sides.
    let token = daemon_a.state.peers.issue_access(&env_b);
    let mut request = format!("{}/ws?token={token}", daemon_a.url.replace("http", "ws")).into_client_request().unwrap();
    request.headers_mut().insert("x-forwarded-for", "203.0.113.5".parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    assert!(socket.next().await.unwrap().unwrap().is_text());
    let removed = client.delete(format!("{}/api/peers/{env_b}", daemon_a.url)).send().await.unwrap();
    assert!(removed.status().is_success());
    let closed = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(Ok(message)) = socket.next().await {
            if message.is_close() { break; }
        }
    });
    closed.await.expect("the removed device kept its connection");
    for _ in 0..50 {
        if store_b.get_peer(&env_a).is_none() { break; }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(store_b.get_peer(&env_a).is_none());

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

    let page: Value = serde_json::from_slice(&store.get_thread_page_json(&t.id, i64::MAX, None, &[]).unwrap()).unwrap();
    assert!(page["before"].as_i64().unwrap() > 0);
    assert_eq!(page["turns"].as_array().unwrap().len(), 2); // 6 turns total, initial page returns last 4 -> 2 earlier turns

    let counts = store.compact_thread_turn(&t.id, 0, true);
    assert_eq!(counts.events_removed, 6); // 6 duplicate assistant_delta merged
    assert_eq!(counts.events_compacted, 6);
}

fn run_git_sync(cwd: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("git must be available for worktree test");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn test_managed_worktree_cleanup_safety() {
    let dir = TempDir::new().unwrap();
    let repo = TempDir::new().unwrap();
    let non_git = TempDir::new().unwrap();

    run_git_sync(repo.path(), &["init"]);
    run_git_sync(repo.path(), &["config", "user.email", "test@example.com"]);
    run_git_sync(repo.path(), &["config", "user.name", "Test"]);
    std::fs::write(repo.path().join("README.md"), "init\n").unwrap();
    std::fs::write(repo.path().join("bin.dat"), [0u8, 1, 2, 3, 4]).unwrap();
    run_git_sync(repo.path(), &["add", "."]);
    run_git_sync(repo.path(), &["commit", "-m", "initial"]);

    let daemon = start_daemon(isolated_options(&dir)).await.unwrap();
    let git = &daemon.state.git;
    let wt_base = &daemon.state.paths.worktrees_dir;

    // 1. Dirty: untracked file -> MUST preserve
    let (wt_untracked, br_untracked) = git
        .create_worktree(repo.path(), wt_base, "t_untracked")
        .await
        .unwrap();
    std::fs::write(wt_untracked.join("new_untracked.txt"), "precious").unwrap();
    let r = git
        .cleanup_managed_worktree(repo.path(), wt_base, &wt_untracked, Some(&br_untracked))
        .await;
    assert!(!r.worktree_removed);
    assert_eq!(r.skipped_reason, Some("dirty"));
    assert!(wt_untracked.exists());

    // 2. Dirty: modified binary file -> MUST preserve
    let (wt_bin, br_bin) = git
        .create_worktree(repo.path(), wt_base, "t_bin")
        .await
        .unwrap();
    std::fs::write(wt_bin.join("bin.dat"), [9u8, 8, 7, 6, 5]).unwrap();
    let r = git
        .cleanup_managed_worktree(repo.path(), wt_base, &wt_bin, Some(&br_bin))
        .await;
    assert!(!r.worktree_removed);
    assert_eq!(r.skipped_reason, Some("dirty"));
    assert!(wt_bin.exists());

    // 3. Dirty: renamed file -> MUST preserve
    let (wt_rename, br_rename) = git
        .create_worktree(repo.path(), wt_base, "t_rename")
        .await
        .unwrap();
    run_git_sync(&wt_rename, &["mv", "README.md", "README2.md"]);
    let r = git
        .cleanup_managed_worktree(repo.path(), wt_base, &wt_rename, Some(&br_rename))
        .await;
    assert!(!r.worktree_removed);
    assert_eq!(r.skipped_reason, Some("dirty"));
    assert!(wt_rename.exists());

    // 4. Unmerged commit -> MUST preserve
    let (wt_unmerged, br_unmerged) = git
        .create_worktree(repo.path(), wt_base, "t_unmerged")
        .await
        .unwrap();
    std::fs::write(wt_unmerged.join("feature.txt"), "unmerged work").unwrap();
    run_git_sync(&wt_unmerged, &["add", "feature.txt"]);
    run_git_sync(&wt_unmerged, &["commit", "-m", "unmerged feature"]);
    let r = git
        .cleanup_managed_worktree(repo.path(), wt_base, &wt_unmerged, Some(&br_unmerged))
        .await;
    assert!(!r.worktree_removed);
    assert_eq!(r.skipped_reason, Some("unmerged"));
    assert!(wt_unmerged.exists());

    // 5. Detection failure (non-git repo_dir) -> MUST preserve
    let (wt_fail, br_fail) = git
        .create_worktree(repo.path(), wt_base, "t_fail")
        .await
        .unwrap();
    let r = git
        .cleanup_managed_worktree(non_git.path(), wt_base, &wt_fail, Some(&br_fail))
        .await;
    assert!(!r.worktree_removed);
    assert_eq!(r.skipped_reason, Some("check_failed"));
    assert!(wt_fail.exists());

    // 6. Outside managed worktrees_dir -> MUST preserve
    let outside_wt_dir = TempDir::new().unwrap();
    let outside_wt = outside_wt_dir.path().join("ext_wt");
    run_git_sync(
        repo.path(),
        &[
            "worktree",
            "add",
            "-b",
            "tavcode/outside_test",
            &outside_wt.to_string_lossy(),
            "HEAD",
        ],
    );
    let r = git
        .cleanup_managed_worktree(
            repo.path(),
            wt_base,
            &outside_wt,
            Some("tavcode/outside_test"),
        )
        .await;
    assert!(!r.worktree_removed);
    assert_eq!(r.skipped_reason, Some("outside_managed_dir"));
    assert!(outside_wt.exists());

    // 7. Unmanaged branch name -> MUST preserve
    let r = git
        .cleanup_managed_worktree(repo.path(), wt_base, &wt_fail, Some("feature/manual"))
        .await;
    assert!(!r.worktree_removed);
    assert_eq!(r.skipped_reason, Some("unmanaged_branch"));
    assert!(wt_fail.exists());

    // 7b. Same SHA but checked out on a different branch -> MUST preserve
    let (wt_other_br, br_other_orig) = git
        .create_worktree(repo.path(), wt_base, "t_other_br")
        .await
        .unwrap();
    run_git_sync(&wt_other_br, &["checkout", "-b", "tavcode/switched_same_sha"]);
    let r = git
        .cleanup_managed_worktree(repo.path(), wt_base, &wt_other_br, Some(&br_other_orig))
        .await;
    assert!(!r.worktree_removed);
    assert_eq!(r.skipped_reason, Some("detached_or_mismatched_branch"));
    assert!(wt_other_br.exists());

    // 7c. delete_thread on an unmerged worktree -> thread deleted, worktree MUST be preserved
    let env_id = daemon.state.store.get_environment_id();
    let th_del_unmerged = daemon.state.store.create_thread(CreateThreadRecordInput {
        id: None,
        environment_id: env_id.clone(),
        environment_name: "test".to_string(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: None,
        title: "delete-unmerged".to_string(),
        cwd: repo.path().to_string_lossy().into_owned(),
        worktree_path: Some(wt_unmerged.to_string_lossy().into_owned()),
        branch: Some(br_unmerged.clone()),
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
    assert!(daemon.state.sessions.delete_thread(&th_del_unmerged.id).await);
    assert!(wt_unmerged.exists(), "delete_thread must preserve unmerged worktree");

    // 8. Shared worktree across 2 threads -> clean_expired_merged_worktrees MUST preserve
    let old_ts = "2020-01-01T00:00:00.000Z".to_string();
    let (wt_shared, br_shared) = git
        .create_worktree(repo.path(), wt_base, "t_shared")
        .await
        .unwrap();
    for title in ["shared-1", "shared-2"] {
        let th = daemon.state.store.create_thread(CreateThreadRecordInput {
            id: None,
            environment_id: env_id.clone(),
            environment_name: "test".to_string(),
            project_id: None,
            project_name: None,
            project_monogram: None,
            parent_thread_id: None,
            title: title.to_string(),
            cwd: repo.path().to_string_lossy().into_owned(),
            worktree_path: Some(wt_shared.to_string_lossy().into_owned()),
            branch: Some(br_shared.clone()),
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
        let _ = daemon.state.store.update_thread(
            &th.id,
            tavcode_daemon::db::ThreadPatch {
                last_message_at: Some(old_ts.clone()),
                ..Default::default()
            },
        );
    }

    // 9. Clean, merged, managed, expired, unshared worktree -> MUST be cleaned
    let (wt_clean, br_clean) = git
        .create_worktree(repo.path(), wt_base, "t_clean")
        .await
        .unwrap();
    let th_clean = daemon.state.store.create_thread(CreateThreadRecordInput {
        id: None,
        environment_id: env_id,
        environment_name: "test".to_string(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: None,
        title: "clean-expired".to_string(),
        cwd: repo.path().to_string_lossy().into_owned(),
        worktree_path: Some(wt_clean.to_string_lossy().into_owned()),
        branch: Some(br_clean.clone()),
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
    let _ = daemon.state.store.update_thread(
        &th_clean.id,
        tavcode_daemon::db::ThreadPatch {
            last_message_at: Some(old_ts),
            ..Default::default()
        },
    );

    let cleaned_count = daemon.state.sessions.clean_expired_merged_worktrees().await;
    assert_eq!(cleaned_count, 1);
    assert!(wt_shared.exists(), "shared worktree must be preserved");
    assert!(!wt_clean.exists(), "clean merged expired worktree must be removed");
    let updated_clean = daemon.state.store.get_thread(&th_clean.id).unwrap();
    assert!(updated_clean.worktree_path.is_none());
    assert!(updated_clean.branch.is_none());

    daemon.close().await;
}

#[tokio::test]
async fn test_static_fallback_path_containment() {
    let dir = TempDir::new().unwrap();
    let outer = TempDir::new().unwrap();
    let dist = outer.path().join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(outer.path().join("secret.txt"), "OUTSIDE_SECRET").unwrap();
    std::fs::write(dist.join("index.html"), "<html>INDEX_OK</html>").unwrap();

    let mut opts = isolated_options(&dir);
    opts.web_dist_dir = Some(dist.clone());
    let daemon = start_daemon(opts).await.unwrap();
    let client = reqwest::Client::new();

    // Normal index
    let res = client.get(format!("{}/", daemon.url)).send().await.unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.text().await.unwrap(), "<html>INDEX_OK</html>");

    // Traversal attempt must NOT leak outside file; falls back to contained index.html
    let res = client
        .get(format!("{}/..%2fsecret.txt", daemon.url))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let body = res.text().await.unwrap();
    assert!(!body.contains("OUTSIDE_SECRET"));
    assert_eq!(body, "<html>INDEX_OK</html>");

    // If index.html is removed, fallback must return 404
    std::fs::remove_file(dist.join("index.html")).unwrap();
    let res = client.get(format!("{}/anything", daemon.url)).send().await.unwrap();
    assert_eq!(res.status().as_u16(), 404);

    daemon.close().await;
}

fn test_thread_input(env_id: &str, title: &str) -> CreateThreadRecordInput {
    CreateThreadRecordInput {
        id: None,
        environment_id: env_id.to_owned(),
        environment_name: "test".to_string(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: None,
        title: title.to_string(),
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
    }
}

#[test]
fn old_failures_that_were_read_are_no_news_after_an_update() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("dismissed.db");
    let store = DaemonStore::open(&path).unwrap();
    let env = store.get_environment_id();
    let failed = |title: &str, unread: bool| {
        let thread = store.create_thread(test_thread_input(&env, title));
        let patch = ThreadPatch { status: Some(ThreadStatus::Error), unread: Some(unread), ..Default::default() };
        store.update_thread(&thread.id, patch).unwrap();
        thread.id
    };
    let (read, unread) = (failed("read", false), failed("unread", true));
    drop(store);
    // As an older version left it.
    rusqlite::Connection::open(&path).unwrap().execute("ALTER TABLE threads DROP COLUMN dismissed", []).unwrap();
    let store = DaemonStore::open(&path).unwrap();
    let dismissed = |id: &str| store.get_thread(id).unwrap().dismissed;
    assert!(dismissed(&read) && !dismissed(&unread));

    // Reading changes nothing, and the next turn is news again.
    store.update_thread(&read, ThreadPatch { unread: Some(false), ..Default::default() });
    assert!(dismissed(&read));
    store.update_thread(&read, ThreadPatch { status: Some(ThreadStatus::Running), ..Default::default() });
    assert!(!dismissed(&read));
}

#[test]
fn bot_role_survives_reopen_and_cannot_be_assigned_to_a_worker() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("bots.db");
    let store = DaemonStore::open(&path).unwrap();
    let env = store.get_environment_id();
    let bot = store.create_thread(test_thread_input(&env, "Home"));
    assert!(!bot.bot);
    assert!(store.set_bot(&bot.id, true).unwrap().unwrap().bot);
    let mut child = test_thread_input(&env, "Worker");
    child.parent_thread_id = Some(bot.id.clone());
    let worker = store.create_thread(child);
    assert!(store.set_bot(&worker.id, true).unwrap().is_none());
    drop(store);
    let store = DaemonStore::open(&path).unwrap();
    assert!(store.get_thread(&bot.id).unwrap().bot);
    assert!(!store.set_bot(&bot.id, false).unwrap().unwrap().bot);
}

#[test]
fn test_search_index_coherence_and_oversized_fallback() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("search_test.db");
    let store = DaemonStore::open(&db_path).unwrap();
    let env_id = store.get_environment_id();

    let mk_thread = |title: &str| store.create_thread(test_thread_input(&env_id, title));

    let t1 = mk_thread("t1");
    let t2 = mk_thread("t2");
    let ev1 = store.append_event(
        &t1.id,
        "user_message",
        json!({ "content": "AlphaToken initial payload" }),
        None,
    );

    // 1. Cold search (builds bounded index lazily) + warm search
    let cold_hits = store.search_threads_by_content("alphatoken", 20);
    assert_eq!(cold_hits.len(), 1);
    assert_eq!(cold_hits[0].thread_id, t1.id);
    assert!(cold_hits[0].snippet.contains("AlphaToken"));

    let warm_hits = store.search_threads_by_content("AlphaToken", 20);
    assert_eq!(warm_hits.len(), 1);
    assert_eq!(warm_hits[0].thread_id, t1.id);

    // 2. Append event -> immediately searchable
    store.append_event(
        &t2.id,
        "assistant_message",
        json!({ "content": "BetaToken appended live" }),
        None,
    );
    let beta_hits = store.search_threads_by_content("betatoken", 20);
    assert_eq!(beta_hits.len(), 1);
    assert_eq!(beta_hits[0].thread_id, t2.id);

    // A message is a better place to go to than the newer output of a tool.
    let said = store.append_event(&t1.id, "assistant_message", json!({ "content": "DeltaToken said" }), None);
    store.append_event(&t1.id, "tool_call", json!({ "title": "run", "output": "DeltaToken printed" }), None);
    let delta_hits = store.search_threads_by_content("deltatoken", 20);
    assert_eq!((delta_hits[0].event_id.as_str(), delta_hits[0].seq, delta_hits[0].match_count), (said.id.as_str(), said.seq, 2));
    assert!(delta_hits[0].snippet.contains("said"));

    // 3. Update event payload -> old token gone, new token found
    assert!(store.update_event_payload(&ev1.id, &json!({ "content": "GammaToken replaced payload" })));
    assert!(store.search_threads_by_content("alphatoken", 20).is_empty());
    let gamma_hits = store.search_threads_by_content("gammatoken", 20);
    assert_eq!(gamma_hits.len(), 1);
    assert_eq!(gamma_hits[0].thread_id, t1.id);

    // 4. Delete thread -> hits removed immediately
    assert!(store.delete_thread(&t2.id));
    assert!(store.search_threads_by_content("betatoken", 20).is_empty());

    // 5. Oversized DB (> 8 MiB searchable text) -> gracefully falls back to SQLite query
    let t3 = mk_thread("t3-huge");
    let big_chunk = "z".repeat(120 * 1024);
    for i in 0..80 {
        store.append_event(
            &t3.id,
            "assistant_message",
            json!({ "content": format!("{big_chunk} OversizeNeedle_{i}") }),
            None,
        );
    }
    let over_hits = store.search_threads_by_content("OversizeNeedle_79", 20);
    assert_eq!(over_hits.len(), 1);
    assert_eq!(over_hits[0].thread_id, t3.id);
    assert!(over_hits[0].snippet.contains("OversizeNeedle_79"));
}

#[tokio::test]
async fn test_mcp_compaction_pagination_and_utf8_sizes() {
    let dir = TempDir::new().unwrap();
    let repo_dir = TempDir::new().unwrap();

    // Initialize isolated git repo with 25 dirty files (identical fixture to TS test)
    let run_git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(repo_dir.path())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    };
    run_git(&["init", "-q"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["config", "user.name", "Test User"]);
    std::fs::write(repo_dir.path().join("README.md"), "# Fixture\n").unwrap();
    run_git(&["add", "README.md"]);
    run_git(&["commit", "-q", "-m", "init"]);
    for i in 0..25 {
        std::fs::write(
            repo_dir
                .path()
                .join(format!("changed_module_file_{i:02}.ts")),
            format!("export const value{i} = {i};\n"),
        )
        .unwrap();
    }

    let daemon = start_daemon(isolated_options(&dir)).await.unwrap();
    let client = reqwest::Client::new();

    // Seed cached usage snapshot
    daemon.state.store.upsert_usage_snapshot(&tavcode_daemon::types::ProviderUsageSnapshot {
        environment_id: daemon.state.store.get_environment_id(),
        environment_name: "local".to_string(),
        provider_instance_id: "inst_claude_shared".to_string(),
        provider_instance_name: "claude".to_string(),
        driver: DriverKind::Claude,
        display_name: "Claude".to_string(),
        badge: "CL".to_string(),
        available: true,
        reason: None,
        message: None,
        windows: vec![tavcode_daemon::types::UsageWindow {
            id: "win_5h".to_string(),
            kind: "session".to_string(),
            label: "5h".to_string(),
            used_percent: 22.0,
            resets_at: Some("2026-12-29T12:00:00Z".to_string()),
            model: None,
        }],
        checked_at: "2026-12-29T09:00:00Z".to_string(),
    });

    let thread = daemon.state.store.create_thread(CreateThreadRecordInput {
        id: None,
        environment_id: daemon.state.store.get_environment_id(),
        environment_name: "local".to_string(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: None,
        title: "Heavy MCP Fixture".to_string(),
        cwd: repo_dir.path().to_string_lossy().into_owned(),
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
    let tid = thread.id.clone();
    let mcp_token = daemon.state.sessions.issue_mcp_token(&tid);

    // 1. status_change.commands (~4KB noise)
    let commands: Vec<Value> = (0..40)
        .map(|i| {
            json!({
                "name": format!("cmd_{i}"),
                "description": format!("Slash command description number {i} with extra metadata text"),
            })
        })
        .collect();
    daemon.state.store.append_event(
        &tid,
        "status_change",
        json!({ "status": "commands", "commands": commands }),
        None,
    );

    // 2. Unicode user message
    let unicode_chunk = "測試中文與表情符號🚀🎉🔥";
    let user_ev = daemon.state.store.append_event(
        &tid,
        "user_message",
        json!({ "content": unicode_chunk.repeat(200) }),
        None,
    );

    // 3. Giant 72KB write_file tool_call
    let big_file_content = "const line = 'payload_data_0123456789';\n".repeat(600);
    let write_tool_ev = daemon.state.store.append_event(
        &tid,
        "tool_call",
        json!({
            "toolCallId": "tc_write_huge",
            "name": "write_file",
            "title": "Write src/generated/big.ts",
            "status": "completed",
            "locations": [{ "path": "src/generated/big.ts" }],
            "args": { "path": "src/generated/big.ts", "content": big_file_content },
            "rawInput": { "path": "src/generated/big.ts", "content": big_file_content },
            "content": big_file_content,
        }),
        None,
    );

    // 4. 15 consecutive tool_call events
    for i in 0..15 {
        daemon.state.store.append_event(
            &tid,
            "tool_call",
            json!({
                "toolCallId": format!("tc_mid_{i}"),
                "name": "read_file",
                "title": format!("Read file {i}"),
                "status": "completed",
                "rawOutput": "x".repeat(2000),
            }),
            None,
        );
    }

    // 5. Thinking + 3 assistant messages
    daemon.state.store.append_event(
        &tid,
        "thinking_delta",
        json!({ "text": "思考過程🧠".repeat(200) }),
        None,
    );
    let msg1 = daemon.state.store.append_event(
        &tid,
        "assistant_message",
        json!({ "content": format!("階段一完成：{}", unicode_chunk.repeat(120)) }),
        None,
    );
    let msg2 = daemon.state.store.append_event(
        &tid,
        "assistant_message",
        json!({ "content": format!("階段二完成：{}", unicode_chunk.repeat(120)) }),
        None,
    );
    let final_report = format!("最終報告：{}", unicode_chunk.repeat(180));
    let msg3 = daemon.state.store.append_event(
        &tid,
        "assistant_message",
        json!({ "content": final_report }),
        None,
    );

    // 6. Trailing tool_call only
    let trailing_tool = daemon.state.store.append_event(
        &tid,
        "tool_call",
        json!({
            "toolCallId": "tc_tail",
            "name": "run_command",
            "title": "Final cleanup",
            "status": "completed",
            "output": "done",
        }),
        None,
    );

    let call_tool = |name: &'static str, arguments: Value| {
        let client = client.clone();
        let url = format!("{}/mcp", daemon.url);
        let token = mcp_token.clone();
        async move {
            let res: Value = client
                .post(url)
                .bearer_auth(token)
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": name, "arguments": arguments }
                }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let text = res["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_string();
            let parsed: Value = serde_json::from_str(&text).unwrap();
            (text, parsed)
        }
    };

    // A. Compact wire JSON & mode=status
    let (status_text, status_val) = call_tool(
        "thread_read",
        json!({ "threadId": tid, "mode": "status" }),
    )
    .await;
    assert!(!status_text.contains("\n  "), "wire JSON must be compact");
    assert_eq!(status_val["mode"], "status");
    assert_eq!(status_val["lastSeq"], trailing_tool.seq);
    assert_eq!(status_val["toolCalls"], 17);
    assert_eq!(status_val["lastMessage"]["seq"], msg3.seq);
    assert_eq!(status_val["lastMessage"]["truncated"], true);
    assert!(status_val["lastMessage"]["content"]
        .as_str()
        .unwrap()
        .ends_with('…'));
    assert!(status_text.len() < 2000);

    // B. Overview omits git changedFiles by default; includeDiff=true returns them
    let (ov_compact_text, ov_compact) = call_tool(
        "thread_read",
        json!({ "threadId": tid, "mode": "overview" }),
    )
    .await;
    assert!(ov_compact["diffSummary"].get("changedFiles").is_none());
    let (ov_diff_text, ov_diff) = call_tool(
        "thread_read",
        json!({ "threadId": tid, "mode": "overview", "includeDiff": true }),
    )
    .await;
    assert!(ov_diff["diffSummary"]["changedFiles"].as_array().unwrap().len() >= 25);
    assert!(ov_compact_text.len() < ov_diff_text.len());

    // C. Range pagination under tight maxBytes spans 15 tools with zero skips/duplicates
    let mut seen_seqs: Vec<i64> = Vec::new();
    let mut cursor: i64 = 0;
    for _ in 0..20 {
        let (_text, page) = call_tool(
            "thread_read",
            json!({ "threadId": tid, "mode": "range", "afterSeq": cursor, "limit": 10, "maxBytes": 2200 }),
        )
        .await;
        for ev in page["events"].as_array().unwrap() {
            let seq = ev["seq"].as_i64().unwrap();
            assert!(seq > cursor);
            assert_ne!(ev["kind"], "status_change");
            assert_ne!(ev["kind"], "tool_call");
            seen_seqs.push(seq);
        }
        cursor = page["nextSeq"].as_i64().unwrap();
        if !page["hasMore"].as_bool().unwrap() {
            break;
        }
    }
    assert_eq!(seen_seqs, vec![user_ev.seq, msg1.seq, msg2.seq, msg3.seq]);
    assert_eq!(cursor, trailing_tool.seq);

    // Filtered empty page after last text message
    let (_empty_text, empty_page) = call_tool(
        "thread_read",
        json!({ "threadId": tid, "mode": "range", "afterSeq": msg3.seq, "includeTools": false }),
    )
    .await;
    assert!(empty_page["events"].as_array().unwrap().is_empty());
    assert_eq!(empty_page["hasMore"], false);
    assert_eq!(empty_page["nextSeq"], trailing_tool.seq);

    // D. Range includeTools compact vs full raw 72KB write_file
    let (range_tools_text, range_tools) = call_tool(
        "thread_read",
        json!({ "threadId": tid, "mode": "range", "afterSeq": 0, "limit": 12, "includeTools": true }),
    )
    .await;
    let write_compact = range_tools["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["seq"] == write_tool_ev.seq)
        .unwrap();
    assert_eq!(write_compact["payload"]["name"], "write_file");
    assert_eq!(write_compact["payload"]["status"], "completed");
    assert_eq!(write_compact["payload"]["toolCallId"], "tc_write_huge");
    assert!(write_compact["payload"].get("args").is_none());
    assert!(write_compact["payload"].get("rawInput").is_none());
    assert!(write_compact["payload"].get("content").is_none());
    assert_eq!(write_compact["truncated"], true);

    let (range_full_text, range_full) = call_tool(
        "thread_read",
        json!({
            "threadId": tid,
            "mode": "range",
            "afterSeq": write_tool_ev.seq - 1,
            "limit": 1,
            "includeTools": true,
            "full": true
        }),
    )
    .await;
    assert_eq!(range_full["events"].as_array().unwrap().len(), 1);
    assert_eq!(range_full["events"][0]["seq"], write_tool_ev.seq);
    assert_eq!(range_full["events"][0]["payload"]["content"], big_file_content);
    assert!(range_tools_text.len() < 7500);
    assert!(range_full_text.len() > 70_000);

    // E. delegate_status preserves full final report, compacts tools, avoids duplication
    let (del_default_text, del_default) =
        call_tool("delegate_status", json!({ "threadId": tid })).await;
    assert_eq!(del_default["lastMessage"], final_report);
    assert_eq!(del_default["lastSeq"], trailing_tool.seq);
    assert_eq!(del_default["toolCalls"], 17);

    let (del_tools_text, del_tools) = call_tool(
        "delegate_status",
        json!({ "threadId": tid, "includeTools": true }),
    )
    .await;
    let dup_last = del_tools["process"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["seq"] == msg3.seq)
        .unwrap();
    assert_eq!(dup_last["payload"]["sameAsLastMessage"], true);
    assert!(del_tools_text.len() < 20_000);

    // F. tool_search broad vs exact
    let (broad_text, broad) = call_tool("tool_search", json!({ "query": "thread" })).await;
    assert!(broad["tools"].as_array().unwrap().len() >= 5);
    assert!(broad["tools"][0].get("inputSchema").is_none());
    assert!(broad.get("hint").and_then(|v| v.as_str()).is_some());

    let (exact_text, exact) = call_tool("tool_search", json!({ "query": "thread_read" })).await;
    assert_eq!(exact["tools"].as_array().unwrap().len(), 1);
    assert_eq!(exact["tools"][0]["name"], "thread_read");
    assert!(exact["tools"][0]["inputSchema"]["properties"]["full"].is_object());
    assert!(exact["tools"][0]["inputSchema"]["properties"]["includeDiff"].is_object());

    // G. list_instances compact yet preserves models & usage
    let (inst_text, inst_val) = call_tool("list_instances", json!({})).await;
    let claude = inst_val["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "inst_claude_shared")
        .unwrap();
    assert_eq!(claude["badge"], "CL");
    assert_eq!(claude["configMode"], "shared");
    assert_eq!(claude["usage"]["available"], true);
    assert!(claude["usage"].get("providerInstanceId").is_none());
    assert!(claude["usage"].get("badge").is_none());
    assert_eq!(claude["usage"]["windows"][0]["usedPercent"], 22.0);

    println!(
        "{}",
        json!({
            "rustFixtureUtf8Bytes": {
                "threadReadStatus": status_text.len(),
                "threadReadOverviewCompact": ov_compact_text.len(),
                "threadReadOverviewWithDiff": ov_diff_text.len(),
                "threadReadRangeToolsCompact12": range_tools_text.len(),
                "threadReadRangeWriteFull1": range_full_text.len(),
                "delegateStatusDefault": del_default_text.len(),
                "delegateStatusIncludeTools": del_tools_text.len(),
                "toolSearchBroadThread": broad_text.len(),
                "toolSearchExactThreadRead": exact_text.len(),
                "listInstances": inst_text.len(),
            }
        })
    );
}

#[tokio::test]
async fn token_usage_reads_new_logs_and_outlives_them() {
    let dir = TempDir::new().unwrap();
    let logs = dir.path().join("host-home/.claude/projects/demo");
    std::fs::create_dir_all(&logs).unwrap();
    let line = json!({
        "type": "assistant", "requestId": "r1", "timestamp": chrono::Utc::now().to_rfc3339(),
        "message": { "id": "m1", "model": "claude-opus-5-6", "usage": {
            "input_tokens": 3, "output_tokens": 5,
            "cache_read_input_tokens": 7, "cache_creation_input_tokens": 11 } }
    });
    // The CLI repeats one response on several lines.
    std::fs::write(logs.join("a.jsonl"), format!("{line}\n{line}\n")).unwrap();

    let price = json!({ "claude-opus-5-6": { "input_cost_per_token": 1.0, "output_cost_per_token": 2.0 } });
    std::fs::write(dir.path().join("model-prices.json"), price.to_string()).unwrap();

    let daemon = start_daemon(isolated_options(&dir)).await.unwrap();
    // Shared accounts follow this computer's real home; only the test's own folder is wanted.
    for inst in daemon.state.store.list_provider_instances() {
        daemon.state.store.delete_provider_instance(&inst.id);
    }
    let client = reqwest::Client::new();
    let url = format!("{}/api/usage/tokens", daemon.url);
    let before: Value = client.get(&url).send().await.unwrap().json().await.unwrap();
    assert_eq!(before["rows"], json!([]));

    let refresh = || async {
        let sent = client.post(format!("{url}/refresh?days=7")).send().await.unwrap();
        sent.json::<Value>().await.unwrap()
    };
    let first = refresh().await;
    let rows = first["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (&rows[0]["input"], &rows[0]["output"], &rows[0]["cacheRead"], &rows[0]["cacheWrite"]),
        (&json!(3), &json!(5), &json!(7), &json!(11))
    );
    assert_eq!(rows[0]["day"], first["today"]);
    assert_eq!(rows[0]["cost"], json!(31.0));

    std::fs::remove_file(logs.join("a.jsonl")).unwrap();
    assert_eq!(refresh().await["rows"], first["rows"]);
}

#[tokio::test]
async fn old_clients_never_receive_unknown_drivers_on_rest_ws_or_mcp() {
    use tokio_tungstenite::tungstenite::{
        client::IntoClientRequest,
        http::header::{HeaderName, HeaderValue},
    };

    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(isolated_options(&dir)).await.unwrap();

    // Create instances for all three new drivers.
    let create = |driver: &str| {
        let input = json!({ "name": driver, "driver": driver, "configMode": "isolated" });
        daemon.state.instances.create(serde_json::from_value(input).unwrap()).unwrap()
    };
    let (oc, pi, _grok) = (create("opencode"), create("pi"), create("grok"));

    let claude_inst = daemon
        .state
        .instances
        .list()
        .into_iter()
        .find(|i| i.driver == DriverKind::Claude)
        .unwrap();
    let claude_thread = daemon.state.store.create_thread(CreateThreadRecordInput {
        id: Some("thr_legacy_claude".into()),
        environment_id: daemon.state.store.get_environment_id(),
        environment_name: "local".into(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: None,
        title: "legacy-search-needle".into(),
        cwd: dir.path().to_string_lossy().into_owned(),
        worktree_path: None,
        branch: None,
        base_commit: None,
        provider_instance_id: claude_inst.id.clone(),
        provider_instance_name: claude_inst.name.clone(),
        provider_driver: DriverKind::Claude,
        provider_badge: "CL".into(),
        model: "default".into(),
        thinking_level: ThinkingLevel::Medium,
        runtime_mode: RuntimeMode::Auto,
        acp_session_id: None,
        status: None,
    });
    let pi_thread = daemon.state.store.create_thread(CreateThreadRecordInput {
        id: Some("thr_new_pi".into()),
        environment_id: daemon.state.store.get_environment_id(),
        environment_name: "local".into(),
        project_id: None,
        project_name: None,
        project_monogram: None,
        parent_thread_id: None,
        title: "legacy-search-needle".into(),
        cwd: dir.path().to_string_lossy().into_owned(),
        worktree_path: None,
        branch: None,
        base_commit: None,
        provider_instance_id: pi.id.clone(),
        provider_instance_name: pi.name.clone(),
        provider_driver: DriverKind::Pi,
        provider_badge: "PI".into(),
        model: "default".into(),
        thinking_level: ThinkingLevel::Medium,
        runtime_mode: RuntimeMode::FullAccess,
        acp_session_id: None,
        status: None,
    });
    let pi_event = daemon.state.store.append_event(
        &pi_thread.id,
        "user_message",
        json!({ "content": "legacy-search-needle pi secret" }),
        None,
    );
    let claude_event = daemon.state.store.append_event(
        &claude_thread.id,
        "user_message",
        json!({ "content": "legacy-search-needle claude ok" }),
        None,
    );

    let is_legacy = |d: &str| matches!(d, "claude" | "codex" | "antigravity");
    let http = reqwest::Client::new();

    // An agent that never asks cannot take over a conversation that expects questions.
    let switch = |body: Value| http.patch(format!("{}/api/threads/{}", daemon.url, claude_thread.id)).json(&body).send();
    assert_eq!(switch(json!({ "providerInstanceId": pi.id })).await.unwrap().status(), 400);
    assert_eq!(daemon.state.store.get_thread(&claude_thread.id).unwrap().provider_driver, DriverKind::Claude);
    let lower = http
        .patch(format!("{}/api/threads/{}", daemon.url, pi_thread.id))
        .json(&json!({ "runtimeMode": "auto" }))
        .send()
        .await
        .unwrap();
    assert_eq!(lower.status(), 400);
    let refused = http
        .post(format!("{}/api/threads", daemon.url))
        .json(&json!({ "cwd": dir.path(), "providerInstanceId": pi.id, "runtimeMode": "approval-required" }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);

    // 1. Old client (no drivers header) sees ONLY legacy drivers on REST endpoints.
    let old_boot: Value = http
        .get(format!("{}/api/bootstrap", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(old_boot["runtimes"].as_array().unwrap().len(), 3);
    assert!(old_boot["runtimes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| is_legacy(r["driver"].as_str().unwrap())));
    assert!(old_boot["instances"]
        .as_array()
        .unwrap()
        .iter()
        .all(|i| is_legacy(i["driver"].as_str().unwrap())));
    let old_threads = old_boot["threads"].as_array().unwrap();
    assert_eq!(old_threads.len(), 1);
    assert_eq!(old_threads[0]["id"], claude_thread.id);

    let old_search: Value = http
        .get(format!("{}/api/threads/search?q=legacy-search-needle", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(old_search.as_array().unwrap().len(), 1);
    assert_eq!(old_search[0]["threadId"], claude_thread.id);

    // 2. Old peer calling /mcp without header cannot see or delegate to new drivers.
    let token = daemon.state.store.get_remote_auth_token();
    let old_mcp_insts: Value = http
        .post(format!("{}/mcp", daemon.url))
        .bearer_auth(&token)
        .json(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "list_instances", "arguments": {} }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let inst_payload: Value =
        serde_json::from_str(old_mcp_insts["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap();
    assert!(inst_payload["instances"]
        .as_array()
        .unwrap()
        .iter()
        .all(|i| is_legacy(i["driver"].as_str().unwrap())));

    let old_mcp_del: Value = http
        .post(format!("{}/mcp", daemon.url))
        .bearer_auth(&token)
        .json(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {
                "name": "delegate_task",
                "arguments": { "instance": oc.id, "task": "hello", "cwd": dir.path() }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(old_mcp_del["result"]["isError"], true);

    // 3. New client (with x-tavcode-drivers header) sees ALL 6 runtimes, all instances, and threads.
    let new_boot: Value = http
        .get(format!("{}/api/bootstrap", daemon.url))
        .header(DRIVERS_HEADER, DriverKind::ALL_HEADER_VALUE)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(new_boot["runtimes"].as_array().unwrap().len(), 6);
    assert!(new_boot["instances"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["driver"] == "opencode"));
    assert_eq!(new_boot["threads"].as_array().unwrap().len(), 2);

    // 4. WebSocket: old socket never receives new drivers or hidden thread events; new socket gets all.
    let ws_base = daemon.url.replacen("http://", "ws://", 1);
    let (mut old_ws, _) = tokio_tungstenite::connect_async(format!("{ws_base}/ws"))
        .await
        .unwrap();
    let mut new_req = format!("{ws_base}/ws").into_client_request().unwrap();
    new_req.headers_mut().insert(
        HeaderName::from_static(DRIVERS_HEADER),
        HeaderValue::from_static(DriverKind::ALL_HEADER_VALUE),
    );
    let (mut new_ws, _) = tokio_tungstenite::connect_async(new_req).await.unwrap();

    // Drain initial Hello on both sockets.
    let _ = old_ws.next().await.unwrap().unwrap();
    let _ = new_ws.next().await.unwrap().unwrap();

    // Broadcast mixed updates + hidden Pi thread events + visible Claude sentinel.
    daemon.state.broadcast(&WsServerMessage::RuntimesUpdated {
        runtimes: daemon.state.runtimes.list(),
    });
    daemon.state.broadcast(&WsServerMessage::InstancesUpdated {
        instances: daemon.state.instances.list(),
    });
    daemon.state.broadcast(&WsServerMessage::ThreadUpsert {
        thread: pi_thread.clone(),
        reply: None,
    });
    daemon.state.broadcast_thread_event(&pi_event);
    daemon.state.broadcast(&WsServerMessage::ThreadUpsert {
        thread: claude_thread.clone(),
        reply: None,
    });
    daemon.state.broadcast_thread_event(&claude_event);

    let mut old_msgs = Vec::new();
    while let Ok(Some(Ok(Message::Text(txt)))) =
        tokio::time::timeout(std::time::Duration::from_secs(2), old_ws.next()).await
    {
        let val: Value = serde_json::from_str(&txt).unwrap();
        let done = val["type"] == "thread_event"
            && val["event"]["threadId"] == claude_thread.id;
        old_msgs.push(val);
        if done {
            break;
        }
    }
    let old_rt = old_msgs
        .iter()
        .find(|m| m["type"] == "runtimes_updated")
        .unwrap();
    assert_eq!(old_rt["runtimes"].as_array().unwrap().len(), 3);
    assert!(old_rt["runtimes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| is_legacy(r["driver"].as_str().unwrap())));
    let old_inst = old_msgs
        .iter()
        .find(|m| m["type"] == "instances_updated")
        .unwrap();
    assert!(old_inst["instances"]
        .as_array()
        .unwrap()
        .iter()
        .all(|i| is_legacy(i["driver"].as_str().unwrap())));
    assert!(!old_msgs
        .iter()
        .any(|m| m["type"] == "thread_upsert" && m["thread"]["id"] == pi_thread.id));
    assert!(!old_msgs
        .iter()
        .any(|m| m["type"] == "thread_event" && m["event"]["threadId"] == pi_thread.id));
    assert!(old_msgs
        .iter()
        .any(|m| m["type"] == "thread_event" && m["event"]["threadId"] == claude_thread.id));

    let mut new_msgs = Vec::new();
    while let Ok(Some(Ok(Message::Text(txt)))) =
        tokio::time::timeout(std::time::Duration::from_secs(2), new_ws.next()).await
    {
        let val: Value = serde_json::from_str(&txt).unwrap();
        let done = val["type"] == "thread_event"
            && val["event"]["threadId"] == claude_thread.id;
        new_msgs.push(val);
        if done {
            break;
        }
    }
    let new_rt = new_msgs
        .iter()
        .find(|m| m["type"] == "runtimes_updated")
        .unwrap();
    assert_eq!(new_rt["runtimes"].as_array().unwrap().len(), 6);
    assert!(new_msgs
        .iter()
        .any(|m| m["type"] == "thread_upsert" && m["thread"]["id"] == pi_thread.id));
    assert!(new_msgs
        .iter()
        .any(|m| m["type"] == "thread_event" && m["event"]["threadId"] == pi_thread.id));

    daemon.close().await;
}

//! What agents may do through the built-in tools, on this device and on paired ones.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tavcode_daemon::server::{start_daemon, DaemonServerOptions, RunningDaemon};
use tavcode_daemon::types::RuntimeMode;
use tempfile::TempDir;

async fn start(dir: &TempDir, port: u16) -> RunningDaemon {
    start_daemon(DaemonServerOptions {
        app_data_dir: Some(dir.path().to_path_buf()),
        host_home: dir.path().join("host-home"),
        host: "127.0.0.1".into(),
        port,
        web_dist_dir: None,
        ui_dist_dir: None,
        extra_theme_dirs: vec![],
        enable_background_timers: false,
    })
    .await
    .unwrap()
}

async fn post(daemon: &RunningDaemon, path: &str, body: Value) -> Value {
    let res = reqwest::Client::new()
        .post(format!("{}{path}", daemon.url))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert!(res.status().is_success(), "{path}: {}", res.text().await.unwrap());
    res.json().await.unwrap()
}

async fn add_mock_agent(daemon: &RunningDaemon) -> String {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mock_acp.mjs");
    let agent = post(daemon, "/api/instances", json!({
        "name": "mock-acp",
        "displayName": "Mock ACP",
        "driver": "claude",
        "configMode": "isolated",
        "command": which::which("node").unwrap(),
        "launchArgs": [script],
    }))
    .await;
    agent["id"].as_str().unwrap().into()
}

async fn add_thread(daemon: &RunningDaemon, dir: &TempDir, agent: &str, title: &str, mode: &str) -> String {
    let thread = post(daemon, "/api/threads", json!({
        "cwd": dir.path(), "providerInstanceId": agent, "title": title, "runtimeMode": mode,
    }))
    .await;
    thread["id"].as_str().unwrap().into()
}

/// Calls a tool as the agent of a thread. An error result comes back as `Err`.
async fn call(daemon: &RunningDaemon, thread: &str, name: &str, args: Value) -> Result<Value, String> {
    let res: Value = reqwest::Client::new()
        .post(format!("{}/mcp", daemon.url))
        .bearer_auth(daemon.state.sessions.issue_mcp_token(thread))
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let body: Value = serde_json::from_str(res["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    match res["result"]["isError"] == true {
        true => Err(body["error"].as_str().unwrap().into()),
        false => Ok(body),
    }
}

async fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn events(daemon: &RunningDaemon, thread: &str, kind: &str) -> Vec<Value> {
    let all = daemon.state.store.get_thread_events(thread, 0, 2000, 0);
    all.into_iter().filter(|e| e.kind == kind).map(|e| e.payload).collect()
}

fn mode_of(daemon: &RunningDaemon, id: &Value) -> RuntimeMode {
    daemon.state.store.get_thread(id.as_str().unwrap()).unwrap().runtime_mode
}

#[tokio::test]
async fn agents_cannot_hand_out_more_permissions_than_they_have() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let careful = add_thread(&daemon, &dir, &agent, "careful", "approval-required").await;
    let open = add_thread(&daemon, &dir, &agent, "open", "full-access").await;

    for tool in ["delegate_task", "thread_create"] {
        let args = json!({ "instance": "mock-acp", "task": "hello" });
        let made = call(&daemon, &careful, tool, args.clone()).await.unwrap();
        let id = if tool == "delegate_task" { &made["childThreadId"] } else { &made["threadId"] };
        assert_eq!(mode_of(&daemon, id), RuntimeMode::ApprovalRequired, "{tool} keeps the caller's mode");

        let mut more = args.clone();
        more["runtimeMode"] = json!("full-access");
        let refused = call(&daemon, &careful, tool, more.clone()).await.unwrap_err();
        assert!(refused.contains("exceeds"), "{refused}");
        assert!(call(&daemon, &open, tool, more).await.is_ok());

        let mut less = args.clone();
        less["runtimeMode"] = json!("auto-accept-edits");
        let made = call(&daemon, &open, tool, less).await.unwrap();
        let id = if tool == "delegate_task" { &made["childThreadId"] } else { &made["threadId"] };
        assert_eq!(mode_of(&daemon, id), RuntimeMode::AutoAcceptEdits);

        let mut typo = args;
        typo["runtimeMode"] = json!("everything");
        assert!(call(&daemon, &open, tool, typo).await.is_err());
    }

    // A prompt runs with the permissions of the thread it is sent to.
    let send = |to: &str| json!({ "threadId": to, "message": "hello" });
    assert!(call(&daemon, &careful, "thread_send", send(&open)).await.unwrap_err().contains("above"));
    assert!(call(&daemon, &open, "thread_send", send(&careful)).await.is_ok());
    // The same through the deferred tool wrapper, and later through a schedule.
    let wrapped = json!({ "name": "thread_send", "arguments": send(&open) });
    assert!(call(&daemon, &careful, "tool_call", wrapped).await.is_err());
    let later = json!({ "threadId": open, "prompt": "hello", "delaySeconds": 60 });
    assert!(call(&daemon, &careful, "schedule_task", later.clone()).await.is_err());
    let task = call(&daemon, &open, "schedule_task", later).await.unwrap();
    let change = json!({ "taskId": task["task"]["id"], "prompt": "other" });
    assert!(call(&daemon, &careful, "schedule_update", change).await.is_err());
    assert!(call(&daemon, &careful, "schedule_run_now", json!({ "taskId": task["task"]["id"] })).await.is_err());

    let server = json!({ "action": "upsert", "name": "extra", "type": "stdio", "command": "node" });
    assert!(call(&daemon, &careful, "mcp_server_update", server.clone()).await.is_err());
    assert!(call(&daemon, &careful, "mcp_server_update", json!({ "action": "list" })).await.is_ok());
    assert!(call(&daemon, &open, "mcp_server_update", server).await.is_ok());

    daemon.close().await;
}

#[tokio::test]
async fn schedules_can_be_changed_paused_and_run_now() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let thread = add_thread(&daemon, &dir, &agent, "timer", "auto").await;
    let store = daemon.state.store.clone();

    let made = call(&daemon, &thread, "schedule_task", json!({ "prompt": "first", "cron": "0 9 * * *" })).await.unwrap();
    let id = made["task"]["id"].clone();
    let update = async |fields: Value| {
        let mut args = fields;
        args["taskId"] = id.clone();
        call(&daemon, &thread, "schedule_update", args).await.map(|r| r["task"].clone())
    };

    let changed = update(json!({ "prompt": "second" })).await.unwrap();
    assert_eq!((&changed["prompt"], &changed["cron"], &changed["runAt"]), (&json!("second"), &json!("0 9 * * *"), &made["task"]["runAt"]));
    assert_ne!(update(json!({ "cron": "30 10 * * *" })).await.unwrap()["runAt"], made["task"]["runAt"]);
    assert!(update(json!({ "cron": "nonsense" })).await.is_err());
    assert!(update(json!({ "cron": "* * * * *", "delaySeconds": 5 })).await.is_err());

    // A paused task stays listed, but is never due.
    assert_eq!(update(json!({ "enabled": false })).await.unwrap()["paused"], true);
    let far = "2999-01-01T00:00:00.000Z";
    assert!(store.list_due_scheduled_tasks(far).is_empty());
    let listed = call(&daemon, &thread, "schedule_list", json!({})).await.unwrap();
    assert_eq!(listed["tasks"][0]["paused"], true);
    assert_eq!(update(json!({ "enabled": true })).await.unwrap()["paused"], false);
    assert_eq!(store.list_due_scheduled_tasks(far).len(), 1);

    // Running a repeating task now keeps its next time.
    let before = store.get_scheduled_task(id.as_str().unwrap()).unwrap();
    let ran = call(&daemon, &thread, "schedule_run_now", json!({ "taskId": id })).await.unwrap();
    assert_eq!((&ran["task"]["runs"], &ran["task"]["active"]), (&json!(1), &json!(true)));
    assert_eq!(ran["task"]["runAt"], before.run_at);
    wait_for("the scheduled prompt", || {
        events(&daemon, &thread, "assistant_message").iter().any(|p| p["content"].as_str().unwrap().contains("(second)"))
    })
    .await;
    assert!(update(json!({ "maxRuns": 1 })).await.is_err());
    assert_eq!(update(json!({ "maxRuns": 3 })).await.unwrap()["maxRuns"], 3);

    // Turned into a single run, it ends after that run.
    assert_eq!(update(json!({ "delaySeconds": 600 })).await.unwrap()["cron"], Value::Null);
    let ran = call(&daemon, &thread, "schedule_run_now", json!({ "taskId": id })).await.unwrap();
    assert_eq!(ran["task"]["active"], false);
    assert!(update(json!({ "prompt": "late" })).await.unwrap_err().contains("ended"));

    daemon.close().await;
}

#[tokio::test]
async fn conversations_are_found_by_title_and_content() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let asking = add_thread(&daemon, &dir, &agent, "更新機制 asking", "auto").await;
    let titled = add_thread(&daemon, &dir, &agent, "更新機制", "auto").await;
    let said = add_thread(&daemon, &dir, &agent, "other", "auto").await;
    let store = &daemon.state.store;
    store.append_event(&said, "user_message", json!({ "content": "我們討論一下更新機制怎麼做" }), None);
    store.append_event(&said, "assistant_message", json!({ "content": "The installer checks latest.yml" }), None);

    let search = async |query: &str| {
        let found = call(&daemon, &asking, "thread_search", json!({ "query": query })).await.unwrap();
        found["threads"].as_array().unwrap().clone()
    };
    let found = search("更新機制").await;
    let ids: Vec<_> = found.iter().map(|t| t["id"].as_str().unwrap()).collect();
    assert_eq!(ids, [titled.as_str(), said.as_str()], "title first, without the thread that asks");
    assert!(found[1]["snippet"].as_str().unwrap().contains("更新機制"));
    // The words are in different messages.
    assert_eq!(search("latest.yml 討論").await[0]["id"], said);
    assert!(search("latest.yml nowhere").await.is_empty());
    // Inside one conversation, as before.
    let inside = call(&daemon, &asking, "thread_search", json!({ "threadId": said, "query": "installer" })).await.unwrap();
    assert_eq!(inside["count"], 1);

    daemon.close().await;
}

/// Links both devices. Loopback addresses are not exchanged, so `b` cannot reach `a` by itself.
async fn pair(a: &RunningDaemon, b: &RunningDaemon) -> String {
    let code = post(b, "/api/peers/pair-code", json!({})).await["pairingCode"].clone();
    let peer = post(a, "/api/peers/link", json!({ "urls": [b.url], "pairingCode": code })).await;
    peer["id"].as_str().unwrap().into()
}

fn give_address(b: &RunningDaemon, a: &RunningDaemon) {
    let mut peer = b.state.store.get_peer(&a.state.store.get_environment_id()).unwrap();
    peer.peer.active_url = Some(a.url.clone());
    peer.peer.urls = vec![a.url.clone()];
    peer.peer.status = "online".into();
    b.state.store.upsert_peer(&peer);
}

#[tokio::test]
async fn work_on_another_device_reports_back() {
    let (dir_a, dir_b) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (a, b) = (start(&dir_a, 0).await, start(&dir_b, 0).await);
    let (agent_a, agent_b) = (add_mock_agent(&a).await, add_mock_agent(&b).await);
    let device = pair(&a, &b).await;
    give_address(&b, &a);
    let parent = add_thread(&a, &dir_a, &agent_a, "parent", "auto-accept-edits").await;
    let on_b = |fields: Value| {
        let mut args = fields;
        args["environment"] = json!(device);
        args
    };

    let work = json!({ "instance": "mock-acp", "task": "hello", "title": "Far away", "cwd": dir_b.path() });
    let mut more = on_b(work.clone());
    more["runtimeMode"] = json!("full-access");
    assert!(call(&a, &parent, "delegate_task", more).await.unwrap_err().contains("exceeds"));

    let child = call(&a, &parent, "delegate_task", on_b(work)).await.unwrap();
    let child_id = child["childThreadId"].as_str().unwrap().to_string();
    assert_eq!((&child["environmentId"], &child["reportsBack"]), (&json!(device), &json!(true)));
    assert_eq!(mode_of(&b, &child["childThreadId"]), RuntimeMode::AutoAcceptEdits);
    assert_eq!(events(&a, &parent, "subagent_spawned")[0]["childThreadId"], child["childThreadId"]);

    // The report shows in the conversation and wakes the agent.
    wait_for("the report", || events(&a, &parent, "subagent_completed").len() == 1).await;
    let report = &events(&a, &parent, "subagent_completed")[0];
    assert_eq!((&report["outcome"], &report["environmentId"]), (&json!("completed"), &json!(device)));
    wait_for("the agent to answer the report", || {
        events(&a, &parent, "assistant_message").iter().any(|p| p["content"].as_str().unwrap().contains("[Subagent "))
    })
    .await;
    wait_for("an empty outbox", || b.state.store.list_pending_reports().is_empty()).await;

    // Progress, follow-ups, search and cancel reach that device too.
    let status = call(&a, &parent, "delegate_status", on_b(json!({ "threadId": child_id }))).await.unwrap();
    assert!(status["lastMessage"].as_str().unwrap().contains("mock ACP"));
    let found = call(&a, &parent, "thread_search", on_b(json!({ "query": "Far away" }))).await.unwrap();
    assert_eq!(found["threads"][0]["id"], json!(child_id));
    let open = add_thread(&b, &dir_b, &agent_b, "open", "full-access").await;
    let refused = call(&a, &parent, "thread_send", on_b(json!({ "threadId": open, "message": "hello" }))).await;
    assert!(refused.unwrap_err().contains("above"));
    call(&a, &parent, "thread_send", on_b(json!({ "threadId": child_id, "message": "slow_stop" }))).await.unwrap();
    call(&a, &parent, "delegate_cancel", on_b(json!({ "threadId": child_id }))).await.unwrap();
    wait_for("the stop report", || {
        events(&a, &parent, "subagent_completed").last().is_some_and(|r| r["outcome"] == "stopped")
    })
    .await;

    // A report that finds this device switched off arrives once it is back.
    let seen = events(&a, &parent, "subagent_completed").len();
    let port = a.port;
    a.close().await;
    post(&b, &format!("/api/threads/{child_id}/messages"), json!({ "content": "hello" })).await;
    wait_for("a waiting report", || b.state.store.list_pending_reports().len() == 1).await;
    let a = start(&dir_a, port).await;
    wait_for("the late report", || events(&a, &parent, "subagent_completed").len() == seen + 1).await;
    wait_for("an empty outbox", || b.state.store.list_pending_reports().is_empty()).await;

    a.close().await;
    b.close().await;
}

#[tokio::test]
async fn reports_are_picked_up_when_the_other_device_has_no_address() {
    let (dir_a, dir_b) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (a, b) = (start(&dir_a, 0).await, start(&dir_b, 0).await);
    let agent_a = add_mock_agent(&a).await;
    add_mock_agent(&b).await;
    let device = pair(&a, &b).await;
    let parent = add_thread(&a, &dir_a, &agent_a, "parent", "auto").await;
    let work = json!({ "instance": "mock-acp", "task": "hello", "cwd": dir_b.path(), "environment": device });
    call(&a, &parent, "delegate_task", work).await.unwrap();
    wait_for("a waiting report", || b.state.store.list_pending_reports().len() == 1).await;

    // Asking twice at once must not wake the agent twice.
    tokio::join!(a.state.collect_reports(), a.state.collect_reports());
    a.state.collect_reports().await;
    assert_eq!(events(&a, &parent, "subagent_completed").len(), 1);
    assert!(b.state.store.list_pending_reports().is_empty());

    a.close().await;
    b.close().await;
}

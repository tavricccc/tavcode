//! A daemon with mock agents, for tests of whole features.
#![allow(dead_code)]
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tavcode_daemon::server::{start_daemon, DaemonServerOptions, RunningDaemon};
use tempfile::TempDir;

pub async fn start(dir: &TempDir, port: u16) -> RunningDaemon {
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

pub async fn post(daemon: &RunningDaemon, path: &str, body: Value) -> Value {
    let res = reqwest::Client::new()
        .post(format!("{}{path}", daemon.url))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert!(res.status().is_success(), "{path}: {}", res.text().await.unwrap());
    res.json().await.unwrap()
}

pub async fn add_mock_agent(daemon: &RunningDaemon) -> String {
    add_agent(daemon, "mock-acp", "Mock ACP", &[]).await
}

/// A mock agent of its own, with options for `mock_acp.mjs`.
pub async fn add_agent(daemon: &RunningDaemon, name: &str, display_name: &str, options: &[&str]) -> String {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mock_acp.mjs");
    let args: Vec<_> = std::iter::once(script.to_str().unwrap()).chain(options.iter().copied()).collect();
    let agent = post(daemon, "/api/instances", json!({
        "name": name,
        "displayName": display_name,
        "driver": "claude",
        "configMode": "isolated",
        "showInUsage": false,
        "command": which::which("node").unwrap(),
        "launchArgs": args,
    }))
    .await;
    agent["id"].as_str().unwrap().into()
}

pub async fn add_thread(daemon: &RunningDaemon, dir: &TempDir, agent: &str, title: &str, mode: &str) -> String {
    let thread = post(daemon, "/api/threads", json!({
        "cwd": dir.path(), "providerInstanceId": agent, "title": title, "runtimeMode": mode,
    }))
    .await;
    thread["id"].as_str().unwrap().into()
}

/// Calls a tool as the agent of a thread. An error result comes back as `Err`.
pub async fn call(daemon: &RunningDaemon, thread: &str, name: &str, args: Value) -> Result<Value, String> {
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

pub async fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

pub fn events(daemon: &RunningDaemon, thread: &str, kind: &str) -> Vec<Value> {
    let all = daemon.state.store.get_thread_events(thread, 0, 2000, 0);
    all.into_iter().filter(|e| e.kind == kind).map(|e| e.payload).collect()
}

pub async fn say(daemon: &RunningDaemon, thread: &str, content: &str) {
    post(daemon, &format!("/api/threads/{thread}/messages"), json!({ "content": content })).await;
}

pub fn status(daemon: &RunningDaemon, thread: &str) -> String {
    daemon.state.store.get_thread(thread).unwrap().status.as_str().into()
}

/// The last answer, once there are `count` of them and the conversation rests.
pub async fn answer(daemon: &RunningDaemon, thread: &str, count: usize) -> String {
    wait_for("an answer", || {
        events(daemon, thread, "assistant_message").len() >= count && status(daemon, thread) == "idle"
    })
    .await;
    events(daemon, thread, "assistant_message").last().unwrap()["content"].as_str().unwrap().into()
}

pub async fn select_agent(daemon: &RunningDaemon, thread: &str, agent: &str) {
    let res = reqwest::Client::new()
        .patch(format!("{}/api/threads/{thread}", daemon.url))
        .json(&json!({ "providerInstanceId": agent }))
        .send()
        .await
        .unwrap();
    assert!(res.status().is_success());
}

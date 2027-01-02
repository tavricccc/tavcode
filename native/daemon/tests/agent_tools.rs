//! What agents may do through the built-in tools, on this device and on paired ones.
mod common;

use common::*;
use serde_json::{json, Value};
use tavcode_daemon::server::RunningDaemon;
use tavcode_daemon::types::RuntimeMode;
use tempfile::TempDir;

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

    let server = json!({
        "action": "upsert", "name": "extra", "type": "stdio", "command": "node", "args": ["-e", "process.exit(0)"],
    });
    assert!(call(&daemon, &careful, "mcp_server_update", server.clone()).await.is_err());
    assert!(call(&daemon, &careful, "mcp_server_update", json!({ "action": "list" })).await.is_ok());
    assert!(call(&daemon, &open, "mcp_server_update", server).await.is_ok());

    daemon.close().await;
}

#[tokio::test]
async fn new_mcp_servers_are_checked_and_tried() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let thread = add_thread(&daemon, &dir, &agent, "tools", "full-access").await;
    let change = async |fields: Value| call(&daemon, &thread, "mcp_server_update", fields).await;
    let answers = "process.stdin.once('data', () => console.log(JSON.stringify(\
        { jsonrpc: '2.0', id: 1, result: { serverInfo: { name: process.env.CALLED } } })))";

    let good = change(json!({
        "action": "upsert", "name": "good", "type": "stdio", "command": "node", "args": ["-e", answers],
        "env": [{ "name": "CALLED", "value": "demo" }],
    }))
    .await
    .unwrap();
    assert_eq!(good["connection"], json!({ "ok": true, "server": "demo" }));

    // A server that is down may be back later, so it stays.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let down = json!({ "action": "upsert", "name": "down", "url": format!("http://127.0.0.1:{port}/mcp") });
    assert_eq!(change(down).await.unwrap()["connection"]["ok"], false);
    let web_page = json!({ "action": "upsert", "name": "page", "url": format!("{}/api/health", daemon.url) });
    assert_eq!(change(web_page).await.unwrap()["connection"]["ok"], false);
    assert_eq!(daemon.state.store.get_custom_mcp_servers().len(), 3);
    assert_eq!(change(json!({ "action": "test", "name": "good" })).await.unwrap()["connection"]["ok"], true);

    let unreadable = json!({ "action": "upsert", "name": "good", "url": "https://a.b", "headers": { "X": "y" } });
    assert!(change(unreadable).await.unwrap_err().contains("Nothing was saved"));
    assert!(daemon.state.store.get_custom_mcp_servers().iter().any(|s| s.name == "good" && s.command.is_some()));
    daemon.close().await;
}

#[tokio::test]
async fn agents_stop_only_their_own_programs() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let owner = add_thread(&daemon, &dir, &agent, "owner", "auto").await;
    let other = add_thread(&daemon, &dir, &agent, "other", "full-access").await;
    let mut program = std::process::Command::new("node").args(["-e", "setInterval(() => {}, 1000)"]).spawn().unwrap();
    let server = json!({ "pid": program.id(), "label": "dev server", "port": 5173 });
    call(&daemon, &owner, "register_background_process", server).await.unwrap();

    let seen = call(&daemon, &other, "process_list", json!({})).await.unwrap()["processes"][0].clone();
    assert_eq!((&seen["label"], &seen["ports"], &seen["own"]), (&json!("dev server"), &json!([5173]), &json!(false)));
    let own_only = call(&daemon, &other, "process_list", json!({ "ownOnly": true })).await.unwrap();
    assert_eq!(own_only["processes"], json!([]));
    let stop = json!({ "processId": seen["id"] });
    assert!(call(&daemon, &other, "process_stop", stop.clone()).await.unwrap_err().contains("another conversation"));
    assert!(program.try_wait().unwrap().is_none());

    assert_eq!(call(&daemon, &owner, "process_stop", stop.clone()).await.unwrap()["stopped"], "dev server");
    wait_for("the program to end", || program.try_wait().unwrap().is_some()).await;
    assert!(call(&daemon, &owner, "process_stop", stop).await.is_err());
    daemon.close().await;
}

#[tokio::test]
async fn devices_come_with_their_projects() {
    let (dir_a, dir_b) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (a, b) = (start(&dir_a, 0).await, start(&dir_b, 0).await);
    let (agent_a, agent_b) = (add_mock_agent(&a).await, add_mock_agent(&b).await);
    let device = pair(&a, &b).await;
    let thread = add_thread(&a, &dir_a, &agent_a, "here", "auto").await;
    add_thread(&b, &dir_b, &agent_b, "there", "auto").await;

    let devices = call(&a, &thread, "device_list", json!({})).await.unwrap()["devices"].clone();
    assert_eq!((&devices[0]["thisDevice"], &devices[1]["thisDevice"]), (&json!(true), &json!(false)));
    assert_eq!(devices[1]["id"], json!(device));
    let name = |dir: &TempDir| json!(dir.path().file_name().unwrap().to_str().unwrap());
    assert_eq!(devices[0]["projects"][0]["name"], name(&dir_a));
    assert_eq!(devices[1]["projects"][0]["name"], name(&dir_b));

    b.close().await;
    let mut gone = a.state.store.get_peer(&device).unwrap();
    gone.peer.status = "offline".into();
    a.state.store.upsert_peer(&gone);
    let devices = call(&a, &thread, "device_list", json!({})).await.unwrap()["devices"].clone();
    assert_eq!((&devices[1]["status"], &devices[1]["projects"]), (&json!("offline"), &Value::Null));
    a.close().await;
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

#[tokio::test]
async fn cancelling_a_delegate_drops_what_waits_for_its_quota() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let parent = add_thread(&daemon, &dir, &agent, "parent", "auto").await;
    let worker = add_thread(&daemon, &dir, &agent, "worker", "auto").await;
    let sessions = &daemon.state.sessions;
    sessions.queue_auto_resume(&worker, "go on", None, Some("limit_reached"), None, None).unwrap();
    assert!(daemon.state.store.get_thread(&worker).unwrap().auto_resume.is_some());

    call(&daemon, &parent, "delegate_cancel", json!({ "threadId": worker })).await.unwrap();
    assert!(daemon.state.store.get_thread(&worker).unwrap().auto_resume.is_none());
    assert_eq!(status(&daemon, &worker), "stopped");
}

#[tokio::test]
async fn a_question_closes_when_the_agent_stops_waiting() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let thread = add_thread(&daemon, &dir, &agent, "asker", "auto").await;
    let asks = || daemon.state.store.get_thread(&thread).unwrap().asks;

    let question = call(&daemon, &thread, "request_secret", json!({ "label": "PIN" }));
    let gave_up = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::join!(question, wait_for("the question", asks)).0
    });
    assert!(gave_up.await.is_err());
    wait_for("the question to close", || !asks()).await;
    assert_eq!(events(&daemon, &thread, "secret_resolved")[0]["status"], "cancelled");
}

#[tokio::test]
async fn an_answer_that_comes_after_the_call_wakes_the_agent() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let thread = add_thread(&daemon, &dir, &agent, "asker", "auto").await;
    let sessions = &daemon.state.sessions;
    let moment = std::time::Duration::from_millis(50);
    let hour = std::time::Duration::from_secs(3600);
    let asks = || daemon.state.store.get_thread(&thread).unwrap().asks;

    let id = sessions.request_secret(&thread, "PIN", None, false, hour);
    assert!(sessions.hear_secret(&thread, &id, moment).await.is_ok());
    assert!(asks(), "the prompt outlives the call");

    post(&daemon, &format!("/api/threads/{thread}/secret"), json!({ "requestId": id, "value": "hunter2" })).await;
    assert!(!asks());
    answer(&daemon, &thread, 1).await;
    let told = events(&daemon, &thread, "user_message")[0]["content"].as_str().unwrap().to_owned();
    assert!(told.contains(&id) && !told.contains("hunter2"), "{told}");
    let got = call(&daemon, &thread, "request_secret", json!({ "requestId": id })).await.unwrap();
    assert_eq!(got["value"], "hunter2");
    assert!(call(&daemon, &thread, "request_secret", json!({ "requestId": id })).await.is_err(), "given out once");

    // Nobody answers this one.
    let id = sessions.request_secret(&thread, "PIN", None, false, moment);
    wait_for("the prompt to close", || !asks()).await;
    answer(&daemon, &thread, 2).await;
    assert!(call(&daemon, &thread, "request_secret", json!({ "requestId": id })).await.is_err());
    daemon.close().await;
}

#[tokio::test]
async fn agents_see_and_take_back_what_was_not_sent() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let parent = add_thread(&daemon, &dir, &agent, "parent", "auto").await;
    let other = add_thread(&daemon, &dir, &agent, "other", "auto").await;
    let made = call(&daemon, &parent, "delegate_task", json!({ "instance": "mock-acp", "task": "hello" })).await.unwrap();
    let child = made["childThreadId"].as_str().unwrap().to_owned();
    answer(&daemon, &child, 1).await;

    let sessions = &daemon.state.sessions;
    let hold = |id: &str, text: &str| {
        sessions.queue_auto_resume(id, text, None, Some("limit_reached"), None, None).unwrap();
    };
    for id in [&child, &other] {
        hold(id, "first");
        hold(id, "second");
    }
    let seen = call(&daemon, &parent, "delegate_status", json!({ "threadId": child })).await.unwrap();
    assert_eq!(seen["held"]["sendsItself"], true);
    assert_eq!(seen["held"]["messages"][1]["content"], "second");
    let read = call(&daemon, &parent, "thread_read", json!({ "threadId": child, "mode": "status" })).await.unwrap();
    assert_eq!(read["held"], seen["held"]);

    let change = async |args: Value| call(&daemon, &parent, "thread_pending", args).await;
    let one = &seen["held"]["messages"][0]["messageId"];
    let taken = change(json!({ "threadId": child, "action": "withdraw", "messageId": one })).await.unwrap();
    assert_eq!(taken["withdrawn"][0]["content"], "first");
    assert!(change(json!({ "threadId": child, "action": "withdraw", "messageId": one })).await.is_err());
    let paused = change(json!({ "threadId": child, "action": "pause" })).await.unwrap();
    assert_eq!(paused["pending"]["held"]["sendsItself"], false);
    assert!(change(json!({ "threadId": child, "action": "resume" })).await.is_err(), "only the user can");

    // Somebody else's conversation needs the user's word.
    let mut foreign = json!({ "threadId": other, "action": "withdraw" });
    assert!(change(foreign.clone()).await.unwrap_err().contains("userNamedIt"));
    foreign["userNamedIt"] = json!(true);
    assert_eq!(change(foreign).await.unwrap()["withdrawn"].as_array().unwrap().len(), 2);
    assert!(daemon.state.store.get_thread(&other).unwrap().auto_resume.is_none());

    let cancelled = call(&daemon, &parent, "delegate_cancel", json!({ "threadId": child })).await.unwrap();
    assert_eq!(cancelled["droppedMessages"], 1);
    daemon.close().await;
}

#[tokio::test]
async fn a_stop_by_the_user_pauses_what_is_held() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let sessions = &daemon.state.sessions;
    let past = "2020-01-01T00:00:00Z";
    for reason in ["limit_reached", "manual"] {
        let thread = add_thread(&daemon, &dir, &agent, reason, "auto").await;
        sessions.queue_auto_resume(&thread, "go on", None, Some(reason), Some(past), None).unwrap();
        post(&daemon, &format!("/api/threads/{thread}/stop"), json!({})).await;
        sessions.run_due_auto_resumes().await;

        let held = daemon.state.store.get_thread(&thread).unwrap().auto_resume.expect("the message is kept");
        assert_eq!((held.items[0].content.as_str(), held.automatic), ("go on", Some(false)));
        assert!(events(&daemon, &thread, "user_message").is_empty(), "{reason} was sent");

        sessions.change_recovery(&thread, "resume", &held.updated_at).unwrap();
        sessions.run_due_auto_resumes().await;
        answer(&daemon, &thread, 1).await;
    }
    daemon.close().await;
}

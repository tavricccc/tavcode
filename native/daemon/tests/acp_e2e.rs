use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use std::path::PathBuf;
use tavcode_daemon::html_preview::{preview_html, validate_html_layout};
use tavcode_daemon::server::{start_daemon, DaemonServerOptions};
use tempfile::TempDir;

fn isolated_options(dir: &TempDir) -> DaemonServerOptions {
    DaemonServerOptions {
        app_data_dir: Some(dir.path().to_path_buf()),
        host_home: dir.path().join("host-home"),
        host: "127.0.0.1".to_string(),
        port: 0,
        web_dist_dir: None,
        ui_dist_dir: None,
        extra_theme_dirs: vec![],
        enable_background_timers: false,
    }
}

fn mock_acp_fixture_path() -> String {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .join("tests")
        .join("fixtures")
        .join("mock_acp.mjs")
        .to_string_lossy()
        .into_owned()
}

async fn wait_thread_status(
    client: &reqwest::Client,
    base_url: &str,
    thread_id: &str,
    wanted: &[&str],
) -> Value {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let t: Value = client
            .get(format!("{base_url}/api/threads/{thread_id}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let st = t["status"].as_str().unwrap_or("");
        if wanted.contains(&st) {
            return t;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Timed out waiting for thread {thread_id} status in {wanted:?}, got {st}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
}

#[tokio::test]
async fn test_acp_full_e2e_streaming_approval_form_stop_error_and_mcp_delegate() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(isolated_options(&dir)).await.unwrap();
    let client = reqwest::Client::new();
    let node_bin = which::which("node").expect("node binary required for mock ACP fixture");

    for minutes in [json!(-1), json!(0.5), json!(10081), json!("15"), json!(0), json!(7)] {
        let response = client.patch(format!("{}/api/settings", daemon.url))
            .json(&json!({"agentIdleShutdownMinutes": minutes})).send().await.unwrap();
        if matches!(minutes.as_u64(), Some(0..=10080)) {
            assert_eq!(response.json::<Value>().await.unwrap()["agentIdleShutdownMinutes"], minutes);
        } else {
            assert_eq!(response.status(), 400);
        }
    }

    // 1. Create a provider instance backed by our isolated local mock ACP script
    let inst_resp = client
        .post(format!("{}/api/instances", daemon.url))
        .json(&json!({
            "name": "mock-acp",
            "displayName": "Mock ACP",
            "driver": "claude",
            "configMode": "isolated",
            "command": node_bin.to_string_lossy(),
            "launchArgs": [mock_acp_fixture_path()],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(inst_resp.status().as_u16(), 201);
    let inst: Value = inst_resp.json().await.unwrap();
    let inst_id = inst["id"].as_str().unwrap().to_string();

    // 2. Discover models via short-lived ACP session
    let disc: Value = client
        .post(format!("{}/api/instances/{inst_id}/models", daemon.url))
        .json(&json!({ "cwd": dir.path().to_string_lossy() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(disc["models"].as_array().unwrap().len(), 2);
    assert_eq!(disc["current"], "mock-sonnet");

    // 3. Create thread with initialPrompt="hello" -> verify streaming, tool_call, usage_update, assistant_message
    let created: Value = client
        .post(format!("{}/api/threads", daemon.url))
        .json(&json!({
            "cwd": dir.path().to_string_lossy(),
            "providerInstanceId": inst_id,
            "initialPrompt": "hello",
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let thread_id = created["id"].as_str().unwrap().to_string();

    let settled = wait_thread_status(&client, &daemon.url, &thread_id, &["idle"]).await;
    assert_eq!(settled["contextUsed"], 1234);
    assert_eq!(settled["title"], "Mock greeting");
    assert_eq!(settled["contextMax"], 200000);

    let events: Vec<Value> = client
        .get(format!("{}/api/threads/{thread_id}/events", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(events.iter().filter(|e| e["payload"]["reason"] == "provider_subagent").count(), 1);
    assert!(!events.iter().any(|e| e.to_string().contains("child-only")));
    let menus: Vec<_> = events.iter().filter(|e| e["payload"]["status"] == "commands").collect();
    assert_eq!(menus.len(), 2);
    assert!(menus.iter().all(|e| e["payload"]["providerInstanceId"] == inst_id));
    assert_eq!(menus[0]["payload"]["commands"][0]["name"], "compact");
    assert_eq!(menus[1]["payload"]["commands"][0]["name"], "review");
    assert!(events.iter().any(|e| e["kind"] == "tool_call"));
    assert!(events.iter().any(|e| e["kind"] == "thinking_delta"));
    assert!(events.iter().any(|e| {
        e["kind"] == "assistant_message"
            && e["payload"]["stopReason"] == "end_turn"
            && e["payload"]["content"]
                .as_str()
                .map(|s| s.contains("Hello from mock ACP (hello)!"))
                .unwrap_or(false)
    }));

    // 4. Approval flow: send "need_approval" -> wait for needs_approval -> POST /approve -> idle
    client
        .post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({ "content": "need_approval" }))
        .send()
        .await
        .unwrap();
    wait_thread_status(&client, &daemon.url, &thread_id, &["needs_approval"]).await;
    let evs_perm: Vec<Value> = client
        .get(format!("{}/api/threads/{thread_id}/events", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let req_id = evs_perm
        .iter()
        .rev()
        .find(|e| e["kind"] == "approval_request")
        .unwrap()["payload"]["requestId"]
        .as_str()
        .unwrap()
        .to_string();
    let app_res = client
        .post(format!("{}/api/threads/{thread_id}/approve", daemon.url))
        .json(&json!({ "requestId": req_id, "decision": "approve" }))
        .send()
        .await
        .unwrap();
    assert_eq!(app_res.status().as_u16(), 200);
    wait_thread_status(&client, &daemon.url, &thread_id, &["idle"]).await;
    let evs_after_app: Vec<Value> = client
        .get(format!("{}/api/threads/{thread_id}/events", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(evs_after_app.iter().any(|e| {
        e["kind"] == "assistant_message"
            && e["payload"]["content"]
                .as_str()
                .map(|s| s.contains("Approval result: allow_once"))
                .unwrap_or(false)
    }));

    // 5. Form elicitation flow: send "need_form" -> POST /form -> idle
    client
        .post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({ "content": "need_form" }))
        .send()
        .await
        .unwrap();
    let form_req_id = loop {
        let evs: Vec<Value> = client
            .get(format!("{}/api/threads/{thread_id}/events", daemon.url))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(ev) = evs.iter().rev().find(|e| e["kind"] == "form_request") {
            break ev["payload"]["requestId"].as_str().unwrap().to_string();
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    };
    let asking = wait_thread_status(&client, &daemon.url, &thread_id, &["needs_approval"]).await;
    assert_eq!(asking["asks"], true);
    let form_res = client
        .post(format!("{}/api/threads/{thread_id}/form", daemon.url))
        .json(&json!({
            "requestId": form_req_id,
            "action": "accept",
            "content": { "color": "blue" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(form_res.status().as_u16(), 200);
    let answered = wait_thread_status(&client, &daemon.url, &thread_id, &["idle"]).await;
    assert_eq!((&answered["asks"], &answered["unread"]), (&json!(false), &json!(true)));
    // Put aside by the user, until something happens again.
    let aside: Value = client
        .post(format!("{}/api/threads/{thread_id}/organize", daemon.url))
        .json(&json!({ "action": "dismiss" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!((&aside["dismissed"], &aside["unread"]), (&json!(true), &json!(false)));
    let evs_form: Vec<Value> = client
        .get(format!("{}/api/threads/{thread_id}/events", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(evs_form.iter().any(|e| {
        e["kind"] == "assistant_message"
            && e["payload"]["content"]
                .as_str()
                .map(|s| s.contains("Form answer: accept:blue"))
                .unwrap_or(false)
    }));

    // 6. MCP delegation & auth verification from inside the live ACP agent
    client
        .post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({ "content": "delegate_via_mcp" }))
        .send()
        .await
        .unwrap();
    // Wait until subagent_completed event appears on parent and parent is idle
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let evs_mcp: Vec<Value> = loop {
        let evs: Vec<Value> = client
            .get(format!("{}/api/threads/{thread_id}/events", daemon.url))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let has_sub_done = evs.iter().any(|e| e["kind"] == "subagent_completed");
        let has_wakeup_reply = evs.iter().any(|e| {
            e["kind"] == "assistant_message"
                && e["payload"]["content"]
                    .as_str()
                    .map(|s| s.contains("[Subagent "))
                    .unwrap_or(false)
        });
        let parent_now: Value = client
            .get(format!("{}/api/threads/{thread_id}", daemon.url))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if has_sub_done && has_wakeup_reply && parent_now["status"] == "idle" {
            assert_eq!(parent_now["dismissed"], false, "new work is news again");
            break evs;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Timed out waiting for subagent_completed and parent idle"
        );
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    };
    assert!(
        evs_mcp.iter().any(|e| {
            e["kind"] == "assistant_message"
                && e["payload"]["content"]
                    .as_str()
                    .map(|s| s.contains("MCP unauth=401") && s.contains("childThreadId"))
                    .unwrap_or(false)
        }),
        "expected assistant_message with MCP unauth=401 and childThreadId"
    );
    let lifecycle: Vec<_> = evs_mcp.iter()
        .filter(|e| e["kind"] == "subagent_spawned" || e["kind"] == "subagent_completed")
        .collect();
    assert_eq!(lifecycle.len(), 2);
    assert_eq!(lifecycle[0]["kind"], "subagent_spawned");
    assert_eq!(lifecycle[1]["kind"], "subagent_completed");
    assert_eq!(lifecycle[0]["payload"]["childThreadId"], lifecycle[1]["payload"]["childThreadId"]);

    // Verify child thread was spawned and completed, and parent counts updated
    let parent_after: Value = client
        .get(format!("{}/api/threads/{thread_id}", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(parent_after["totalSubagents"], 1);
    assert_eq!(parent_after["activeSubagents"], 0);

    // 6b. Live session reconfiguration + non-image text/binary attachments
    let txt_path = dir.path().join("notes.txt");
    std::fs::write(&txt_path, "hello attachment text").unwrap();
    let bin_path = dir.path().join("blob.bin");
    std::fs::write(&bin_path, [0u8, 1, 2, 3]).unwrap();
    let reconf_res = client
        .post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({
            "content": "inspect_state",
            "model": "mock-opus",
            "thinkingLevel": "high",
            "runtimeMode": "approval-required",
            "attachments": [
                { "name": "notes.txt", "mimeType": "text/plain", "path": txt_path.to_string_lossy() },
                { "name": "blob.bin", "mimeType": "application/octet-stream", "path": bin_path.to_string_lossy() }
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reconf_res.status().as_u16(), 200);
    wait_thread_status(&client, &daemon.url, &thread_id, &["idle"]).await;
    let evs_reconf: Vec<Value> = client
        .get(format!("{}/api/threads/{thread_id}/events", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        evs_reconf.iter().any(|e| {
            e["kind"] == "assistant_message"
                && e["payload"]["content"]
                    .as_str()
                    .map(|s| s.contains("STATE model=mock-opus effort=high mode=read-only atts=resource,resource_link"))
                    .unwrap_or(false)
        }),
        "expected live reconfiguration and attachment blocks, got: {:?}",
        evs_reconf.last()
    );

    // 7. Error & rate-limit auto-resume flow
    client
        .post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({ "content": "rate_limit" }))
        .send()
        .await
        .unwrap();
    let queued: Value = client.post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({"content":"follow up after quota","mode":"queue"}))
        .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert_eq!(queued["queued"], true);
    let err_thread = wait_thread_status(&client, &daemon.url, &thread_id, &["error"]).await;
    assert!(err_thread["autoResume"].is_object());
    assert_eq!(err_thread["autoResume"]["reason"], "limit_reached");

    let items = err_thread["autoResume"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["content"], "rate_limit");
    assert_eq!(items[1]["content"], "follow up after quota");
    let rows = daemon.state.store.get_thread_events(&thread_id, 0, 2000, 0);
    assert!(rows.iter().any(|e| e.payload["messageId"] == queued["event"]["id"]
        && e.payload["status"] == "withdrawn"));

    // Without a known reset time only the user sends it again. With one, quota measured before the
    // schedule is ignored, and recovered quota resumes early, once.
    let store = &daemon.state.store;
    let current = store.get_thread(&thread_id).unwrap();
    let mut recovered: tavcode_daemon::types::ProviderUsageSnapshot = serde_json::from_value(json!({
        "environmentId": current.environment_id, "environmentName": "PC",
        "providerInstanceId": current.provider_instance_id, "providerInstanceName": "mock",
        "driver": current.provider_driver, "displayName": "Mock", "badge": "MK", "available": true,
        "windows": [{"id":"a","kind":"session","label":"5h","usedPercent":3}],
        "checkedAt": "2020-01-01T00:00:00Z"
    })).unwrap();
    let sessions = &daemon.state.sessions;
    sessions.remove_auto_resume_item(&thread_id, items[1]["id"].as_str().unwrap());
    sessions.reconcile_auto_resumes_with_usage(std::slice::from_ref(&recovered));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let user_messages = || store.get_thread_events(&thread_id, 0, 2000, 0).iter()
        .filter(|e| e.kind == "user_message").count();
    let before = user_messages();
    recovered.checked_at = "2099-01-01T00:00:00Z".into();
    let mut schedule = store.get_thread(&thread_id).unwrap().auto_resume.unwrap();
    assert_eq!(schedule.resume_at, "");
    sessions.reconcile_auto_resumes_with_usage(std::slice::from_ref(&recovered));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(user_messages(), before, "an unknown reset time must wait for the user");
    schedule.resume_at = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    store.update_thread(&thread_id, tavcode_daemon::db::ThreadPatch { auto_resume: Some(Some(schedule)), ..Default::default() });
    sessions.reconcile_auto_resumes_with_usage(std::slice::from_ref(&recovered));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while store.get_thread(&thread_id).unwrap().auto_resume.is_none_or(|ar| ar.retry_count.is_none()) {
        assert!(tokio::time::Instant::now() < deadline, "recovered quota did not resume the thread");
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    wait_thread_status(&client, &daemon.url, &thread_id, &["error"]).await;
    assert_eq!(user_messages(), before + 1);
    sessions.reconcile_auto_resumes_with_usage(std::slice::from_ref(&recovered));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(user_messages(), before + 1, "a failed early resume must wait for the reset time");

    // A quota somebody checked is still used up: the time is corrected and nothing is sent.
    let reset_in = |hours| (chrono::Utc::now() + chrono::Duration::hours(hours)).to_rfc3339();
    let mut empty = recovered.clone();
    empty.windows[0].used_percent = 100.;
    empty.windows[0].resets_at = Some(reset_in(2));
    let asked = chrono::Utc::now().to_rfc3339();
    let checked = sessions.check_auto_resume(&thread_id, &asked, Some(&empty)).await.unwrap().unwrap();
    assert_eq!(Some(&checked.auto_resume.unwrap().resume_at), empty.windows[0].resets_at.as_ref());
    // An older reading says nothing about now.
    empty.checked_at = "2020-01-01T00:00:00Z".into();
    assert!(sessions.check_auto_resume(&thread_id, &asked, Some(&empty)).await.is_err());

    // The time has come but the quota is still used up, so the message keeps waiting.
    empty.checked_at = "2099-01-01T00:00:00Z".into();
    empty.windows[0].resets_at = Some(reset_in(3));
    let mut due = store.get_thread(&thread_id).unwrap().auto_resume.unwrap();
    due.resume_at = "2020-01-01T00:00:00Z".into();
    store.upsert_usage_snapshot(&empty);
    store.update_thread(&thread_id, tavcode_daemon::db::ThreadPatch { auto_resume: Some(Some(due)), ..Default::default() });
    sessions.run_due_auto_resumes().await;
    let waiting = store.get_thread(&thread_id).unwrap().auto_resume.unwrap();
    assert_eq!(Some(&waiting.resume_at), empty.windows[0].resets_at.as_ref());
    assert_eq!(user_messages(), before + 1);
    // The next steps are about schedules without a known quota.
    empty.available = false;
    store.upsert_usage_snapshot(&empty);

    // Trigger manual cancel of auto-resume
    let cleared: Value = client
        .delete(format!("{}/api/threads/{thread_id}/auto-resume", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cleared["autoResume"].is_null());

    // 7b. A quota notice sent as reply text schedules the same way, at the time it names.
    client.post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({ "content": "quota_notice" }))
        .send().await.unwrap().error_for_status().unwrap();
    let noticed = wait_thread_status(&client, &daemon.url, &thread_id, &["error", "idle"]).await;
    assert_eq!(noticed["status"], "error");
    assert_eq!(noticed["autoResume"]["reason"], "limit_reached");
    assert_eq!(noticed["autoResume"]["items"][0]["content"], "quota_notice");
    let resume_at = chrono::DateTime::parse_from_rfc3339(noticed["autoResume"]["resumeAt"].as_str().unwrap()).unwrap();
    let wait = (resume_at.to_utc() - chrono::Utc::now()).num_seconds();
    assert!((500..=557).contains(&wait), "resumes in {wait}s");
    let rows = store.get_thread_events(&thread_id, 0, 2000, 0);
    let notices: Vec<_> = rows.iter().filter(|e| e.payload.to_string().contains("Individual quota reached")).collect();
    assert_eq!(notices.len(), 1);
    assert_eq!((notices[0].kind.as_str(), &notices[0].payload["reason"]), ("error", &json!("rate_limit")));
    sessions.cancel_auto_resume(&thread_id);

    // 8. Stop running turn -> verify it stays "stopped" (not overwritten to "error") and preserves partial text
    client
        .post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({ "content": "slow_stop" }))
        .send()
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    // Only the completed child is idle. The parent must survive cleanup.
    assert_eq!(sessions.close_idle_sessions_now().await, 1);
    assert!(sessions.get_active_thread_ids().await.contains(&thread_id));
    let draft: Value = client.post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({"content":"edit me","mode":"queue","attachments":[
            {"path":"photo.png","mimeType":"image/png","name":"photo.png"}
        ]})).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    let withdraw = format!("{}/api/threads/{thread_id}/queue/{}", daemon.url, draft["event"]["id"].as_str().unwrap());
    let restored: Value = client.delete(&withdraw).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert_eq!(restored["content"], "edit me");
    assert_eq!(restored["attachments"][0]["path"], "photo.png");
    assert_eq!(client.delete(&withdraw).send().await.unwrap().status(), 409);
    client.post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({"content":"cancel-me","mode":"queue"}))
        .send().await.unwrap().error_for_status().unwrap();
    let stopped: Value = client
        .post(format!("{}/api/threads/{thread_id}/stop", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stopped["status"], "stopped");
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    let still_stopped: Value = client
        .get(format!("{}/api/threads/{thread_id}", daemon.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(still_stopped["status"], "stopped");

    // A follow-up delegated by the child must be a sibling. Keep the root
    // stopped so its automatic completion notification cannot launch a turn.
    let child = evs_mcp.iter().find(|e| e["kind"] == "subagent_completed").unwrap();
    let child_id = child["payload"]["childThreadId"].as_str().unwrap();
    client.post(format!("{}/api/threads/{child_id}/messages", daemon.url))
        .json(&json!({ "content": "delegate_via_mcp" }))
        .send().await.unwrap().error_for_status().unwrap();
    let child_after = wait_thread_status(&client, &daemon.url, child_id, &["idle"]).await;
    assert_eq!(child_after["totalSubagents"], 0);
    // Wait for the sibling subagent spawned by child_id to finish while root is still stopped
    let sub_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let root_after: Value = loop {
        let r: Value = client.get(format!("{}/api/threads/{thread_id}", daemon.url))
            .send().await.unwrap().json().await.unwrap();
        if r["totalSubagents"] == 2 && r["activeSubagents"] == 0 {
            break r;
        }
        assert!(tokio::time::Instant::now() < sub_deadline, "timed out waiting for sibling subagent");
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    };
    assert_eq!(root_after["status"], "stopped");

    // Resume, enqueue, then steer. The resumed history must never be emitted as a new answer.
    for (text, mode) in [("slow_stop","queue"), ("after-steer","queue"), ("now-first","steer")] {
        client.post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
            .json(&json!({"content":text,"mode":mode}))
            .send().await.unwrap().error_for_status().unwrap();
        if text == "slow_stop" {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            while daemon.state.sessions.get_live_turn_events(&thread_id).await.is_empty() {
                assert!(tokio::time::Instant::now() < deadline);
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
    }
    wait_thread_status(&client, &daemon.url, &thread_id, &["idle"]).await;
    let rows = daemon.state.store.get_thread_events(&thread_id, 0, 2000, 0);
    let latest_menu = rows.iter().rev().find(|e| e.payload["status"] == "commands").unwrap();
    assert_eq!(latest_menu.payload["commands"][0]["name"], "resume");
    let steered = rows.iter().rev().find(|e| e.payload["content"] == "Working slowly... steered: now-first").unwrap();
    assert_eq!(steered.payload["stopReason"], "end_turn");
    let answers: Vec<_> = rows.iter().filter(|e| e.kind == "assistant_message")
        .filter_map(|e| e.payload["content"].as_str()).collect();
    assert!(!answers.iter().any(|s| s.contains("history-replay-only") || s.contains("cancel-me")));
    assert!(
        answers[answers.len() - 2].contains("now-first"),
        "expected now-first at len-2, answers={answers:?}"
    );
    assert!(
        answers.last().unwrap().contains("after-steer"),
        "expected after-steer at last, answers={answers:?}"
    );
    for (text,status) in [("cancel-me","cancelled"),("now-first","delivered"),("after-steer","delivered")] {
        let user = rows.iter().find(|e| e.kind == "user_message" && e.payload["content"] == text).unwrap();
        assert_eq!(rows.iter().filter(|e| e.payload["messageId"] == user.id && e.payload["status"] == status).count(), 1);
    }

    // The agent had the steered message before it read it.
    let now_first = rows.iter().find(|e| e.payload["content"] == "now-first").unwrap();
    let steps: Vec<_> = rows.iter().filter(|e| e.payload["messageId"] == now_first.id)
        .map(|e| e.payload["status"].as_str().unwrap()).collect();
    assert_eq!(steps, ["sent", "delivered"]);

    // A steer may race the end of a turn. Only the host should retry it.
    for (content, mode) in [("slow_stop", "queue"), ("queued-last", "queue"), ("retry-as-prompt", "steer")] {
        client.post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
            .json(&json!({ "content": content, "mode": mode }))
            .send().await.unwrap().error_for_status().unwrap();
    }
    wait_thread_status(&client, &daemon.url, &thread_id, &["idle"]).await;
    let retry = daemon.state.store.get_thread_events(&thread_id, 0, 2000, 0);
    let replies = retry.iter().filter(|e| e.kind == "assistant_message").collect::<Vec<_>>();
    let tail = &replies[replies.len() - 3..];
    assert_eq!(tail[0].payload["stopReason"], "end_turn");
    assert!(tail[1].payload["content"].as_str().unwrap().contains("retry-as-prompt"));
    assert!(tail[2].payload["content"].as_str().unwrap().contains("queued-last"));
    assert_eq!(replies.iter().filter(|e| e.payload["content"].as_str()
        .is_some_and(|s| s.contains("retry-as-prompt"))).count(), 1);

    // A steered command must run as a prompt of its own, before queued messages.
    for (content, mode) in [("brief_work", "queue"), ("queued-after-command", "queue"), ("/compact", "steer")] {
        client.post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
            .json(&json!({ "content": content, "mode": mode }))
            .send().await.unwrap().error_for_status().unwrap();
    }
    wait_thread_status(&client, &daemon.url, &thread_id, &["idle"]).await;
    let commands = daemon.state.store.get_thread_events(&thread_id, 0, 2000, 0);
    let replies = commands.iter().filter(|e| e.kind == "assistant_message")
        .filter_map(|e| e.payload["content"].as_str()).collect::<Vec<_>>();
    let tail = &replies[replies.len() - 2..];
    assert!(tail[0].contains("/compact") && !tail[0].contains("steered:"), "replies={tail:?}");
    assert!(tail[1].contains("queued-after-command"), "replies={tail:?}");

    // 9. Full-access mode auto-approves session/request_permission (including MCP tool prompts)
    let before_approvals = rows.iter().filter(|e| e.kind == "approval_request").count();
    client
        .post(format!("{}/api/threads/{thread_id}/messages", daemon.url))
        .json(&json!({ "content": "need_approval", "runtimeMode": "full-access" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    wait_thread_status(&client, &daemon.url, &thread_id, &["idle"]).await;
    let rows_full = daemon.state.store.get_thread_events(&thread_id, 0, 2000, 0);
    assert_eq!(
        rows_full.iter().filter(|e| e.kind == "approval_request").count(),
        before_approvals,
        "full-access must auto-approve without emitting approval_request"
    );
    assert!(
        rows_full
            .iter()
            .rev()
            .find(|e| e.kind == "assistant_message")
            .and_then(|e| e.payload["content"].as_str())
            .is_some_and(|s| s.contains("allow_once")),
        "expected full-access permission auto-approval reply"
    );

    daemon.close().await;
}

#[tokio::test]
async fn work_outside_of_prompts_is_kept_and_marked() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(isolated_options(&dir)).await.unwrap();
    let client = reqwest::Client::new();
    let node_bin = which::which("node").expect("node binary required for mock ACP fixture");
    let inst: Value = client.post(format!("{}/api/instances", daemon.url))
        .json(&json!({
            "name": "mock-acp", "displayName": "Mock ACP", "driver": "claude", "configMode": "isolated",
            "command": node_bin.to_string_lossy(), "launchArgs": [mock_acp_fixture_path()],
        }))
        .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    let store = &daemon.state.store;

    let start = |prompt: &'static str| {
        let (client, url) = (client.clone(), daemon.url.clone());
        let body = json!({
            "cwd": dir.path().to_string_lossy(), "providerInstanceId": inst["id"], "initialPrompt": prompt,
        });
        async move {
            let thread: Value = client.post(format!("{url}/api/threads")).json(&body)
                .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
            thread["id"].as_str().unwrap().to_string()
        }
    };
    // What the conversation shows, in order.
    let story = |id: &str| -> Vec<String> {
        store.get_thread_events(id, 0, 2000, 0).iter().filter_map(|e| {
            let text = |key: &str| e.payload[key].as_str().unwrap_or("").to_string();
            match (e.kind.as_str(), text("status").as_str()) {
                ("status_change", "commands") => None,
                ("status_change", "background_task") => Some(format!("task {}", text("state"))),
                ("status_change", "turn_started") => Some(format!("began {} {}", text("state"), text("detail"))),
                ("status_change", status) => Some(status.to_string()),
                ("tool_call", _) => Some("tool".into()),
                ("user_message" | "assistant_message", _) => Some(text("content")),
                _ => None,
            }
        }).collect()
    };
    let wait_for = |id: String, wanted: &'static str| {
        let story = &story;
        async move {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
            while !story(&id).iter().any(|line| line == wanted) {
                assert!(tokio::time::Instant::now() < deadline, "no {wanted:?} in {:?}", story(&id));
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
    };

    // The agent answers, waits for a task, and goes on by itself.
    let id = start("background_work").await;
    let waiting = wait_thread_status(&client, &daemon.url, &id, &["idle"]).await;
    assert_eq!(waiting["backgroundTasks"][0]["name"], "CI");
    assert_eq!(waiting["backgroundTasks"][0]["wakes"], true);
    assert_eq!(daemon.state.sessions.close_idle_sessions_now().await, 0);
    wait_thread_status(&client, &daemon.url, &id, &["running"]).await;
    let done = wait_thread_status(&client, &daemon.url, &id, &["idle"]).await;
    assert_eq!(done["unread"], true);
    assert!(done.get("backgroundTasks").is_none());
    assert_eq!(story(&id), [
        "background_work", "task running", "STARTED", "task completed",
        "began completed CI", "tool", "WOKE", "turn_ended",
    ]);

    // A message sent in the meantime stays below what the agent was still writing.
    let id = start("background_open").await;
    wait_for(id.clone(), "tool").await;
    let sent: Value = client.post(format!("{}/api/threads/{id}/messages", daemon.url))
        .json(&json!({ "content": "look here", "mode": "steer" }))
        .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert_eq!(sent["queued"], true);
    wait_for(id.clone(), "Hello from mock ACP (look here)!").await;
    wait_thread_status(&client, &daemon.url, &id, &["idle"]).await;
    let story_of_steer = story(&id);
    assert_eq!(story_of_steer[4..], [
        "began completed CI", "tool", "look here", "sent", "WOKE and more", "delivered",
        "tool", "Hello from mock ACP (look here)!",
    ]);

    // An agent without marks is done when it has been quiet for a while.
    let id = start("unmarked_work").await;
    wait_for(id.clone(), "turn_ended").await;
    wait_thread_status(&client, &daemon.url, &id, &["idle"]).await;
    assert_eq!(story(&id), ["unmarked_work", "STARTED", "began  ", "LATE", "turn_ended"]);

    // One task can be stopped alone.
    let id = start("background_idle").await;
    wait_thread_status(&client, &daemon.url, &id, &["idle"]).await;
    let stop = format!("{}/api/threads/{id}/background-tasks/bg-1/stop", daemon.url);
    assert_eq!(client.post(&stop).send().await.unwrap().status(), 200);
    wait_for(id.clone(), "task stopped").await;
    assert_eq!(client.post(&stop).send().await.unwrap().status(), 409);

    daemon.close().await;
}

#[tokio::test]
async fn test_html_preview_real_screenshot_and_console_pipeline() {
    // Reject viewport-height units
    assert!(validate_html_layout("<style>.box { height: 50vh; }</style>").is_err());

    // Use isolated local mock Chromium fixture so we verify the full headless
    // --dump-dom + --screenshot + meta/console/PNG pipeline without launching any system browser.
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mock_browser = manifest_dir
        .join("tests")
        .join("fixtures")
        .join(if cfg!(windows) {
            "mock_chromium.cmd"
        } else {
            "mock_chromium.mjs"
        });
    std::env::set_var("TAVCODE_PREVIEW_BROWSER", &mock_browser);

    // Also verify local image inlining
    let tmp = TempDir::new().unwrap();
    let img_path = tmp.path().join("dot.png");
    let png_1x1 = STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
        .unwrap();
    std::fs::write(&img_path, &png_1x1).unwrap();

    let html = format!(
        r#"<!doctype html>
<html>
<head><style>.card {{ height: 260px; background: var(--card); border: 1px solid var(--border); padding: 16px; }}</style></head>
<body>
  <div class="card"><img src="{}" />Hello Real Preview</div>
  <script>console.log("preview-probe-ok"); console.warn("preview-warn");</script>
</body>
</html>"#,
        img_path.to_string_lossy().replace('\\', "/")
    );

    let res = preview_html(None, Some(&html), Some(640), Some("dark"))
        .await
        .unwrap();
    assert_eq!(res.width, 640);
    assert_eq!(res.content_height, 276);
    assert!(
        res.console.iter().any(|l| l.contains("preview-probe-ok")),
        "expected console log capture, got: {:?}",
        res.console
    );
    assert!(
        res.console.iter().any(|l| l.contains("preview-warn")),
        "expected console warn capture, got: {:?}",
        res.console
    );
    let png_b64 = res.png_base64.expect("expected PNG screenshot");
    let png_bytes = STANDARD.decode(&png_b64).unwrap();
    assert_eq!(&png_bytes[0..8], b"\x89PNG\r\n\x1a\n");
}

//! Another agent takes over a conversation, or an earlier one comes back to it.
mod common;

use common::*;
use serde_json::{json, Value};
use tavcode_daemon::server::RunningDaemon;
use tavcode_daemon::types::{ProviderUsageSnapshot, UsageWindow};
use tempfile::TempDir;

/// What the agent was told before its last prompt, and the session it went on in.
async fn recall(daemon: &RunningDaemon, thread: &str) -> Value {
    let count = events(daemon, thread, "assistant_message").len() + 1;
    say(daemon, thread, "recall").await;
    serde_json::from_str(&answer(daemon, thread, count).await).unwrap()
}

fn notices(daemon: &RunningDaemon, thread: &str) -> Vec<String> {
    events(daemon, thread, "system_notice").iter().map(|p| p["content"].as_str().unwrap().into()).collect()
}

fn use_up_quota(daemon: &RunningDaemon, agent: &str, percent: f64) {
    let instance = daemon.state.store.get_provider_instance(agent).unwrap();
    daemon.state.store.upsert_usage_snapshot(&ProviderUsageSnapshot {
        environment_id: daemon.state.store.get_environment_id(),
        environment_name: String::new(),
        provider_instance_id: agent.into(),
        provider_instance_name: instance.name,
        driver: instance.driver,
        display_name: instance.display_name,
        badge: instance.badge,
        available: true,
        reason: None,
        message: None,
        windows: vec![UsageWindow {
            id: "session".into(),
            kind: "session".into(),
            label: "5h".into(),
            used_percent: percent,
            resets_at: None,
            model: None,
        }],
        checked_at: "2026-01-01T00:00:00.000Z".into(),
    });
}

#[tokio::test]
async fn a_new_agent_learns_what_was_said_and_the_old_one_what_it_missed() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let first = add_agent(&daemon, "first", "First", &["--session=s-first"]).await;
    let second = add_agent(&daemon, "second", "Second", &["--session=s-second"]).await;
    let thread = add_thread(&daemon, &dir, &first, "work", "auto").await;

    // An agent that has everything is told nothing.
    say(&daemon, &thread, "hello").await;
    answer(&daemon, &thread, 1).await;
    assert_eq!(recall(&daemon, &thread).await, json!({ "loaded": null, "handoff": null }));
    assert!(notices(&daemon, &thread).iter().all(|n| !n.contains("交接")));

    select_agent(&daemon, &thread, &second).await;
    let told = recall(&daemon, &thread).await;
    let handoff = told["handoff"].as_str().unwrap();
    assert!(handoff.contains("You take over this conversation") && handoff.contains("from=\"First"), "{handoff}");
    assert!(handoff.contains("hello") && handoff.contains("Hello from mock ACP (hello)!"), "{handoff}");
    assert_eq!(handoff.matches("recall").count(), 1, "the new message is not history: {handoff}");
    assert!(!handoff.contains("Only a part is included"));
    assert_eq!(notices(&daemon, &thread).last().unwrap(), "已從 First 換到 Second，先前的對話已交接");
    assert_eq!(recall(&daemon, &thread).await["handoff"], Value::Null, "once is enough");

    // The first agent goes on in its own session and only hears about the rest.
    say(&daemon, &thread, "only-second-heard-this").await;
    answer(&daemon, &thread, 5).await;
    select_agent(&daemon, &thread, &first).await;
    let told = recall(&daemon, &thread).await;
    let handoff = told["handoff"].as_str().unwrap();
    assert_eq!(told["loaded"], "s-first");
    assert!(handoff.contains("You worked in this conversation before"), "{handoff}");
    assert!(handoff.contains("only-second-heard-this"), "{handoff}");
    let (_, messages) = handoff.split_once("## Messages\n").unwrap();
    assert!(messages.split_once("]\n").unwrap().1.starts_with("recall"), "begins with what it missed: {handoff}");

    // Looking at another agent without writing to it changes nothing.
    select_agent(&daemon, &thread, &second).await;
    select_agent(&daemon, &thread, &first).await;
    assert_eq!(recall(&daemon, &thread).await, json!({ "loaded": "s-first", "handoff": null }));
    daemon.close().await;
}

#[tokio::test]
async fn long_conversations_come_with_notes_while_there_is_quota() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let writer = add_agent(&daemon, "writer", "Writer", &["--session=s-writer"]).await;
    let nosy = add_agent(&daemon, "nosy", "Nosy", &["--session=s-nosy", "--notes=tool"]).await;
    let reader = add_agent(&daemon, "reader", "Reader", &["--session=s-reader"]).await;
    let handed_over = |from: String, used: f64| {
        let (daemon, dir, reader) = (&daemon, &dir, &reader);
        async move {
            let thread = add_thread(daemon, dir, &from, "long", "auto").await;
            say(daemon, &thread, "long_answer").await;
            answer(daemon, &thread, 1).await;
            use_up_quota(daemon, &from, used);
            select_agent(daemon, &thread, reader).await;
            let told = recall(daemon, &thread).await;
            let tasks: Vec<_> = events(daemon, &thread, "status_change").into_iter()
                .filter(|p| p["taskId"].as_str().is_some_and(|id| id.starts_with("handoff_"))).map(|p| p["state"].as_str().unwrap().to_owned()).collect();
            (told["handoff"].as_str().unwrap().to_owned(), tasks)
        }
    };

    let (handoff, tasks) = handed_over(writer.clone(), 95.0).await;
    assert!(handoff.contains("NOTES of s-writer by"), "{handoff}");
    assert!(handoff.contains("Only a part is included") && handoff.contains("characters left out"));
    assert!(handoff.chars().count() < 6_000);
    assert_eq!(tasks, ["running", "completed"]);

    let (handoff, tasks) = handed_over(writer.clone(), 95.5).await;
    assert!(!handoff.contains("NOTES") && handoff.contains("long_answer"));
    assert!(tasks.is_empty());

    // Notes must not cost anything but an answer.
    let (handoff, tasks) = handed_over(nosy, 0.0).await;
    assert!(!handoff.contains("NOTES") && handoff.contains("long_answer"));
    assert_eq!(tasks, ["running", "failed"]);
    daemon.close().await;
}

#[tokio::test]
async fn notes_can_be_skipped() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let slow = add_agent(&daemon, "slow", "Slow", &["--session=s-slow", "--notes=slow"]).await;
    let reader = add_agent(&daemon, "reader", "Reader", &["--session=s-reader"]).await;
    let thread = add_thread(&daemon, &dir, &slow, "long", "auto").await;
    say(&daemon, &thread, "long_answer").await;
    answer(&daemon, &thread, 1).await;

    select_agent(&daemon, &thread, &reader).await;
    say(&daemon, &thread, "recall").await;
    let tasks = || daemon.state.store.get_thread(&thread).unwrap().background_tasks;
    wait_for("the notes", || !tasks().is_empty()).await;
    assert_eq!((tasks()[0].name.as_str(), tasks()[0].can_stop), ("Slow 正在整理交接", true));
    let task = tasks()[0].id.clone();
    post(&daemon, &format!("/api/threads/{thread}/background-tasks/{task}/stop"), json!({})).await;
    let told: Value = serde_json::from_str(&answer(&daemon, &thread, 2).await).unwrap();
    assert!(told["handoff"].as_str().unwrap().contains("long_answer"));
    assert!(tasks().is_empty());
    daemon.close().await;
}

#[tokio::test]
async fn a_change_of_agent_waits_for_the_running_turn() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let first = add_agent(&daemon, "first", "First", &["--session=s-first"]).await;
    let second = add_agent(&daemon, "second", "Second", &["--session=s-second"]).await;
    let thread = add_thread(&daemon, &dir, &first, "work", "auto").await;
    say(&daemon, &thread, "brief_work").await;
    wait_for("the turn", || status(&daemon, &thread) == "running").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    select_agent(&daemon, &thread, &second).await;
    say(&daemon, &thread, "recall").await;

    let told: Value = serde_json::from_str(&answer(&daemon, &thread, 1).await).unwrap();
    assert!(told["handoff"].as_str().unwrap().contains("brief_work"));
    assert!(events(&daemon, &thread, "error").is_empty());
    daemon.close().await;
}

#[tokio::test]
async fn failures_are_not_silent() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let forgetful = add_agent(&daemon, "forgetful", "Forgetful", &["--load=fails"]).await;
    let thread = add_thread(&daemon, &dir, &forgetful, "work", "auto").await;
    say(&daemon, &thread, "hello").await;
    answer(&daemon, &thread, 1).await;

    let broken = json!({ "content": "hello", "model": "broken-model" });
    post(&daemon, &format!("/api/threads/{thread}/messages"), broken).await;
    answer(&daemon, &thread, 2).await;
    assert!(notices(&daemon, &thread).last().unwrap().starts_with("無法切換到模型 broken-model"));

    // Its process is gone, and so is its memory.
    assert_eq!(daemon.state.sessions.close_idle_sessions_now().await, 1);
    let told = recall(&daemon, &thread).await;
    assert_eq!(told["loaded"], Value::Null);
    assert!(told["handoff"].as_str().unwrap().contains("Hello from mock ACP (hello)!"));
    assert!(notices(&daemon, &thread).iter().any(|n| n.contains("無法接續")));
    daemon.close().await;
}

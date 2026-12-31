//! Agents are woken when what they wait for has happened.
mod common;

use common::*;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tavcode_daemon::db::ThreadListFilter;
use tavcode_daemon::server::RunningDaemon;
use tempfile::TempDir;

/// Looks at the waits as the timer would, until something has happened.
async fn watch(daemon: &RunningDaemon, what: &str, ready: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !ready() {
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {what}");
        daemon.state.sessions.check_waits().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn look_at_ci(daemon: &RunningDaemon) {
    let answers = daemon.state.sessions.ask_github().await;
    daemon.state.sessions.act_on_ci(answers).await;
}

fn answers(daemon: &RunningDaemon, thread: &str) -> Vec<String> {
    let all = events(daemon, thread, "assistant_message");
    all.iter().map(|p| p["content"].as_str().unwrap().to_owned()).collect()
}

fn noticed(daemon: &RunningDaemon, thread: &str, text: &str) -> usize {
    let all = events(daemon, thread, "system_notice");
    all.iter().filter(|p| p["content"].as_str().unwrap().contains(text)).count()
}

fn threads(daemon: &RunningDaemon) -> Vec<tavcode_daemon::types::Thread> {
    daemon.state.store.list_threads(&ThreadListFilter::default())
}

#[tokio::test]
async fn a_conversation_can_wait_for_another_one() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let waiter = add_thread(&daemon, &dir, &agent, "waiter", "auto").await;
    let worker = add_thread(&daemon, &dir, &agent, "worker", "auto").await;
    let wait = json!({ "threadId": worker });

    say(&daemon, &worker, "background_work").await;
    let made = call(&daemon, &waiter, "wait_for_thread", wait.clone()).await.unwrap();
    assert_eq!(made["waiting"], true);
    let shown = daemon.state.store.get_thread(&waiter).unwrap().background_tasks;
    assert_eq!((shown[0].name.as_str(), shown[0].kind.as_str(), shown[0].wakes), ("等「worker」結束", "wait", true));
    let back = json!({ "threadId": waiter });
    assert!(call(&daemon, &worker, "wait_for_thread", back.clone()).await.unwrap_err().contains("already waits"));
    assert!(call(&daemon, &waiter, "wait_for_thread", back).await.unwrap_err().contains("itself"));

    // The first answer is not the end: the agent goes on after its background task.
    watch(&daemon, "the end of the work", || !answers(&daemon, &waiter).is_empty()).await;
    let told = &answers(&daemon, &waiter)[0];
    assert!(told.contains("completed") && told.contains("WOKE") && told.contains(&worker), "{told}");
    assert_eq!(noticed(&daemon, &waiter, "「worker」已完成"), 1);
    assert!(daemon.state.store.get_thread(&waiter).unwrap().background_tasks.is_empty());

    let over = call(&daemon, &waiter, "wait_for_thread", wait.clone()).await.unwrap();
    assert_eq!((&over["waiting"], &over["outcome"]), (&json!(false), &json!("completed")));

    // A question there is passed on once, and the wait goes on.
    say(&daemon, &worker, "need_approval").await;
    wait_for("the question", || status(&daemon, &worker) == "needs_approval").await;
    call(&daemon, &waiter, "wait_for_thread", wait.clone()).await.unwrap();
    watch(&daemon, "the question to arrive", || noticed(&daemon, &waiter, "正在等你核准") == 1).await;
    for _ in 0..3 {
        daemon.state.sessions.check_waits().await;
    }
    assert_eq!(noticed(&daemon, &waiter, "正在等你核准"), 1);
    let request = events(&daemon, &worker, "approval_request")[0]["requestId"].clone();
    post(&daemon, &format!("/api/threads/{worker}/approve"), json!({ "requestId": request, "decision": "approve" })).await;
    watch(&daemon, "the end", || noticed(&daemon, &waiter, "「worker」已完成") == 2).await;

    // The user can call it off.
    say(&daemon, &worker, "slow_stop").await;
    let made = call(&daemon, &waiter, "wait_for_thread", wait.clone()).await.unwrap();
    let id = made["wait"]["waitId"].as_str().unwrap();
    post(&daemon, &format!("/api/threads/{waiter}/background-tasks/{id}/stop"), json!({})).await;
    assert_eq!(call(&daemon, &waiter, "wait_list", json!({})).await.unwrap()["waits"], json!([]));

    // Stopping the other conversation is an end too.
    call(&daemon, &waiter, "wait_for_thread", wait).await.unwrap();
    post(&daemon, &format!("/api/threads/{worker}/stop"), json!({})).await;
    watch(&daemon, "the stop", || noticed(&daemon, &waiter, "「worker」已停止") == 1).await;
    wait_for("the last answer", || answers(&daemon, &waiter).last().unwrap().contains("使用者手動停止")).await;
    daemon.close().await;
}

#[tokio::test]
async fn another_agent_is_told_about_the_end_once() {
    let dir = TempDir::new().unwrap();
    let daemon = start(&dir, 0).await;
    let agent = add_mock_agent(&daemon).await;
    add_agent(&daemon, "reviewer", "Reviewer", &[]).await;
    let worker = add_thread(&daemon, &dir, &agent, "worker", "auto-accept-edits").await;
    let notify = |fields: Value| {
        let mut args = json!({ "instance": "reviewer", "message": "please review", "errorMessage": "please repair" });
        args.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        args
    };

    say(&daemon, &worker, "brief_work").await;
    assert!(call(&daemon, &worker, "notify_on_finish", notify(json!({ "runtimeMode": "full-access" }))).await.is_err());
    call(&daemon, &worker, "notify_on_finish", notify(json!({ "title": "Review" }))).await.unwrap();
    watch(&daemon, "the new conversation", || threads(&daemon).len() == 2).await;
    let review = threads(&daemon).into_iter().find(|t| t.id != worker).unwrap();
    assert_eq!((review.title.as_str(), review.provider_instance_name.as_str()), ("Review", "reviewer"));
    assert_eq!(review.runtime_mode.as_str(), "auto-accept-edits");
    let first = events(&daemon, &review.id, "user_message")[0]["content"].as_str().unwrap().to_owned();
    assert!(first.starts_with("please review") && first.contains(&worker) && first.contains("completed"), "{first}");
    assert_eq!(noticed(&daemon, &worker, "已開新對話「Review」"), 1);
    // Both sides can talk.
    answer(&daemon, &review.id, 1).await;
    call(&daemon, &review.id, "thread_send", json!({ "threadId": worker, "message": "hello" })).await.unwrap();
    answer(&daemon, &worker, 1).await;

    say(&daemon, &worker, "slow_stop").await;
    call(&daemon, &worker, "notify_on_finish", notify(json!({}))).await.unwrap();
    post(&daemon, &format!("/api/threads/{worker}/stop"), json!({})).await;
    assert!(daemon.state.store.list_waits().is_empty(), "the user stopped it");

    say(&daemon, &worker, "brief_work").await;
    call(&daemon, &worker, "notify_on_finish", notify(json!({ "title": "Repair" }))).await.unwrap();
    say(&daemon, &worker, "crash").await;
    watch(&daemon, "the call for help", || threads(&daemon).len() == 3).await;
    let repair = threads(&daemon).into_iter().find(|t| t.title == "Repair").unwrap();
    let first = events(&daemon, &repair.id, "user_message")[0]["content"].as_str().unwrap().to_owned();
    assert!(first.starts_with("please repair") && first.contains("Something broke"), "{first}");
    daemon.close().await;
}

fn git(dir: &TempDir, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().into()
}

#[tokio::test]
async fn ci_is_watched_across_a_restart() {
    let program = if cfg!(windows) { "mock_gh.cmd" } else { "mock_gh.mjs" };
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::env::set_var("TAVCODE_GH", fixtures.join(program));
    let (data, repo) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let commit = git(&repo, &["rev-parse", "HEAD"]);
    let github = |answer: Value| std::fs::write(repo.path().join("gh.json"), answer.to_string()).unwrap();
    let run = |id: u64, name: &str, status: &str, conclusion: &str| json!({
        "databaseId": id, "workflowName": name, "event": "push", "status": status, "conclusion": conclusion, "url": "",
    });

    let daemon = start(&data, 0).await;
    let agent = add_mock_agent(&daemon).await;
    let thread = add_thread(&daemon, &repo, &agent, "ci", "auto").await;
    github(json!({ "error": "To get started with GitHub CLI, please run: gh auth login" }));
    assert!(call(&daemon, &thread, "wait_for_ci", json!({})).await.unwrap_err().contains("gh auth login"));
    assert!(call(&daemon, &thread, "wait_for_ci", json!({ "commit": "nope" })).await.unwrap_err().contains("not a commit"));

    github(json!({ "runs": [run(1, "Windows", "completed", "success"), run(2, "iOS", "in_progress", "")] }));
    let made = call(&daemon, &thread, "wait_for_ci", json!({})).await.unwrap();
    assert_eq!(made["wait"]["commit"], json!(commit));
    look_at_ci(&daemon).await;
    assert!(answers(&daemon, &thread).is_empty());

    daemon.close().await;
    let daemon = start(&data, 0).await;
    let shown = daemon.state.store.get_thread(&thread).unwrap().background_tasks;
    assert_eq!(shown[0].name, format!("GitHub CI {}", &commit[..7]));

    github(json!({ "runs": [run(1, "Windows", "completed", "success"), run(2, "iOS", "completed", "success")] }));
    look_at_ci(&daemon).await;
    assert!(!daemon.state.store.list_waits().is_empty(), "another workflow may still start");
    look_at_ci(&daemon).await;
    assert!(answer(&daemon, &thread, 1).await.contains("passed"));
    assert_eq!(noticed(&daemon, &thread, "全部通過"), 1);

    // One failure is enough, and comes with the end of its log.
    call(&daemon, &thread, "wait_for_ci", json!({ "commit": &commit[..8] })).await.unwrap();
    github(json!({
        "runs": [run(3, "Windows", "completed", "failure"), run(4, "iOS", "in_progress", "")],
        "log": "daemon\tTest\t2026-01-01T00:00:00.1Z error: it broke\n",
    }));
    look_at_ci(&daemon).await;
    let told = answer(&daemon, &thread, 2).await;
    assert!(told.contains("Windows: failure") && told.contains("daemon / Test: error: it broke"), "{told}");
    assert!(daemon.state.store.list_waits().is_empty());
    daemon.close().await;
}

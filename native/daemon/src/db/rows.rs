use super::*;

pub(super) const THREAD_COLS: &str = "id, environment_id, environment_name, project_id, project_name, project_monogram,
    parent_thread_id, title, cwd, worktree_path, branch, base_commit,
    provider_instance_id, provider_instance_name, provider_driver, provider_badge,
    model, thinking_level, runtime_mode, acp_session_id, status, settled, unread,
    auto_resume_json, diff_added, diff_removed, active_subagents, total_subagents,
    context_used, context_max, created_at, updated_at, last_message_at,
    EXISTS(SELECT 1 FROM bot_threads WHERE thread_id = threads.id), dismissed";

pub(super) fn map_scheduled_task(r: &Row) -> rusqlite::Result<ScheduledTaskRecord> {
    Ok(ScheduledTaskRecord {
        id: r.get(0)?,
        thread_id: r.get(1)?,
        prompt: r.get(2)?,
        run_at: r.get(3)?,
        cron: r.get(4)?,
        max_runs: r.get(5)?,
        runs: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
        active: r.get::<_, i64>(7)? != 0,
        created_at: r.get(8)?,
        last_run_at: r.get(9)?,
        paused: r.get::<_, i64>(10)? != 0,
    })
}

pub(super) fn map_project(r: &Row) -> rusqlite::Result<Project> {
    Ok(Project {
        repo_key: None,
        missing: false,
        id: r.get(0)?,
        environment_id: r.get(1)?,
        name: r.get(2)?,
        monogram: r.get(3)?,
        path: r.get(4)?,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

pub(super) fn map_provider_instance(r: &Row) -> rusqlite::Result<ProviderInstance> {
    let driver_str: String = r.get(4)?;
    let driver = DriverKind::from_str_opt(&driver_str).unwrap_or(DriverKind::Claude);
    let models_json: Option<String> = r.get(15)?;
    let cached: Vec<ProviderModelInfo> = models_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let legacy_seed = cached.len() > 1
        && cached[0].favorite == Some(true)
        && cached[1..].iter().all(|m| m.favorite.is_none());
    let raw_def: Option<String> = r.get(14)?;
    let default_model = if legacy_seed && raw_def.as_deref() == Some(cached[0].id.as_str()) {
        None
    } else {
        raw_def
    };
    let signed_in_raw: Option<i64> = r.get(19)?;
    let share_raw: Option<i64> = r.get(8)?;
    Ok(ProviderInstance {
        id: r.get(0)?,
        name: r.get(1)?,
        display_name: r.get(2)?,
        badge: r.get(3)?,
        driver,
        enabled: r.get::<_, i64>(5)? != 0,
        show_in_usage: r.get::<_, i64>(6)? != 0,
        config_mode: ConfigMode::from_str_lossy(&r.get::<_, String>(7)?),
        share_host_config: Some(share_raw.map(|v| v != 0).unwrap_or(true)),
        config_dir: r.get(9)?,
        account_dir: r.get(10)?,
        command: r.get(11)?,
        launch_args: r
            .get::<_, Option<String>>(12)?
            .and_then(|s| serde_json::from_str(&s).ok()),
        env: r
            .get::<_, Option<String>>(13)?
            .and_then(|s| serde_json::from_str(&s).ok()),
        default_model,
        models: Some(if legacy_seed { vec![] } else { cached }),
        account_email: r.get(16)?,
        plan_label: r.get(17)?,
        cli_version: r.get(18)?,
        signed_in: signed_in_raw.map(|v| v != 0),
        created_at: r.get(20)?,
        updated_at: r.get(21)?,
    })
}

pub(super) fn map_thread(r: &Row) -> rusqlite::Result<Thread> {
    let auto_resume_json: Option<String> = r.get(23)?;
    Ok(Thread {
        id: r.get(0)?,
        environment_id: r.get(1)?,
        environment_name: r.get(2)?,
        project_id: r.get(3)?,
        project_name: r.get(4)?,
        project_monogram: r.get(5)?,
        parent_thread_id: r.get(6)?,
        title: r.get(7)?,
        cwd: r.get(8)?,
        worktree_path: r.get(9)?,
        branch: r.get(10)?,
        base_commit: r.get(11)?,
        provider_instance_id: r.get(12)?,
        provider_instance_name: r.get(13)?,
        provider_driver: DriverKind::from_str_opt(&r.get::<_, String>(14)?)
            .unwrap_or(DriverKind::Claude),
        provider_badge: r.get(15)?,
        model: r.get(16)?,
        thinking_level: ThinkingLevel::from_str_opt(&r.get::<_, String>(17)?)
            .unwrap_or(ThinkingLevel::Medium),
        runtime_mode: RuntimeMode::from_str_opt(&r.get::<_, String>(18)?)
            .unwrap_or(RuntimeMode::Auto),
        acp_session_id: r.get(19)?,
        status: ThreadStatus::from_str_opt(&r.get::<_, String>(20)?).unwrap_or(ThreadStatus::Idle),
        settled: r.get::<_, i64>(21)? != 0,
        unread: r.get::<_, i64>(22)? != 0,
        auto_resume: auto_resume_json.and_then(|s| serde_json::from_str(&s).ok()),
        diff_added: r.get::<_, Option<i64>>(24)?.unwrap_or(0),
        diff_removed: r.get::<_, Option<i64>>(25)?.unwrap_or(0),
        active_subagents: r.get::<_, Option<i64>>(26)?.unwrap_or(0),
        total_subagents: r.get::<_, Option<i64>>(27)?.unwrap_or(0),
        context_used: r.get::<_, Option<i64>>(28)?.unwrap_or(-1),
        context_max: r.get::<_, Option<i64>>(29)?.unwrap_or(0),
        background_tasks: Vec::new(),
        created_at: r.get(30)?,
        updated_at: r.get(31)?,
        last_message_at: r.get(32)?,
        bot: r.get(33)?,
        dismissed: r.get(34)?,
        asks: false,
    })
}

pub(super) fn map_event(r: &Row) -> rusqlite::Result<ThreadEvent> {
    let payload_json: String = r.get(4)?;
    let payload: Value = serde_json::from_str(&payload_json).unwrap_or_else(|_| json!({}));
    Ok(ThreadEvent {
        seq: r.get(0)?,
        id: r.get(1)?,
        thread_id: r.get(2)?,
        kind: r.get(3)?,
        payload,
        created_at: r.get(5)?,
    })
}

pub(super) fn map_usage_snapshot(r: &Row) -> rusqlite::Result<ProviderUsageSnapshot> {
    let windows_json: String = r.get(10)?;
    Ok(ProviderUsageSnapshot {
        provider_instance_id: r.get(0)?,
        environment_id: r.get(1)?,
        environment_name: r.get(2)?,
        provider_instance_name: r.get(3)?,
        driver: DriverKind::from_str_opt(&r.get::<_, String>(4)?).unwrap_or(DriverKind::Claude),
        display_name: r.get(5)?,
        badge: r.get(6)?,
        available: r.get::<_, i64>(7)? != 0,
        reason: r.get(8)?,
        message: r.get(9)?,
        windows: serde_json::from_str(&windows_json).unwrap_or_default(),
        checked_at: r.get(11)?,
    })
}

pub(super) fn map_tracked_process(r: &Row) -> rusqlite::Result<TrackedProcess> {
    let ports_json: String = r.get(10)?;
    Ok(TrackedProcess {
        id: r.get(0)?,
        environment_id: r.get(1)?,
        environment_name: r.get(2)?,
        pid: r.get::<_, i64>(3)? as u32,
        creation_time: r.get(4)?,
        thread_id: r.get(5)?,
        thread_title: r.get(6)?,
        label: r.get(7)?,
        command_line: r.get(8)?,
        cwd: r.get(9)?,
        ports: serde_json::from_str(&ports_json).unwrap_or_default(),
        memory_mb: r.get(11)?,
        started_at: r.get(12)?,
        status: r.get(13)?,
    })
}

pub(super) fn map_peer(r: &Row) -> rusqlite::Result<StoredPeer> {
    let urls_json: String = r.get(3)?;
    Ok(StoredPeer {
        peer: EnvironmentPeer {
            id: r.get(0)?,
            name: r.get(1)?,
            is_local: r.get::<_, i64>(2)? != 0,
            urls: serde_json::from_str(&urls_json).unwrap_or_default(),
            active_url: r.get(4)?,
            status: r.get(5)?,
            version: r.get(6)?,
            last_seen_at: r.get(7)?,
            tunnel_hostname: r.get(8)?,
            tunnel_running: r.get::<_, i64>(9)? != 0,
        },
        token: r.get(10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
    })
}

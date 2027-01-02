use super::*;

pub(super) fn spawn_background_timers(state: Arc<AppState>) {
    // Initial async probes
    let st_init = state.clone();
    tokio::spawn(async move {
        let _ = st_init.runtimes.check_all().await;
        let _ = st_init.usage.refresh_all().await;
    });
    // Other devices reach this one only through the tunnel, so it waits for nothing.
    let st_tunnel = state.clone();
    tokio::spawn(async move {
        let _ = st_tunnel.tunnel.start_if_configured().await;
    });

    // Scheduler + Process scan every 15s
    let st_15 = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(15));
        tick.tick().await;
        loop {
            tick.tick().await;
            if st_15.stopping.load(Ordering::Relaxed) {
                break;
            }
            st_15.tracker.scan().await;
            let Some(_write) = st_15.begin_write() else { break };
            st_15.sessions.run_due_scheduled_tasks().await;
        }
    });

    // What conversations wait for on this device.
    let st_waits = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(2));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(_write) = st_waits.begin_write() else { break };
            st_waits.sessions.check_waits().await;
        }
    });

    let st_ci = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let answers = st_ci.sessions.ask_github().await;
            let Some(_write) = st_ci.begin_write() else { break };
            st_ci.sessions.act_on_ci(answers).await;
        }
    });

    // Schedules waiting for a quota. Apart from the rest, because reading a quota can take a while.
    let st_resume = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if st_resume.stopping.load(Ordering::Relaxed) {
                break;
            }
            let accounts = st_resume.sessions.accounts_due();
            if !accounts.is_empty() {
                st_resume.usage.refresh_accounts(&accounts).await;
            }
            let Some(_write) = st_resume.begin_write() else { break };
            st_resume.sessions.run_due_auto_resumes().await;
        }
    });

    // Peer health every 30s
    let st_30 = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        tick.tick().await;
        loop {
            tick.tick().await;
            if st_30.stopping.load(Ordering::Relaxed) {
                break;
            }
            st_30.tunnel.keep_running().await;
            st_30.sync_lan(st_30.peers.port()).await;
            let stored = st_30.store.list_peers();
            if stored.is_empty() {
                continue;
            }
            // One unreachable device must not delay the status of the others.
            futures_util::future::join_all(
                stored.iter().map(|p| st_30.peers.refresh_peer(p)),
            )
            .await;
            st_30.drop_revoked_clients();
            st_30.broadcast(&WsServerMessage::PeersUpdated {
                peers: st_30.peers.list_peers(),
            });
            let Some(_write) = st_30.begin_write() else { break };
            st_30.collect_reports().await;
        }
    });

    // Keep one timer for the earliest idle session. The minute tick also
    // rechecks sessions that were previously waiting for a form or secret.
    let st_60 = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        tick.tick().await;
        while !st_60.stopping.load(Ordering::Relaxed) {
            let deadline = st_60.sessions.check_idle_sessions().await;
            tokio::select! {
                _ = st_60.sessions.idle_changed.notified() => {},
                _ = async {
                    if let Some(at) = deadline { tokio::time::sleep_until(at.into()).await; }
                }, if deadline.is_some() => {},
                _ = tick.tick() => { st_60.sessions.check_auto_compact().await; },
                _ = st_60.shutdown_notify.notified() => break,
            }
        }
    });

    let st_usage = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        tick.tick().await;
        loop {
            tick.tick().await;
            if st_usage.stopping.load(Ordering::Relaxed) {
                break;
            }
            st_usage.refresh_due_usage().await;
        }
    });

    // Token statistics every 5 minutes. Agent CLIs delete old logs, so read them in time.
    let st_tokens = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
        while !st_tokens.stopping.load(Ordering::Relaxed) {
            let tokens = st_tokens.tokens.clone();
            tokens.update_prices().await;
            let _ = tokio::task::spawn_blocking(move || tokens.scan()).await;
            tokio::time::sleep(std::time::Duration::from_secs(300)).await;
        }
    });

    // Hourly cleanup
    let st_hr = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        tick.tick().await;
        loop {
            tick.tick().await;
            if st_hr.stopping.load(Ordering::Relaxed) {
                break;
            }
            st_hr.sessions.clean_expired_merged_worktrees().await;
            let hours = st_hr.store.get_app_settings().auto_clean_temp_uploads_hours;
            let _ = clean_expired_temp_uploads(hours);
            if st_hr.sessions.get_active_thread_ids().await.is_empty() {
                let _ = st_hr.store.vacuum_if_fragmented(5 * 1024 * 1024);
            }
        }
    });
}

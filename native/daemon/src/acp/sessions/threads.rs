use super::*;

impl SessionManager {
    pub async fn create_thread(
        self: &Arc<Self>,
        input: CreateThreadInput,
        report_to: Option<ReportTarget>,
    ) -> Result<Thread, String> {
        let cwd = input.cwd.trim();
        if cwd.is_empty() {
            return Err("cwd is required".to_string());
        }
        // Checked before anything is saved: a path of another device would
        // otherwise fail later and stay behind as a project of this one.
        if !tokio::fs::metadata(cwd).await.is_ok_and(|m| m.is_dir()) {
            let device = self.store.get_app_settings().environment_name;
            return Err(format!("「{device}」上沒有這個資料夾：{cwd}"));
        }
        if let Some(id) = &input.id {
            if !crate::protocol::is_thread_id(id) {
                return Err("對話編號格式不符".to_string());
            }
            if let Some(existing) = self.store.get_thread(id) {
                return Ok(existing);
            }
        }
        let instance = self
            .instances
            .get(&input.provider_instance_id)
            .ok_or_else(|| format!("Provider instance \"{}\" not found", input.provider_instance_id))?;
        let runtime_mode = instance.driver.resolve_runtime_mode(input.runtime_mode)?;

        let env_id = self.store.get_environment_id();
        let env_name = self.store.get_app_settings().environment_name;

        let project = if let Some(ref pid) = input.project_id {
            self.store.get_project(pid)
        } else if input.parent_thread_id.is_none()
            && !crate::project_paths::is_managed_worktree(cwd)
            && !Path::new(cwd).starts_with(&self.paths.worktrees_dir)
        {
            Some(self.store.ensure_project_for_cwd(&env_id, cwd))
        } else {
            None
        };

        let mut worktree_path: Option<String> = None;
        let mut branch: Option<String> = None;
        let mut base_commit: Option<String> = None;

        if input.auto_pull == Some(true) {
            if let Ok(Some(notice)) = self.git.pull_if_clean(Path::new(cwd)).await {
                let _ = notice; // logged after creation if needed
            }
        }

        let temp_id = match input.id {
            Some(id) => id,
            None => crate::protocol::make_short_thread_id(),
        };
        if input.isolation.as_deref() == Some("worktree") {
            let (wt, br) = self
                .git
                .create_worktree(Path::new(cwd), &self.paths.worktrees_dir, &temp_id)
                .await?;
            base_commit = self.git.get_head_commit(&wt).await;
            worktree_path = Some(wt.to_string_lossy().into_owned());
            branch = Some(br);
        } else if self.git.is_git_repo(Path::new(cwd)).await {
            branch = self.git.get_branch(Path::new(cwd)).await;
            base_commit = self.git.get_head_commit(Path::new(cwd)).await;
        }

        let model = input
            .model
            .filter(|s| !s.trim().is_empty())
            .or_else(|| instance.default_model.clone())
            .unwrap_or_else(|| "default".to_string());
        let title = input
            .title
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                input
                    .initial_prompt
                    .as_deref()
                    .map(|p| p.trim().chars().take(48).collect::<String>())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "新對話".to_string());

        let thread = self.store.create_thread(CreateThreadRecordInput {
            id: Some(temp_id),
            environment_id: env_id,
            environment_name: env_name,
            project_id: project.as_ref().map(|p| p.id.clone()),
            project_name: project.as_ref().map(|p| p.name.clone()),
            project_monogram: project.as_ref().map(|p| p.monogram.clone()),
            parent_thread_id: input.parent_thread_id.clone(),
            title,
            cwd: cwd.to_string(),
            worktree_path,
            branch,
            base_commit,
            provider_instance_id: instance.id.clone(),
            provider_instance_name: instance.name.clone(),
            provider_driver: instance.driver,
            provider_badge: instance.badge.clone(),
            model,
            thinking_level: input.thinking_level.unwrap_or(ThinkingLevel::Medium),
            runtime_mode,
            acp_session_id: None,
            status: Some(ThreadStatus::Idle),
        });
        if let Some(target) = &report_to {
            self.store.set_report_target(&thread.id, target)?;
        }
        self.emit_thread_upsert(thread.clone());
        if let Some(ref pid) = thread.parent_thread_id {
            self.refresh_parent_after_child_change(pid).await;
        }

        if let Some(prompt) = input.initial_prompt.filter(|p| !p.trim().is_empty()) {
            let _ = self
                .send_message(
                    &thread.id,
                    SendMessageInput {
                        id: None,
                        content: prompt,
                        expected_selection: None,
                        attachments: input.attachments,
                        model: None,
                        thinking_level: None,
                        runtime_mode: None,
                        provider_instance_id: None,
                        mode: None,
                    },
                )
                .await?;
            return Ok(self.store.get_thread(&thread.id).unwrap_or(thread));
        }

        Ok(thread)
    }

    pub async fn patch_thread(
        &self,
        id: &str,
        provider_instance_id: Option<String>,
        title: Option<String>,
        unread: Option<bool>,
        model: Option<String>,
        thinking_level: Option<ThinkingLevel>,
        runtime_mode: Option<RuntimeMode>,
    ) -> Result<Option<Thread>, String> {
        let Some(existing) = self.store.get_thread(id) else { return Ok(None) };
        let driver = provider_instance_id
            .as_ref()
            .and_then(|next| self.instances.get(next))
            .map_or(existing.provider_driver, |inst| inst.driver);
        if runtime_mode.is_some() || driver != existing.provider_driver {
            driver.resolve_runtime_mode(Some(runtime_mode.unwrap_or(existing.runtime_mode)))?;
        }
        let mut patch = ThreadPatch {
            title,
            unread,
            model,
            thinking_level,
            runtime_mode,
            ..Default::default()
        };

        if let Some(ref next_inst_id) = provider_instance_id {
            if next_inst_id != &existing.provider_instance_id {
                if let Some(inst) = self.instances.get(next_inst_id) {
                    patch.provider_instance_id = Some(inst.id);
                    patch.provider_instance_name = Some(inst.name);
                    patch.provider_driver = Some(inst.driver);
                    patch.provider_badge = Some(inst.badge);
                    patch.acp_session_id = Some(None);
                    // Keep the original account on the schedule. The due loop pauses it
                    // until that account is selected again or the user cancels it.
                    // An agent that still works finishes first. The next message closes it.
                    let mut sessions = self.sessions.lock().await;
                    let working = self.active_turns.lock().contains(id)
                        || sessions.get(id).is_some_and(|s| s.busy || !s.activity.is_empty());
                    let idle = if working { None } else { sessions.remove(id) };
                    drop(sessions);
                    if !working {
                        self.record_current_session(&existing);
                    }
                    if let Some(live) = idle {
                        self.close_session(id, live).await;
                    }
                }
            }
        }

        let Some(updated) = self.store.update_thread(id, patch) else { return Ok(None) };
        self.emit_thread_upsert(updated.clone());
        Ok(Some(updated))
    }

    pub fn set_bot(&self, id: &str, enabled: bool) -> Result<Option<Thread>, String> {
        let updated = self.store.set_bot(id, enabled).map_err(|e| e.to_string())?;
        if let Some(thread) = &updated {
            self.emit_thread_upsert(thread.clone());
        }
        Ok(updated)
    }

    pub fn organize_thread(
        &self,
        thread_id: &str,
        action: &str,
        title: Option<&str>,
    ) -> Result<Option<Thread>, String> {
        let Some(_existing) = self.store.get_thread(thread_id) else {
            return Ok(None);
        };
        let patch = match action {
            "settle" => ThreadPatch {
                settled: Some(true),
                unread: Some(false),
                ..Default::default()
            },
            "unsettle" => ThreadPatch {
                settled: Some(false),
                ..Default::default()
            },
            "dismiss" => ThreadPatch {
                dismissed: Some(true),
                unread: Some(false),
                ..Default::default()
            },
            "rename" => {
                let t = title
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "title is required for rename".to_string())?;
                ThreadPatch {
                    title: Some(t.to_string()),
                    ..Default::default()
                }
            }
            other => return Err(format!("Unknown organize action: {other}")),
        };
        let updated = self.store.update_thread(thread_id, patch);
        if let Some(ref u) = updated {
            self.emit_thread_upsert(u.clone());
        }
        Ok(updated)
    }

    pub async fn delete_thread(&self, thread_id: &str) -> bool {
        let existing = self.store.get_thread(thread_id);
        if let Some(live) = self.sessions.lock().await.remove(thread_id) {
            live.client.dispose().await;
        }
        self.store.set_background_tasks(thread_id, Vec::new());
        self.active_turns.lock().remove(thread_id);
        self.queued_messages.lock().remove(thread_id);
        self.pending_secrets.lock().remove(thread_id);

        if let Some(ref t) = existing {
            if let Some(ref wt) = t.worktree_path {
                let wt_key = std::fs::canonicalize(wt)
                    .map(|p| crate::git::strip_win_verbatim(&p))
                    .unwrap_or_else(|_| std::path::PathBuf::from(wt));
                let shared_by_other = self
                    .store
                    .list_threads(&crate::db::ThreadListFilter::default())
                    .into_iter()
                    .any(|other| {
                        other.id != t.id
                            && other.worktree_path.as_deref().map(|ow| {
                                std::fs::canonicalize(ow)
                                    .map(|p| crate::git::strip_win_verbatim(&p))
                                    .unwrap_or_else(|_| std::path::PathBuf::from(ow))
                                    == wt_key
                            }) == Some(true)
                    });
                if !shared_by_other {
                    let _ = self
                        .git
                        .cleanup_managed_worktree(
                            Path::new(&t.cwd),
                            &self.paths.worktrees_dir,
                            Path::new(wt),
                            t.branch.as_deref(),
                        )
                        .await;
                }
            }
        }
        let deleted = self.store.delete_thread(thread_id);
        if deleted {
            self.emit_thread_deleted(
                thread_id.to_string(),
                existing.as_ref().map(|t| t.provider_driver),
            );
            if let Some(ref pid) = existing.as_ref().and_then(|t| t.parent_thread_id.clone()) {
                self.refresh_parent_after_child_change(pid).await;
            }
        }
        deleted
    }

    pub async fn clean_expired_merged_worktrees(&self) -> u64 {
        let settings = self.store.get_app_settings();
        if !settings.auto_clean_merged_worktrees {
            return 0;
        }
        let max_age_days = settings.auto_clean_worktree_days;
        if max_age_days == 0 {
            return 0;
        }
        let cutoff = Utc::now() - Duration::days(max_age_days as i64);
        let all_threads = self
            .store
            .list_threads(&crate::db::ThreadListFilter::default());

        // Count how many threads reference each canonicalized worktree path so we never remove a shared one
        let mut wt_ref_counts: HashMap<std::path::PathBuf, usize> = HashMap::new();
        for t in &all_threads {
            if let Some(ref wt) = t.worktree_path {
                let key = std::fs::canonicalize(wt)
                    .map(|p| crate::git::strip_win_verbatim(&p))
                    .unwrap_or_else(|_| std::path::PathBuf::from(wt));
                *wt_ref_counts.entry(key).or_insert(0) += 1;
            }
        }

        let mut cleaned = 0u64;
        for candidate in all_threads {
            let Some(ref wt) = candidate.worktree_path else {
                continue;
            };
            if matches!(
                candidate.status,
                ThreadStatus::Running
                    | ThreadStatus::WaitingSubagent
                    | ThreadStatus::NeedsApproval
            ) {
                continue;
            }
            let ts_str = if !candidate.last_message_at.is_empty() {
                candidate.last_message_at.as_str()
            } else {
                candidate.updated_at.as_str()
            };
            let Ok(ts) = DateTime::parse_from_rfc3339(ts_str) else {
                continue;
            };
            if ts.with_timezone(&Utc) > cutoff {
                continue;
            }
            let wt_key = std::fs::canonicalize(wt)
                .map(|p| crate::git::strip_win_verbatim(&p))
                .unwrap_or_else(|_| std::path::PathBuf::from(wt));
            if wt_ref_counts.get(&wt_key).copied().unwrap_or(0) > 1 {
                continue;
            }
            if self.active_turns.lock().contains(&candidate.id)
                || self.sessions.lock().await.contains_key(&candidate.id)
            {
                continue;
            }
            // Re-fetch right before removal to avoid stale status
            let Some(current) = self.store.get_thread(&candidate.id) else {
                continue;
            };
            let Some(ref current_wt) = current.worktree_path else {
                continue;
            };
            if matches!(
                current.status,
                ThreadStatus::Running
                    | ThreadStatus::WaitingSubagent
                    | ThreadStatus::NeedsApproval
            ) {
                continue;
            }
            let res = self
                .git
                .cleanup_managed_worktree(
                    Path::new(&current.cwd),
                    &self.paths.worktrees_dir,
                    Path::new(current_wt),
                    current.branch.as_deref(),
                )
                .await;
            if !res.worktree_removed && !res.branch_deleted {
                continue;
            }
            cleaned += 1;
            if let Some(updated) = self.store.update_thread(
                &current.id,
                ThreadPatch {
                    worktree_path: if res.worktree_removed {
                        Some(None)
                    } else {
                        None
                    },
                    branch: if res.branch_deleted { Some(None) } else { None },
                    ..Default::default()
                },
            ) {
                self.emit_thread_upsert(updated);
            }
        }
        cleaned
    }
}

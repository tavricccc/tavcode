use super::*;

impl TavcodeApp {
    /// Tells the thread's device that its reply was seen, so every other device shows it read too.
    pub(super) fn mark_viewed_read(&mut self, window: &Window) {
        if self.just_read.is_some() && self.just_read != self.active_thread_id {
            self.just_read = None;
        }
        if !window.is_window_active() || !matches!(self.active_modal, ActiveModal::None) || !self.thread_in_sight() {
            return;
        }
        let Some(thread) = self.active_thread().filter(|t| t.unread) else { return };
        // Out of reach, it stays unread here as well: the other devices still show it so.
        let Ok(base) = self.base_url_for_env(&thread.environment_id) else { return };
        let id = thread.id.clone();
        if let Some(thread) = self.threads.iter_mut().find(|t| t.id == id) {
            thread.unread = false;
        }
        self.just_read = Some(id.clone());
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            let patch = serde_json::json!({ "unread": false });
            if let Ok(updated) = api.update_thread(&id, &patch, base.as_deref()).await {
                let _ = tx.send(UiSignal::ThreadUpdated(Box::new(updated)));
            }
        });
    }

    pub(crate) fn active_thread(&self) -> Option<&Thread> {
        let id = self.active_thread_id.as_deref()?;
        self.threads.iter().find(|t| t.id == id)
    }

    pub(crate) fn filtered_threads(&self) -> Vec<Thread> {
        let q = self.filter_query.trim().to_lowercase();
        let mut out: Vec<Thread> = self
            .threads
            .iter()
            .filter(|t| {
                if let Some(env_id) = &self.filter_env {
                    if t.environment_id != *env_id {
                        return false;
                    }
                }
                if !self.filter_include_subagents && t.parent_thread_id.is_some() {
                    return false;
                }
                if !q.is_empty() {
                    let in_title = t.title.to_lowercase().contains(&q);
                    let in_proj = t
                        .project_name
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q);
                    let in_id = t.id.to_lowercase().contains(&q);
                    let in_content = self.search_matches.contains_key(&t.id);
                    if !in_title && !in_proj && !in_id && !in_content {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();
        let concerns: HashMap<String, standing::Concern> =
            out.iter().map(|thread| (thread.id.clone(), self.listed_concern(thread))).collect();
        // Bots stay in place when a background turn finishes.
        out.sort_by(|a, b| match (a.bot, b.bot) {
            (true, true) => a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)),
            (false, false) => {
                concerns[&a.id].cmp(&concerns[&b.id]).then_with(|| b.last_message_at.cmp(&a.last_message_at))
            }
            _ => b.bot.cmp(&a.bot),
        });
        out
    }

    pub(crate) fn focus_pane(&mut self, id: panes::PaneId, cx: &mut Context<Self>) {
        if self.active_thread_id == id {
            return;
        }
        self.timeline_state.clear_replies();
        // Save outgoing main thread's drawer state and restore incoming thread's state (per main thread)
        let prev_id = self.active_thread_id.clone();
        let prev_ql = self.quick_look.take();
        match prev_ql.as_ref().map(|ql| &ql.body) {
            Some(QuickLookBody::Audio(player)) => player.pause(),
            Some(QuickLookBody::Video(player)) => player.player().pause(),
            _ => {}
        }
        self.drawer_state
            .save_for(prev_id.as_deref(), self.drawer_open, prev_ql);

        self.active_thread_id = id.clone();
        self.model_picker_open = false;
        self.model_picker_target = None;
        self.timeline_state.selection.borrow_mut().clear();
        let live_ids: HashSet<String> = self.threads.iter().map(|t| t.id.clone()).collect();
        (self.drawer_open, self.quick_look) = self.drawer_state.restore_for(id.as_deref(), &live_ids);
        if let Some(tid) = &id { self.timeline_state.set_following(tid, true); }
        if let Some(thread_id) = id {
            let mut target_env_id: Option<String> = None;
            // Visiting a neighbour must not change the device, folder or model of an open draft,
            // nor of a closed one whose files are already on its device.
            let draft_follows = !self.has_open_draft() && self.attachments_for("new").is_empty();
            let mut draft_target = None;
            if let Some(t) = self.threads.iter().find(|t| t.id == thread_id) {
                target_env_id = Some(t.environment_id.clone());
                if draft_follows {
                    self.selected_provider_instance_id = Some(t.provider_instance_id.clone());
                    self.selected_model = t.model.clone();
                    self.selected_thinking = t.thinking_level;
                    self.selected_runtime_mode = t.runtime_mode;
                    draft_target = Some((t.environment_id.clone(), t.cwd.clone()));
                }
            }
            if let Some((env_id, cwd)) = draft_target {
                self.set_draft_target(env_id, cwd, cx);
            }
            if !self.events_by_thread.contains_key(&thread_id) || self.offline.saved.contains(&thread_id) {
                self.fetch_thread_history(thread_id.clone());
            } else {
                let last_seq = self
                    .events_by_thread
                    .get(&thread_id)
                    .and_then(|ev| ev.iter().map(|e| e.seq).max())
                    .unwrap_or(0);
                if let Some(tx) = target_env_id.as_deref().and_then(|eid| self.ws_tx_for_env(eid)) {
                    let _ = tx.send(WsCommand::SubscribeThread {
                        thread_id: thread_id.clone(),
                        after_seq: last_seq,
                    });
                }
            }
            if self.drawer_open {
                self.refresh_drawer_data();
            }
        }
        cx.notify();
    }

    pub(crate) fn show_in_focused_pane(&mut self, id: panes::PaneId, cx: &mut Context<Self>) {
        let focused = self.active_thread_id.clone();
        self.layout.select(&focused, &id);
        self.focus_pane(id, cx);
    }

    pub(crate) fn select_thread(&mut self, thread_id: String, cx: &mut Context<Self>) {
        self.show_in_focused_pane(Some(thread_id), cx);
        self.show_chat();
    }

    /// The user has seen how it ended and wants no more reminding.
    pub(crate) fn put_aside(&mut self, thread_id: &str) {
        self.just_read = None;
        self.organize_conversation(thread_id, "dismiss");
    }

    pub(super) fn organize_conversation(&mut self, thread_id: &str, action: &'static str) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id).cloned() else {
            return;
        };
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(b) => b,
            Err(err) => {
                self.toast(err, true);
                return;
            }
        };
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        let tid = thread_id.to_string();
        self.rt.spawn(async move {
            match api.organize_thread(&tid, action, None, base.as_deref()).await {
                Ok(updated) => {
                    let _ = tx.send(UiSignal::ThreadUpdated(Box::new(updated)));
                }
                Err(e) => {
                    let _ = tx.send(UiSignal::Toast {
                        text: format!("更新對話失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    }

    pub(crate) fn ask_to_delete_thread(&mut self, thread_id: &str) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id) else { return };
        let mut title: String = crate::format::single_line_title(&thread.title).chars().take(41).collect();
        if title.chars().count() > 40 {
            title.pop();
            title.push('…');
        }
        self.modal_state.confirm = Some(modals::settings::PendingConfirm {
            message: format!("刪除「{title}」？之後無法復原"),
            confirm_label: "刪除".to_string(),
            action: modals::settings::ConfirmActionKind::DeleteThread { id: thread_id.to_string() },
        });
    }

    pub(crate) fn delete_thread_now(&mut self, thread_id: String) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id).cloned() else {
            return;
        };
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(b) => b,
            Err(err) => {
                self.toast(err, true);
                return;
            }
        };
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            match api.delete_thread(&thread_id, base.as_deref()).await {
                Ok(_) => {
                    let _ = tx.send(UiSignal::ThreadDeleted(thread_id));
                }
                Err(e) => {
                    let _ = tx.send(UiSignal::Toast {
                        text: format!("刪除對話失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    }

    pub(super) fn remove_thread_local(&mut self, thread_id: &str, cx: &mut Context<Self>) {
        self.threads.retain(|t| t.id != thread_id);
        self.events_by_thread.remove(thread_id);
        self.history_before.remove(thread_id);
        self.loading_history.remove(thread_id);
        self.offline.loading.remove(thread_id);
        self.offline.saved.remove(thread_id);
        self.blocks_cache.remove(thread_id);
        self.composer_inputs.remove(thread_id);
        self.queue.edits.remove(thread_id);
        self.queue.expanded.remove(thread_id);
        self.pending_attachments_by_key.remove(thread_id);
        if self.floating_card.as_deref() == Some(thread_id) {
            self.floating_card = None;
        }
        let focus = self.active_thread_id.clone();
        let next = self.layout.retain(&focus, |p| p.as_deref() != Some(thread_id));
        self.focus_pane(next, cx);
    }

    pub(crate) fn toggle_find(&mut self, thread_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.as_ref().is_some_and(|f| f.thread_id == thread_id) {
            self.find = None;
        } else {
            self.find = Some(FindState {
                thread_id: thread_id.to_string(),
                query: String::new(),
                match_index: 0,
            });
            self.find_input.update(cx, |i, cx| i.clear(cx));
            let handle = self.find_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    pub(crate) fn find_match_count(&self, thread_id: &str, query: &str) -> usize {
        self.timeline_state.find_match_count(thread_id, query).unwrap_or(0)
    }

    pub(crate) fn step_find_match(&mut self, delta: isize) {
        let Some(f) = &self.find else { return };
        let count = self.find_match_count(&f.thread_id, &f.query);
        if count == 0 {
            return;
        }
        if let Some(f) = &mut self.find {
            f.match_index = (f.match_index as isize + delta).rem_euclid(count as isize) as usize;
        }
    }

    pub(super) fn fetch_thread_history(&mut self, thread_id: String) {
        self.request_history(thread_id, None);
    }

    pub(super) fn request_history(&mut self, thread_id: String, before: Option<i64>) {
        if self.loading_history.get(&thread_id) == Some(&before) { return; }
        if self.offline.active() {
            return self.load_offline_history(thread_id);
        }
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let Some(env_id) = self.threads.iter().find(|t| t.id == thread_id).map(|t| t.environment_id.clone()) else { return };
        if before.is_none() && self.offline.connecting.contains(&env_id) {
            return self.load_offline_history(thread_id);
        }
        let base = match self.base_url_for_env(&env_id) {
            Ok(b) => b,
            Err(_) if before.is_none() && (self.remote.connected || !self.is_primary_env(&env_id)) => {
                return self.load_offline_history(thread_id);
            }
            Err(err) => {
                let _ = ui_tx.send(UiSignal::Toast {
                    text: err,
                    is_error: true,
                });
                return;
            }
        };
        self.offline.loading.remove(&thread_id);
        self.loading_history.insert(thread_id.clone(), before);
        // The computer itself answers as fast as its disk.
        if before.is_none() && (base.is_some() || self.remote.connected) && !self.events_by_thread.contains_key(&thread_id) {
            self.read_saved_history(thread_id.clone());
        }
        self.rt.spawn(async move {
            let result = match api.history_page(&thread_id, before, base.as_deref()).await {
                Ok(page) => Ok(page),
                Err(error) if before.is_none() && !crate::api::is_unreachable(&error) => api.get_thread_events(&thread_id, None, base.as_deref())
                    .await.map(|events| HistoryPageResponse {
                        events, commands: None, turns: Vec::new(), before: 0,
                    }),
                Err(error) => Err(error),
            };
            let _ = ui_tx.send(UiSignal::HistoryLoaded { thread_id, requested_before: before, result });
        });
    }

    pub(crate) fn trigger_full_text_search(&mut self, query: String) {
        self.search_seq = self.search_seq.wrapping_add(1);
        let seq = self.search_seq;
        let q = query.trim().to_string();
        if q.is_empty() {
            self.search_loading = false;
            self.search_matches.clear();
            return;
        }
        self.search_loading = true;
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        let peer_urls: Vec<String> = self
            .peers
            .iter()
            .filter(|p| !p.is_local && p.status == "online")
            .filter_map(|p| p.active_url.clone())
            .collect();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(180)).await;
            let mut merged = HashMap::new();
            if let Ok(hits) = api.search_threads(&q, None).await {
                for h in hits {
                    merged.insert(h.thread_id.clone(), h);
                }
            }
            for url in peer_urls {
                if let Ok(hits) = api.search_threads(&q, Some(&url)).await {
                    for h in hits {
                        merged.insert(h.thread_id.clone(), h);
                    }
                }
            }
            let _ = tx.send(UiSignal::SearchResultsLoaded {
                seq,
                matches: merged,
            });
        });
    }

    pub(crate) fn answer_approval(&mut self, thread_id: &str, decision: ApprovalDecisionInput) {
        let (request, id, tx) = (decision.request_id.clone(), thread_id.to_owned(), self.ui_tx.clone());
        match self.device_of(thread_id) {
            Err(error) => self.toast(error, true),
            Ok(_) if !self.answering.insert(request.clone()) => {}
            Ok((api, base)) => {
                self.rt.spawn(async move {
                    if let Err(error) = api.approve(&id, &decision, base.as_deref()).await {
                        let _ = tx.send(UiSignal::AnswerFailed(request, error.to_string()));
                    }
                });
            }
        }
    }

    pub(crate) fn answer_secret(&mut self, thread_id: &str, answer: SecretSubmissionInput) {
        let (request, id, tx) = (answer.request_id.clone(), thread_id.to_owned(), self.ui_tx.clone());
        match self.device_of(thread_id) {
            Err(error) => self.toast(error, true),
            Ok(_) if !self.answering.insert(request.clone()) => {}
            Ok((api, base)) => {
                self.rt.spawn(async move {
                    if let Err(error) = api.submit_secret(&id, &answer, base.as_deref()).await {
                        let _ = tx.send(UiSignal::AnswerFailed(request, error.to_string()));
                    }
                });
            }
        }
    }

    pub(crate) fn stop_background_task(&self, thread_id: &str, task_id: &str) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id).cloned() else {
            return;
        };
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let task_id = task_id.to_string();
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(base) => base,
            Err(text) => {
                let _ = ui_tx.send(UiSignal::Toast { text, is_error: true });
                return;
            }
        };
        self.rt.spawn(async move {
            if let Err(e) = api.stop_background_task(&thread.id, &task_id, base.as_deref()).await {
                let _ = ui_tx.send(UiSignal::Toast { text: format!("停止失敗：{e}"), is_error: true });
            }
        });
    }

    pub(crate) fn stop_thread(&self, thread_id: &str) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id).cloned() else {
            return;
        };
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(b) => b,
            Err(err) => {
                let _ = ui_tx.send(UiSignal::Toast {
                    text: err,
                    is_error: true,
                });
                return;
            }
        };
        self.rt.spawn(async move {
            if let Err(e) = api.stop_thread(&thread.id, base.as_deref()).await {
                let _ = ui_tx.send(UiSignal::Toast {
                    text: format!("停止失敗：{e}"),
                    is_error: true,
                });
            }
        });
    }

    pub(crate) fn refresh_drawer_data(&mut self) {
        let Some(thread) = self.active_thread().cloned() else {
            return;
        };
        if self.drawer_open && self.drawer_state.tabs.is_empty() {
            self.drawer_state.active_tab_id = Some(String::new());
            return;
        }
        let Some(active) = self.drawer_state.active_tab().cloned() else {
            return;
        };
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(b) => b,
            Err(err) => {
                let _ = ui_tx.send(UiSignal::Toast {
                    text: err,
                    is_error: true,
                });
                return;
            }
        };
        match active.kind {
            drawer::DrawerTabKind::Diff => {
                let tid = thread.id.clone();
                self.drawer_state.diff_loading.insert(tid.clone());
                self.rt.spawn(async move {
                    if let Ok(files) = api.get_diff(&tid, base.as_deref()).await {
                        let _ = ui_tx.send(UiSignal::DiffLoaded {
                            thread_id: tid,
                            files,
                        });
                    }
                });
            }
            drawer::DrawerTabKind::Files => {
                self.load_drawer_files_dir(thread.id.clone(), String::new());
            }
            drawer::DrawerTabKind::Subagent { thread_id } => {
                if !self.events_by_thread.contains_key(&thread_id) {
                    self.fetch_thread_history(thread_id);
                }
            }
            drawer::DrawerTabKind::Subagents
            | drawer::DrawerTabKind::Tasks
            | drawer::DrawerTabKind::Preview { .. } => {}
        }
    }

    pub(crate) fn load_diff_file(&self, thread_id: String, path: String) {
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base = match self
            .threads
            .iter()
            .find(|t| t.id == thread_id)
            .map(|t| self.base_url_for_env(&t.environment_id))
        {
            Some(Ok(b)) => b,
            Some(Err(err)) => {
                let _ = ui_tx.send(UiSignal::Toast {
                    text: err,
                    is_error: true,
                });
                return;
            }
            None => None,
        };
        self.rt.spawn(async move {
            let diff = match api.get_diff_file(&thread_id, &path, base.as_deref()).await {
                Ok(res) => res.diff,
                Err(e) => format!("無法載入變更內容：{e}"),
            };
            let _ = ui_tx.send(UiSignal::DiffFileLoaded {
                thread_id,
                path,
                diff,
            });
        });
    }
}

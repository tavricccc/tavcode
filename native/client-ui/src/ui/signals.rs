use super::*;

pub enum UiSignal {
    Tray(TrayAction),
    DaemonStopped(Result<(), String>),
    HtmlShotLoaded {
        key: String,
        shot: html_card::HtmlShot,
    },
    PdfPageLoaded {
        request_id: u64,
        body: QuickLookBody,
    },
    /// Drops expired toasts and refreshes relative times.
    Tick,
    BootstrapLoaded(Box<BootstrapSnapshot>),
    BootstrapError(String),
    /// A form answer did not arrive, so it can be sent again.
    FormReplyFailed(String, String),
    RemoteReady(Box<anyhow::Result<remote::Connection>>),
    WsEvent(WsEvent),
    /// Messages saved on this device, `None` when there are none.
    SavedHistory {
        thread_id: String,
        events: Option<Vec<ThreadEvent>>,
    },
    /// A conversation whose messages got lost on the way.
    RetryHistory(String),
    HistoryLoaded {
        thread_id: String,
        requested_before: Option<i64>,
        result: anyhow::Result<HistoryPageResponse>,
    },
    DiffLoaded {
        thread_id: String,
        files: Vec<DiffFileSummary>,
    },
    DiffFileLoaded {
        thread_id: String,
        path: String,
        diff: String,
    },
    DrawerFilesLoaded {
        thread_id: String,
        dir: String,
        entries: Vec<FileEntry>,
    },
    GalleryImageLoaded {
        key: String,
        state: messages::CachedGalleryImage,
    },
    EntryClicked {
        request_id: u64,
        thread_id: String,
        event_id: Option<String>,
        file_ref: ParsedFileRef,
        entry: Result<ClickedEntry, String>,
    },
    QuickLookLoaded {
        request_id: u64,
        thread_id: String,
        env_id: String,
        anchor_path: String,
        subpath: String,
        parent_subpath: Option<String>,
        resolved_path: String,
        display_name: String,
        is_folder: bool,
        body: QuickLookBody,
    },
    /// The conversations asked for by pulling the list have arrived, or could not be read.
    ThreadsRefreshed(Result<(), String>),
    QueueAnswered { thread_id: String, action: String, result: Result<(), String> },
    ResumeAnswered { thread_id: String, action: resume::ResumeAction, result: Result<Box<Thread>, String> },
    /// An answer to a permission or a secret did not arrive.
    AnswerFailed(String, String),
    ThreadCreated(Box<Thread>),
    ThreadUpdated(Box<Thread>),
    ThreadDeleted(String),
    SendFailed(String, String),
    RestoreDraft(String, WithdrawnMessage),
    MessageSent {
        target_key: String,
        accepted: Option<Box<ThreadEvent>>,
        sent_attachment_ids: Vec<u64>,
    },
    SearchResultsLoaded {
        seq: u64,
        matches: HashMap<String, ThreadSearchMatch>,
    },
    MaintenanceStatsLoaded(MaintenanceStats),
    InstanceUpdated(Box<ProviderInstance>),
    /// A downloaded file, to show in the system's viewer or to keep.
    FileFetched { name: String, bytes: Vec<u8>, view: bool },
    UsageRefreshed(Vec<ProviderUsageSnapshot>),
    UsageRefreshFailed(String),
    PeerUsage(String, Vec<ProviderUsageSnapshot>),
    /// A clicked notification.
    OpenThread(String),
    ModelsDiscovered(Result<(), String>),
    ThemeRemoved(Result<(), String>),
    TokenUsage(TokenUsageReport),
    TokenUsageDone(Option<String>),
    PeerProcesses(String, Vec<TrackedProcess>),
    UploadProgress { target_key: String, id: u64, percent: u8 },
    PreviewProgress { request_id: u64, percent: u8 },
    /// A notice that stays while something runs. No text takes it away.
    /// New text for the toast of something that runs, or that it ended.
    RunningNotice { id: u64, text: Option<String> },
    AttachmentUploaded {
        target_key: String,
        id: u64,
        result: Result<(String, Option<String>), String>,
    },
    PairCodeGenerated(PairingBundle),
    PeerLinked(Box<EnvironmentPeer>),
    PeerRemoved(String),
    PeerSnapshotLoaded {
        sync_gen: u64,
        peer_id: String,
        active_url: String,
        snapshot: Box<BootstrapSnapshot>,
        before: peers::ThreadVersions,
    },
    NetworkChanged,
    RemoteSocket(u64, WsEvent),
    MemberReady(u64, Box<remote::Connection>, peers::ThreadVersions),
    GroupMembers(u64, crate::protocol::GroupMembers),
    LeftGroup(Result<(), String>),
    GroupGrants(u64, Vec<crate::protocol::PeerConnectionGrant>),
    PeerSyncDone {
        sync_gen: u64,
        origins: HashSet<String>,
    },
    PeerConnection {
        peer_id: String,
        link_id: u64,
        connected: bool,
    },
    PeerInstances(String, Vec<ProviderInstance>),
    PeerAutoResume(String, bool),
    PrimaryRefreshed {
        socket_id: u64,
        snapshot: Box<BootstrapSnapshot>,
        before: peers::ThreadVersions,
    },
    FolderBrowsed {
        seq: u64,
        result: Result<DirListing, String>,
    },
    PeerOffline {
        sync_gen: u64,
        peer_id: String,
    },
    RuntimeUpdated(AcpRuntimeInfo),
    ThemesLoaded(Vec<(String, ThemeJsonV1)>),
    UpdateChecked(UpdateState),
    VoiceTranscribed {
        generation: u64,
        target_key: String,
        text: String,
    },
    VoiceFailed(u64, String),
    ModalSignal(modals::ModalSignal),
    Toast {
        text: String,
        is_error: bool,
    },
}

impl TavcodeApp {
    pub(super) fn handle_signal(&mut self, signal: UiSignal, cx: &mut Context<Self>) {
        match signal {
            UiSignal::Tray(action) => self.handle_tray(action, cx),
            UiSignal::DaemonStopped(Ok(())) => self.quit(cx),
            UiSignal::DaemonStopped(Err(e)) => {
                self.quitting = false;
                self.show_main_window(cx);
                self.toast(format!("未能停止背景服務：{e}"), true);
            }
            UiSignal::Tick => {
                self.save_offline(false);
                if self.remote.retry {
                    self.resume_pairing();
                }
                self.toasts.retain(|t| t.running.is_some() || t.created.elapsed() < TOAST_LIFETIME);
                // The event log is enough to rebuild inactive timelines on demand.
                self.blocks_cache.retain(|id, _| {
                    self.layout.panes.iter().flatten().any(|pane| pane == id)
                        || self.drawer_state.tabs.iter().any(|tab| matches!(
                            &tab.kind, drawer::DrawerTabKind::Subagent { thread_id } if thread_id == id
                        ))
                });
            }
            UiSignal::BootstrapLoaded(snap) => {
                self.daemon_error = None;
                self.primary_environment = Some(snap.environment.clone());
                // Only treat the connected daemon's environment as truly local when ALL of these hold:
                // 1) the daemon endpoint is a verified local loopback instance, AND
                // 2) the daemon itself reports `environment.is_local == true`, AND
                // 3) this platform can open its files.
                if self.daemon_cfg.is_local_loopback() && snap.environment.is_local && supports(Feature::LocalFiles) {
                    self.local_environment = Some(snap.environment.clone());
                } else {
                    self.local_environment = None;
                }
                self.peers = snap.peers;
                self.settings = snap.settings;
                self.instances = snap.instances;
                self.runtimes = snap.runtimes;
                if self.offline.active() {
                    self.projects.retain(|p| p.environment_id != snap.environment.id);
                    self.threads.retain(|t| t.environment_id != snap.environment.id);
                    self.projects.extend(snap.projects.unwrap_or_default());
                    self.threads.extend(snap.threads);
                } else {
                    self.projects = snap.projects.unwrap_or_default();
                    self.threads = snap.threads;
                }
                self.usage = snap.usage;
                self.processes = snap.processes;
                self.show_saved_peers();
                self.leave_offline(cx);

                // Resolve paired remote devices: fetch `/api/peers/connections`, verify
                // `environmentId` before attaching tokens, and load remote peer threads/usage/processes.
                self.sync_peer_connections();
                self.fetch_custom_themes();
                if self.usage_tokens_open {
                    self.refresh_token_usage();
                }
                let tunnel_host = self.settings.tunnel_hostname.clone();
                self.tunnel_hostname_input
                    .update(cx, |i, cx| i.set_text(tunnel_host, cx));

                self.apply_saved_theme(cx);

                if self.selected_provider_id.is_none() {
                    self.selected_provider_id = self.instances.first().map(|i| i.id.clone());
                }
                self.restore_attachments("new", cx);
                self.sync_provider_editor_inputs(cx);
                modals::sync_settings_inputs(self, cx);
                if let ActiveModal::Settings(sec) = self.active_modal {
                    modals::on_open_settings_section(self, sec, cx);
                }
                self.sync_draft_selection();

                // Auto-select first top-level thread if none selected
                if !self.remote.connected && self.active_thread_id.is_none() {
                    if let Some(first) = self
                        .threads
                        .iter()
                        .find(|t| t.parent_thread_id.is_none())
                        .or_else(|| self.threads.first())
                    {
                        let id = first.id.clone();
                        self.show_in_focused_pane(Some(id), cx);
                    }
                }
                self.save_offline(true);
                if matches!(self.active_modal, ActiveModal::None)
                    && !self.daemon_cfg.is_unpaired()
                    && self.modal_state.quick_setup_version != modals::quick_setup::QUICK_SETUP_VERSION
                {
                    self.open_quick_setup(cx);
                }
            }
            UiSignal::FormReplyFailed(request_id, error) => {
                self.timeline_state.forms.busy.remove(&request_id);
                self.toast(format!("回覆表單失敗：{error}"), true);
            }
            UiSignal::BootstrapError(err) => {
                self.daemon_error = Some(err);
                self.enter_offline(cx);
            }
            UiSignal::NetworkChanged => self.probe_connections(),
            UiSignal::RemoteSocket(id, event) => {
                if self.remote.socket_id == id { self.handle_signal(UiSignal::WsEvent(event), cx); }
            }
            UiSignal::MemberReady(generation, connection, before) => {
                self.member_ready(generation, *connection, &before, cx);
            }
            UiSignal::RemoteReady(result) => self.finish_pairing(*result, cx),
            UiSignal::WsEvent(ev) => match ev {
                WsEvent::PairingRejected => {
                    self.ws_state = WsConnectionState::Disconnected;
                    self.reject_pairing(cx);
                }
                WsEvent::State(s) => {
                    if let Some(tray) = &self.tray {
                        tray.set_daemon_online(s == WsConnectionState::Connected);
                    }
                    self.ws_state = s;
                    if s == WsConnectionState::Disconnected {
                        if self.remote.connected && !self.primary_was_lost {
                            self.connect_members(None, false);
                        }
                        self.primary_was_lost = true;
                    } else if s == WsConnectionState::Connected
                        && std::mem::take(&mut self.primary_was_lost)
                        && self.primary_environment.is_some()
                    {
                        self.refresh_primary();
                    }
                }
                WsEvent::Message(msg) => self.handle_ws_message(msg, cx),
            },
            UiSignal::RetryHistory(thread_id) => self.retry_history(thread_id),
            UiSignal::SavedHistory { thread_id, events } => self.show_saved_history(thread_id, events),
            UiSignal::HistoryLoaded { thread_id, requested_before, result } => {
                // A resync or thread deletion supersedes an outstanding older page.
                if self.loading_history.get(&thread_id) != Some(&requested_before) { return; }
                self.loading_history.remove(&thread_id);
                let page = match result {
                    Ok(page) => page,
                    Err(error) if requested_before.is_none() && crate::api::is_unreachable(&error) => {
                        self.retry_history_soon(thread_id);
                        return;
                    }
                    Err(error) => {
                        self.toast(format!("載入對話失敗：{error}"), true);
                        return;
                    }
                };
                let last_seq = page.events.iter().map(|e| e.seq).max().unwrap_or(0);
                self.blocks_cache.remove(&thread_id);
                self.history_before.insert(thread_id.clone(), page.before);
                if requested_before.is_some() {
                    if let Some(existing) = self.events_by_thread.get_mut(&thread_id) {
                        crate::timeline::prepend_history(Arc::make_mut(existing), page.events);
                    }
                    return;
                }
                self.offline.saved.remove(&thread_id);
                // The first message of a new conversation is already on screen.
                if !self.events_by_thread.contains_key(&thread_id) && self.first_message(Some(&thread_id)).is_none() {
                    self.history_arrived = Some((thread_id.clone(), Instant::now()));
                }
                let events = page.commands.into_iter().chain(page.events).collect();
                self.events_by_thread.insert(thread_id.clone(), Arc::new(replay_thread_events(events)));
                self.offline.changed.insert(thread_id.clone());
                self.save_offline(false);
                self.timeline_state.set_following(&thread_id, true);
                let env_id = self
                    .threads
                    .iter()
                    .find(|t| t.id == thread_id)
                    .map(|t| t.environment_id.clone());
                if let Some(tx) = env_id.as_deref().and_then(|eid| self.ws_tx_for_env(eid)) {
                    let _ = tx.send(WsCommand::SubscribeThread {
                        thread_id,
                        after_seq: last_seq,
                    });
                }
            }
            UiSignal::DiffLoaded { thread_id, files } => {
                self.drawer_state.diff_loading.remove(&thread_id);
                self.drawer_state.diff_files.insert(thread_id.clone(), files.clone());
                if self.active_thread_id.as_deref() == Some(&thread_id) {
                    self.diff_files = files;
                }
            }
            UiSignal::DiffFileLoaded {
                thread_id,
                path,
                diff,
            } => {
                self.drawer_state
                    .diff_file_loading
                    .remove(&(thread_id.clone(), path.clone()));
                self.drawer_state
                    .diff_contents
                    .insert((thread_id, path), diff);
            }
            UiSignal::DrawerFilesLoaded {
                thread_id,
                dir,
                entries,
            } => {
                self.drawer_state
                    .files_tree
                    .insert((thread_id, dir), entries);
            }
            UiSignal::HtmlShotLoaded { key, shot } => {
                // A closed file preview has already dropped its entry.
                if let Some(slot) = self.timeline_state.html_shots.get_mut(&key) {
                    *slot = shot;
                }
            }
            UiSignal::PdfPageLoaded { request_id, body } => {
                if let Some(ql) = self.quick_look.as_mut().filter(|ql| ql.request_id == request_id) {
                    ql.body = body;
                }
            }
            UiSignal::GalleryImageLoaded { key, state } => {
                self.timeline_state.gallery_images.insert(key, state);
            }
            UiSignal::EntryClicked { request_id, thread_id, event_id, file_ref, entry } => {
                // A later click or preview replaces this one.
                if self.next_quick_look_req_id == request_id.wrapping_add(1) {
                    self.open_clicked_entry(thread_id, event_id, file_ref, entry, cx);
                }
            }
            UiSignal::QuickLookLoaded {
                request_id,
                thread_id,
                env_id,
                anchor_path,
                subpath,
                parent_subpath,
                resolved_path,
                display_name,
                is_folder,
                body,
            } => {
                if let Some(ql) = &mut self.quick_look {
                    if ql.request_id == request_id
                        && ql.thread_id == thread_id
                        && ql.thread_env_id == env_id
                        && ql.anchor_path == anchor_path
                        && ql.subpath == subpath
                    {
                        let is_local = self
                            .local_environment
                            .as_ref()
                            .map(|e| !e.id.is_empty() && e.id == ql.thread_env_id)
                            .unwrap_or(false);
                        let ok = !matches!(body, QuickLookBody::Loading | QuickLookBody::Error(_));
                        ql.authorized = ok;
                        ql.parent_subpath = parent_subpath;
                        if ok {
                            ql.resolved_path = resolved_path;
                            if !display_name.is_empty() {
                                ql.display_name = display_name.clone();
                                if let Some(tab) = self
                                    .drawer_state
                                    .tabs
                                    .iter_mut()
                                    .find(|tab| tab.id == "preview")
                                {
                                    tab.title = display_name;
                                }
                            }
                            ql.is_folder = is_folder;
                            ql.capabilities = PreviewCapabilities::for_target(
                                &ql.thread_env_id,
                                self.local_environment.as_ref().map(|e| e.id.as_str()),
                                is_folder,
                            );
                            if let QuickLookBody::TextFile {
                                ref content,
                                target_line: Some(line),
                                ..
                            } = body
                            {
                                let total = content.lines().count();
                                let target = line as usize;
                                const MAX_WINDOW: usize = 1500;
                                let win_start = if total > MAX_WINDOW {
                                    target.saturating_sub(400).max(1)
                                } else {
                                    1
                                };
                                let rel_row = target.saturating_sub(win_start).saturating_sub(4);
                                let scroll_y = (rel_row as f32) * quick_look::SOURCE_LINE_HEIGHT;
                                self.ql_scroll.set_offset(point(px(0.0), px(-scroll_y)));
                            } else {
                                self.ql_scroll.set_offset(point(px(0.0), px(0.0)));
                            }
                        } else {
                            ql.resolved_path.clear();
                            ql.capabilities = PreviewCapabilities::disabled(is_local);
                        }
                        let html = match &body {
                            QuickLookBody::TextFile { content, .. }
                                if html_card::is_html_name(&ql.display_name) => Some(content.clone()),
                            _ => None,
                        };
                        ql.body = body;
                        if let Some(html) = html {
                            self.request_html_file(request_id, html);
                        }
                    }
                }
            }
            UiSignal::ThreadCreated(t) => {
                let id = t.id.clone();
                // A message that waits for the quota is no part of the conversation yet.
                self.first_message = self.first_message.take()
                    .filter(|(known, _)| known.is_none() && t.auto_resume.is_none())
                    .map(|(_, message)| (Some(id.clone()), message));
                self.upsert_thread(*t);
                // Replace the unsent new-chat pane (`None`) if open, else focused pane.
                if self.layout.index(&None).is_some() {
                    self.layout.select(&None, &Some(id.clone()));
                    self.focus_pane(Some(id), cx);
                    self.show_chat();
                } else {
                    self.select_thread(id, cx);
                }
            }
            UiSignal::ThreadsRefreshed(result) => {
                self.phone.refreshing = false;
                if let Err(error) = result {
                    self.toast(format!("更新對話失敗：{error}"), true);
                }
            }
            UiSignal::QueueAnswered { thread_id, action, result } => self.queue_answered(thread_id, action, result, cx),
            UiSignal::ResumeAnswered { thread_id, action, result } => self.resume_answered(thread_id, action, result),
            UiSignal::AnswerFailed(request_id, error) => {
                self.answering.remove(&request_id);
                self.toast(format!("回覆沒有送達：{error}"), true);
            }
            UiSignal::ThreadUpdated(t) => {
                self.upsert_thread(*t);
            }
            UiSignal::ThreadDeleted(tid) => {
                self.remove_thread_local(&tid, cx);
            }
            UiSignal::SendFailed(key, error) => {
                if let Some(message) = self.sending.remove(&key)
                    && let Some(input) = self.composer_input_existing((key != "new").then_some(&key))
                {
                    input.update(cx, |i, cx| i.set_text(message.restore(i.text()), cx));
                }
                self.toast(error, true);
            }
            UiSignal::RestoreDraft(thread_id, draft) => {
                let input = self.composer_input_for(Some(&thread_id), cx);
                let list = self.pending_attachments_by_key.entry(thread_id).or_default();
                let text = restore_draft(draft, input.read(cx).text(), list, &mut self.next_attachment_id);
                let names: Vec<_> = list.iter().map(|(id, file)| (*id, file.name.clone())).collect();
                input.update(cx, |i, cx| {
                    for (id, name) in names {
                        i.set_attachment_name(id, name);
                    }
                    i.set_text(text, cx);
                });
            }
            UiSignal::MessageSent {
                target_key,
                accepted,
                sent_attachment_ids,
            } => {
                // HTTP may finish before the live event arrives.
                if let Some(event) = accepted
                    && !self.events_by_thread.get(&target_key).is_some_and(|events| events.iter().rev().any(|e| e.id == event.id))
                {
                    self.handle_ws_message(WsServerMessage::ThreadEvent { event: *event }, cx);
                }
                let sent = self.sending.remove(&target_key);
                if target_key == "new" {
                    self.first_message = sent.map(|message| (None, message));
                }
                self.save_ui_state_soon(cx);
                // Only remove the exact attachments included in this send
                if !sent_attachment_ids.is_empty() {
                    if let Some(list) = self.pending_attachments_by_key.get_mut(&target_key) {
                        list.retain(|(id, _)| !sent_attachment_ids.contains(id));
                    }
                }
            }
            UiSignal::SearchResultsLoaded { seq, matches } => {
                if seq == self.search_seq {
                    self.search_loading = false;
                    self.search_matches = matches;
                }
            }
            UiSignal::MaintenanceStatsLoaded(stats) => {
                self.maintenance_stats = Some(stats);
            }
            UiSignal::InstanceUpdated(inst) => {
                if let Some(slot) = self.instances.iter_mut().find(|i| i.id == inst.id) {
                    *slot = *inst;
                } else {
                    self.instances.push(*inst);
                }
                self.toast("已儲存供應商設定", false);
            }
            UiSignal::PeerProcesses(id, processes) => {
                if self.peer_links.contains_key(&id) {
                    self.processes.retain(|row| row.environment_id != id);
                    self.processes.extend(processes.into_iter().filter(|row| row.environment_id == id));
                }
            }
            UiSignal::PeerUsage(id, usage) => {
                if self.peer_links.contains_key(&id) {
                    self.usage.retain(|row| row.environment_id != id);
                    self.usage.extend(usage.into_iter().filter(|row| row.environment_id == id));
                }
            }
            UiSignal::OpenThread(id) => {
                self.show_main_window(cx);
                if self.threads.iter().any(|t| t.id == id) {
                    self.active_modal = ActiveModal::None;
                    self.select_thread(id, cx);
                }
            }
            UiSignal::ModelsDiscovered(result) => {
                self.discovering_models = None;
                if let Err(error) = result {
                    self.toast(format!("讀取模型失敗：{error}"), true);
                }
            }
            UiSignal::ThemeRemoved(result) => {
                if let Err(error) = result {
                    self.toast(format!("移除主題失敗：{error}"), true);
                    self.fetch_custom_themes();
                }
            }
            UiSignal::TokenUsage(report) => {
                self.token_reports.insert(report.environment_id.clone(), report);
            }
            UiSignal::TokenUsageDone(error) => {
                self.modal_state.tokens_refreshing = false;
                match error.as_deref() {
                    // What a device answers when its tavcode is older than this page.
                    Some("Not found") => self.toast("有裝置的 tavcode 版本太舊，沒有算進 Token 統計", true),
                    Some(error) => self.toast(format!("讀取 Token 用量失敗：{error}"), true),
                    None => {}
                }
            }
            UiSignal::UsageRefreshFailed(error) => {
                self.modal_state.usage_refreshing = false;
                self.toast(format!("重新整理用量失敗：{error}"), true);
            }
            UiSignal::UsageRefreshed(u) => {
                self.replace_primary_usage(u);
                self.modal_state.usage_refreshing = false;
                self.toast("已更新剩餘額度", false);
            }
            UiSignal::PreviewProgress { request_id, percent } => {
                self.preview_progress = Some((request_id, percent));
            }
            UiSignal::RunningNotice { id, text } => {
                // Without a toast it was cancelled, and this was still on its way.
                if let Some(at) = self.running_toast(id) {
                    match text {
                        Some(text) => self.toasts[at].text = text,
                        None => {
                            self.toasts.remove(at);
                        }
                    }
                }
            }
            UiSignal::UploadProgress { target_key, id, percent } => {
                if let Some(input) = self.composer_input_existing((target_key != "new").then_some(&target_key)) {
                    input.update(cx, |i, cx| i.set_upload_percent(id, Some(percent), cx));
                }
            }
            UiSignal::AttachmentUploaded { target_key, id, result } => {
                if let Some(input) = self.composer_input_existing((target_key != "new").then_some(&target_key)) {
                    input.update(cx, |i, cx| i.set_upload_percent(id, None, cx));
                }
                if let Some((_, file)) = self.pending_attachments_by_key.get_mut(&target_key)
                    .and_then(|list| list.iter_mut().find(|(aid, _)| *aid == id))
                {
                    match result {
                        Ok((path, preview)) => {
                            file.path = Some(path);
                            file.data_url = preview;
                            self.save_ui_state_soon(cx);
                        }
                        Err(error) => {
                            self.remove_attachment(&target_key, id, cx);
                            self.toast(error, true);
                        }
                    }
                }
            }
            UiSignal::PairCodeGenerated(bundle) => {
                self.active_pair_bundle = Some(bundle);
                self.toast("已產生配對碼", false);
            }
            UiSignal::PeerLinked(peer) => {
                self.peer_url_input.update(cx, |i, cx| i.clear(cx));
                self.peer_code_input.update(cx, |i, cx| i.clear(cx));
                self.modal_state.peer_name_input.update(cx, |i, cx| i.clear(cx));
                self.toast("已成功配對遠端裝置", false);
                self.handle_peer_linked(*peer);
            }
            UiSignal::PeerRemoved(id) => {
                if id.starts_with("mobile_") {
                    self.remote.mobiles.retain(|member| member != &id);
                } else {
                    self.remove_saved_member(&id);
                    self.forget_peer(&id, cx);
                }
                self.toast("已移除裝置", false);
                self.sync_peer_connections();
            }
            UiSignal::PeerSnapshotLoaded { sync_gen, peer_id, active_url, snapshot, before } => {
                self.handle_peer_snapshot(sync_gen, peer_id, active_url, *snapshot, &before, cx);
            }
            UiSignal::PeerOffline { sync_gen, peer_id } => self.handle_peer_offline(sync_gen, &peer_id),
            UiSignal::LeftGroup(result) => {
                self.remote.busy = false;
                self.remote.confirm_forget = false;
                match result {
                    Ok(()) => {
                        self.remote.mobiles.clear();
                        self.active_pair_bundle = None;
                        self.toast("已離開群組", false);
                    }
                    Err(error) => self.toast(error, true),
                }
            }
            UiSignal::GroupMembers(generation, members) => {
                if generation == self.peer_sync_gen {
                    self.remote.mobiles = members.mobiles;
                    if self.remote.connected {
                        for id in members.revoked {
                            if self.paired_hosts.host(&id).is_some() {
                                self.remove_saved_member(&id);
                                self.forget_peer(&id, cx);
                            }
                        }
                    }
                }
            }
            UiSignal::GroupGrants(generation, grants) => {
                if self.remote.connected && generation == self.peer_sync_gen {
                    if let Err(error) = self.remember_members(&grants) {
                        self.toast(format!("無法儲存群組：{error}"), true);
                    }
                }
            }
            UiSignal::PeerSyncDone { sync_gen, origins } => self.handle_peer_sync_done(sync_gen, &origins),
            UiSignal::PeerConnection { peer_id, link_id, connected } => {
                self.handle_peer_connection(peer_id, link_id, connected);
            }
            UiSignal::PeerInstances(id, instances) => {
                if self.peer_links.contains_key(&id) {
                    self.peer_instances.insert(id, instances);
                    self.sync_draft_selection();
                }
            }
            UiSignal::PeerAutoResume(id, enabled) => {
                if self.peer_links.contains_key(&id) {
                    self.peer_auto_resume.insert(id, enabled);
                }
            }
            UiSignal::PrimaryRefreshed { socket_id, snapshot, before } => {
                if socket_id != self.remote.socket_id { return; }
                self.handle_primary_refreshed(*snapshot, &before, cx);
            }
            UiSignal::FolderBrowsed { seq, result } => self.handle_folder_browsed(seq, result, cx),
            UiSignal::RuntimeUpdated(info) => {
                if let Some(slot) = self.runtimes.iter_mut().find(|r| r.driver == info.driver) {
                    *slot = info;
                } else {
                    self.runtimes.push(info);
                }
                self.toast("已更新 ACP 執行環境設定", false);
            }
            UiSignal::ThemesLoaded(list) => {
                self.custom_themes = list;
                let tid = self.theme_id.clone();
                let dark = self.dark_mode;
                self.apply_theme(&tid, dark, cx);
            }
            UiSignal::UpdateChecked(st) => {
                self.update_state = st;
                self.update_download = None;
            }
            UiSignal::VoiceTranscribed { generation, target_key, text } => {
                if generation != self.voice_generation { return; }
                self.last_voice_wav = None;
                if !text.trim().is_empty() {
                    let target_opt = (target_key != "new").then_some(target_key.as_str());
                    let inp = self.composer_input_for(target_opt, cx);
                    let existing = inp.read(cx).text().to_string();
                    let next = if existing.is_empty() {
                        text
                    } else {
                        format!("{existing} {text}")
                    };
                    inp.update(cx, |i, cx| i.set_text(next, cx));
                }
                self.send_next_recording(cx);
            }
            UiSignal::VoiceFailed(generation, err) => {
                if generation != self.voice_generation { return; }
                self.voice_timer = None;
                if let Some(rec) = self.voice_recorder.take() {
                    match rec.finish() {
                        Ok(bytes) if bytes.len() > 44 => self.voice_queue.push_back(Arc::new(bytes)),
                        Ok(_) => (),
                        Err(e) => self.toast(e.to_string(), true),
                    }
                }
                self.voice_state = VoiceState::Failed(err.clone());
                self.toast(format!("語音轉錄失敗：{err}"), true);
            }
            UiSignal::ModalSignal(sig) => {
                modals::handle_modal_signal(self, sig, cx);
            }
            UiSignal::FileFetched { name, bytes, view } => self.hand_over_file(name, bytes, view, cx),
            UiSignal::Toast { text, is_error } => {
                self.toast(text, is_error);
            }
        }
    }

    fn replace_primary_usage(&mut self, usage: Vec<ProviderUsageSnapshot>) {
        if let Some(env) = &self.primary_environment {
            self.usage.retain(|row| row.environment_id != env.id);
            self.usage.extend(usage);
        } else {
            self.usage = usage;
        }
    }

    fn handle_ws_message(&mut self, msg: WsServerMessage, cx: &mut Context<Self>) {
        match msg {
            WsServerMessage::ThreadUpsert { thread, reply } => {
                self.notify_status(&thread, reply, cx);
                self.upsert_thread(thread);
            }
            WsServerMessage::ThreadDeleted { thread_id } => {
                self.threads.retain(|t| t.id != thread_id);
                self.events_by_thread.remove(&thread_id);
                self.history_before.remove(&thread_id);
                self.loading_history.remove(&thread_id);
                self.blocks_cache.remove(&thread_id);
                self.drawer_state.forget(&thread_id);
                self.composer_inputs.remove(&thread_id);
                self.unopened_drafts.remove(&thread_id);
                self.unopened_attachments.remove(&thread_id);
                self.save_ui_state_soon(cx);
                self.pending_attachments_by_key.remove(&thread_id);
                let focus = self.active_thread_id.clone();
                let next = self.layout.retain(&focus, |p| p.as_deref() != Some(thread_id.as_str()));
                self.active_thread_id = next;
                if self.floating_card.as_deref() == Some(thread_id.as_str()) {
                    self.floating_card = None;
                }
            }
            WsServerMessage::ThreadEvent { event } => {
                let mut started = Instant::now();
                if event.kind == "user_message" {
                    if self.events_by_thread.get(&event.thread_id).is_some_and(|events| {
                        events.iter().rev().take(64).any(|old| old.id == event.id)
                    }) {
                        return;
                    }
                    if let Some(message) = self.sending.get_mut(&event.thread_id)
                        && message.content() == crate::timeline::event_text_ref(&event)
                        && !event.payload.contains_key("source")
                    {
                        message.echoed = true;
                        started = message.started;
                    } else if let Some(message) = self.sending.get("new").or(self.first_message.as_ref().map(|(_, message)| message))
                        && message.content() == crate::timeline::event_text_ref(&event)
                    {
                        // It has already come in on the new chat page.
                        started = message.started;
                    }
                }
                if !cx.reduce_motion() {
                    self.timeline_state.note_message(&event, started);
                }
                if event.kind == "form_request" {
                    let id = event.payload.get("requestId").and_then(|v| v.as_str()).unwrap_or(&event.id);
                    self.notify_question(&event.thread_id, id, cx);
                }
                if event.kind == "form_resolved" {
                    if let Some(id) = event.payload.get("requestId").and_then(|v| v.as_str()) {
                        self.timeline_state.forms.forget(id);
                    }
                }
                self.blocks_cache.remove(&event.thread_id);
                self.offline.changed.insert(event.thread_id.clone());
                let entry = self.events_by_thread.entry(event.thread_id.clone()).or_default();
                merge_thread_event(Arc::make_mut(entry), event);
            }
            WsServerMessage::FormRequested { thread_id, request_id } => {
                self.notify_question(&thread_id, &request_id, cx);
            }
            WsServerMessage::ThreadResync { thread_id } => {
                self.fetch_thread_history(thread_id);
            }
            WsServerMessage::InstancesUpdated { instances } => {
                self.instances = instances;
                self.sync_draft_selection();
            }
            WsServerMessage::RuntimesUpdated { runtimes } => self.runtimes = runtimes,
            WsServerMessage::UsageUpdated { usage } => self.replace_primary_usage(usage),
            WsServerMessage::ProcessesUpdated { processes } => {
                if let Some(env) = &self.primary_environment {
                    self.processes.retain(|row| row.environment_id != env.id);
                    self.processes.extend(processes);
                } else {
                    self.processes = processes;
                }
            }
            WsServerMessage::PeersUpdated { peers } => {
                self.handle_peers_updated(peers, cx);
            }
            WsServerMessage::SettingsUpdated { settings } => {
                if settings.agent_idle_shutdown_minutes != self.settings.agent_idle_shutdown_minutes {
                    let minutes = settings.agent_idle_shutdown_minutes.to_string();
                    self.modal_state.idle_minutes_input.update(cx, |i, cx| i.set_text(minutes, cx));
                }
                let look = |s: &AppSettings| (s.appearance.clone(), s.active_theme_id.clone());
                let changed = look(&self.settings) != look(&settings);
                self.settings = settings;
                if changed {
                    self.apply_saved_theme(cx);
                }
            }
            WsServerMessage::Hello { .. } | WsServerMessage::Pong => {}
        }
    }

    pub(super) fn upsert_thread(&mut self, mut thread: Thread) {
        // Live updates carry the folder name. A repository goes by its own name everywhere.
        let project = self.projects.iter()
            .find(|p| p.environment_id == thread.environment_id && Some(&p.id) == thread.project_id.as_ref());
        if let Some(project) = project.filter(|p| p.repo_key.is_some()) {
            thread.project_name = Some(project.name.clone());
        }
        if let Some(slot) = self.threads.iter_mut().find(|t| t.id == thread.id) {
            // A slow answer to an earlier request must not undo a newer update.
            if slot.updated_at <= thread.updated_at {
                if slot.title != thread.title {
                    self.title_changes.insert(thread.id.clone(), Instant::now());
                }
                *slot = thread;
            }
        } else {
            self.threads.insert(0, thread);
        }
    }
}

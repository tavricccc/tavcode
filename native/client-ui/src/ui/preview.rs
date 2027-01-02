use super::*;

#[derive(Debug, Clone)]
pub enum QuickLookBody {
    Loading,
    Folder {
        dir: String,
        entries: Vec<ThreadEntryItem>,
    },
    TextFile {
        content: String,
        truncated: bool,
        target_line: Option<u32>,
        end_line: Option<u32>,
    },
    Image {
        mime_type: String,
        bytes_len: usize,
        raw_bytes: Arc<Vec<u8>>,
        gpui_image: Option<Arc<gpui::Image>>,
        dimensions: Option<(u32, u32)>,
    },
    /// A page of a PDF, shown as an image.
    Pdf {
        bytes: Arc<Vec<u8>>,
        page: u32,
        pages: u32,
        image: Arc<gpui::Image>,
        dimensions: Option<(u32, u32)>,
    },
    Document(Arc<Vec<crate::document::Section>>),
    Audio(Arc<dyn crate::platform::MediaPlayer>),
    Video(Arc<crate::video::Video>),
    Unsupported {
        reason: String,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub struct QuickLookState {
    pub request_id: u64,
    pub thread_id: String,
    pub thread_env_id: String,
    pub thread_cwd: String,
    pub event_id: Option<String>,
    /// Original root path referenced in the message or drawer.
    pub anchor_path: String,
    /// Relative drill-down subpath inside `anchor_path` (`""` at root).
    pub subpath: String,
    pub parent_subpath: Option<String>,
    /// Server-resolved canonical path (populated ONLY after the current inspect succeeds).
    pub resolved_path: String,
    pub display_name: String,
    pub is_folder: bool,
    /// True ONLY when the current inspect/authorization succeeded (never during Loading/Error).
    pub authorized: bool,
    pub capabilities: PreviewCapabilities,
    pub body: QuickLookBody,
}

/// What the owning device says about a clicked path.
#[derive(Debug, Clone)]
pub struct ClickedEntry {
    pub(super) path: String,
    pub(super) is_folder: bool,
    previewable: bool,
}

impl TavcodeApp {
    /// Handles a click on a file or folder of the conversation. The path text alone cannot tell a
    /// folder from a file, so the owning device is asked before anything opens.
    pub(crate) fn open_quick_look(
        &mut self,
        file_ref: ParsedFileRef,
        event_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.active_thread().cloned() else {
            return;
        };
        if file_ref.kind == RefKind::Image {
            self.show_quick_look(thread.id, file_ref, event_id, cx);
            return;
        }
        let is_local = self.is_local_env(&thread.environment_id);
        let base = self.base_url_for_env(&thread.environment_id);
        let request_id = self.next_quick_look_req_id;
        self.next_quick_look_req_id = request_id.wrapping_add(1);
        let (api, ui_tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            let entry = match base {
                Ok(base) => api
                    .inspect_entry(&thread.id, event_id.as_deref(), &file_ref.path, None, base.as_deref())
                    .await
                    .map_err(|e| format!("無法開啟：{e}")),
                Err(err) => Err(err),
            };
            let entry = entry.map(|entry| ClickedEntry {
                is_folder: entry.kind == "directory",
                previewable: entry.is_image.unwrap_or(false)
                    || !(is_unpreviewable_name(&entry.name)
                        || (is_local && is_unknown_binary(&entry.path))),
                path: entry.path,
            });
            let _ = ui_tx.send(UiSignal::EntryClicked {
                request_id,
                thread_id: thread.id,
                event_id,
                file_ref,
                entry,
            });
        });
    }

    pub(super) fn open_clicked_entry(
        &mut self,
        thread_id: String,
        event_id: Option<String>,
        file_ref: ParsedFileRef,
        entry: Result<ClickedEntry, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(env_id) = self.active_thread().filter(|t| t.id == thread_id).map(|t| t.environment_id.clone())
        else {
            return;
        };
        let is_local = self.is_local_env(&env_id);
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) if !is_local && file_ref.kind == RefKind::Folder => return,
            Err(err) => return self.toast(err, true),
        };
        let previewable = entry.previewable && self.modal_state.file_preview;
        let opened = match ClickAction::for_entry(entry.is_folder, previewable, is_local) {
            ClickAction::Preview => {
                self.show_quick_look(thread_id, file_ref, event_id, cx);
                Ok(())
            }
            ClickAction::OpenFolder => platform().open_folder(&entry.path).map_err(|e| e.to_string()),
            ClickAction::Reveal => platform().reveal_file(&entry.path).map_err(|e| e.to_string()),
            ClickAction::Download => self
                .base_url_for_env(&env_id)
                .map(|base| self.download_file(thread_id, event_id, file_ref.path, None, file_ref.name, base, false)),
            ClickAction::Nothing => Ok(()),
        };
        if let Err(err) = opened {
            self.toast(err, true);
        }
    }

    /// Opens the preview tab of the drawer.
    fn show_quick_look(
        &mut self,
        thread_id: String,
        file_ref: ParsedFileRef,
        event_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.show_drawer_for_preview();
        self.drawer_state.reset_quick_look_view(true);
        self.drawer_state.ql_source_mode = file_ref.line.is_some();
        self.drawer_state.ensure_tab(drawer::DrawerTab {
            id: drawer::PREVIEW_TAB.to_string(),
            kind: drawer::DrawerTabKind::Preview {
                gallery: vec![drawer::PreviewTarget {
                    thread_id: thread_id.clone(),
                    event_id: event_id.clone(),
                    path: file_ref.path.clone(),
                    name: file_ref.name.clone(),
                    data_url: None,
                    line: file_ref.line,
                    end_line: file_ref.end_line,
                }],
                index: 0,
            },
            title: file_ref.name.clone(),
        });
        self.open_quick_look_in_drawer_for_thread(Some(thread_id), file_ref, event_id, cx);
    }

    pub(crate) fn open_quick_look_data_url(
        &mut self,
        thread_id: String,
        path: String,
        name: String,
        data_url: String,
        cx: &mut Context<Self>,
    ) {
        let thread = self
            .threads
            .iter()
            .find(|t| t.id == thread_id)
            .cloned()
            .or_else(|| self.active_thread().cloned());
        let env_id = thread
            .as_ref()
            .map(|t| t.environment_id.clone())
            .unwrap_or_default();
        let cwd = thread
            .as_ref()
            .map(|t| t.worktree_path.clone().unwrap_or_else(|| t.cwd.clone()))
            .unwrap_or_default();
        let is_local = self
            .local_environment
            .as_ref()
            .map(|e| !e.id.is_empty() && e.id == env_id)
            .unwrap_or(false);
        let req_id = self.next_quick_look_req_id;
        self.next_quick_look_req_id = self.next_quick_look_req_id.wrapping_add(1);
        let (gpui_image, dimensions) = messages::decode_data_url_image_with_dims(&data_url);
        let mime = data_url
            .strip_prefix("data:")
            .and_then(|s| s.split(';').next())
            .unwrap_or("image/png")
            .to_string();
        self.quick_look = Some(QuickLookState {
            request_id: req_id,
            thread_id,
            thread_env_id: env_id,
            thread_cwd: cwd,
            event_id: None,
            anchor_path: data_url,
            subpath: String::new(),
            parent_subpath: None,
            resolved_path: path,
            display_name: name,
            is_folder: false,
            authorized: true,
            capabilities: PreviewCapabilities::disabled(is_local),
            body: QuickLookBody::Image {
                mime_type: mime,
                bytes_len: 0,
                raw_bytes: Arc::new(Vec::new()),
                gpui_image,
                dimensions,
            },
        });
        cx.notify();
    }

    pub(crate) fn open_quick_look_in_drawer_for_thread(
        &mut self,
        target_thread_id: Option<String>,
        file_ref: ParsedFileRef,
        event_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let thread = target_thread_id
            .as_deref()
            .and_then(|tid| self.threads.iter().find(|t| t.id == tid).cloned())
            .or_else(|| self.active_thread().cloned());
        let Some(thread) = thread else {
            return;
        };
        let is_folder = file_ref.kind == RefKind::Folder;
        let is_local = self
            .local_environment
            .as_ref()
            .map(|e| !e.id.is_empty() && e.id == thread.environment_id)
            .unwrap_or(false);
        let cwd = thread
            .worktree_path
            .clone()
            .unwrap_or_else(|| thread.cwd.clone());
        let req_id = self.next_quick_look_req_id;
        self.next_quick_look_req_id = self.next_quick_look_req_id.wrapping_add(1);
        self.quick_look = Some(QuickLookState {
            request_id: req_id,
            thread_id: thread.id.clone(),
            thread_env_id: thread.environment_id.clone(),
            thread_cwd: cwd,
            event_id: event_id.clone(),
            anchor_path: file_ref.path.clone(),
            subpath: String::new(),
            parent_subpath: None,
            // Never populate resolved_path or enable actions until the current inspect succeeds.
            resolved_path: String::new(),
            display_name: file_ref.name.clone(),
            is_folder,
            authorized: false,
            capabilities: PreviewCapabilities::disabled(is_local),
            body: QuickLookBody::Loading,
        });
        self.load_quick_look_target(
            req_id,
            thread.id,
            thread.environment_id,
            event_id,
            file_ref.path,
            String::new(),
            file_ref.line,
            file_ref.end_line,
        );
        cx.notify();
    }

    pub(crate) fn navigate_quick_look_subpath(&mut self, next_subpath: String, next_name: String, is_folder: bool, cx: &mut Context<Self>) {
        let req_id = self.next_quick_look_req_id;
        self.next_quick_look_req_id = self.next_quick_look_req_id.wrapping_add(1);
        let is_local = self
            .quick_look
            .as_ref()
            .and_then(|ql| {
                self.local_environment
                    .as_ref()
                    .map(|e| !e.id.is_empty() && e.id == ql.thread_env_id)
            })
            .unwrap_or(false);
        let Some(ql) = &mut self.quick_look else {
            return;
        };
        ql.request_id = req_id;
        ql.subpath = next_subpath.clone();
        ql.display_name = next_name;
        ql.is_folder = is_folder;
        ql.authorized = false;
        ql.resolved_path.clear();
        ql.capabilities = PreviewCapabilities::disabled(is_local);
        ql.body = QuickLookBody::Loading;
        let tid = ql.thread_id.clone();
        let env_id = ql.thread_env_id.clone();
        let eid = ql.event_id.clone();
        let anchor = ql.anchor_path.clone();
        self.load_quick_look_target(req_id, tid, env_id, eid, anchor, next_subpath, None, None);
        cx.notify();
    }

    pub(crate) fn quick_look_go_back(&mut self, cx: &mut Context<Self>) {
        let req_id = self.next_quick_look_req_id;
        self.next_quick_look_req_id = self.next_quick_look_req_id.wrapping_add(1);
        let is_local = self
            .quick_look
            .as_ref()
            .and_then(|ql| {
                self.local_environment
                    .as_ref()
                    .map(|e| !e.id.is_empty() && e.id == ql.thread_env_id)
            })
            .unwrap_or(false);
        let Some(ql) = &mut self.quick_look else {
            return;
        };
        let Some(parent_sub) = ql.parent_subpath.clone() else {
            return;
        };
        ql.request_id = req_id;
        ql.subpath = parent_sub.clone();
        ql.is_folder = true;
        ql.authorized = false;
        ql.resolved_path.clear();
        ql.capabilities = PreviewCapabilities::disabled(is_local);
        ql.body = QuickLookBody::Loading;
        let tid = ql.thread_id.clone();
        let env_id = ql.thread_env_id.clone();
        let eid = ql.event_id.clone();
        let anchor = ql.anchor_path.clone();
        self.load_quick_look_target(req_id, tid, env_id, eid, anchor, parent_sub, None, None);
        cx.notify();
    }

    fn load_quick_look_target(
        &self,
        request_id: u64,
        thread_id: String,
        env_id: String,
        event_id: Option<String>,
        anchor_path: String,
        subpath: String,
        line: Option<u32>,
        end_line: Option<u32>,
    ) {
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base_res = self.base_url_for_env(&env_id);

        self.rt.spawn(async move {
            let on_progress = |percent| {
                let _ = ui_tx.send(UiSignal::PreviewProgress { request_id, percent });
            };
            let send_ql = |is_folder: bool,
                           parent_subpath: Option<String>,
                           resolved_path: String,
                           display_name: String,
                           body: QuickLookBody| {
                let _ = ui_tx.send(UiSignal::QuickLookLoaded {
                    request_id,
                    thread_id: thread_id.clone(),
                    env_id: env_id.clone(),
                    anchor_path: anchor_path.clone(),
                    subpath: subpath.clone(),
                    parent_subpath,
                    resolved_path,
                    display_name,
                    is_folder,
                    body,
                });
            };

            let base = match base_res {
                Ok(b) => b,
                Err(err) => {
                    send_ql(false, None, String::new(), String::new(), QuickLookBody::Error(err));
                    return;
                }
            };

            let sub_opt = if subpath.is_empty() {
                None
            } else {
                Some(subpath.as_str())
            };

            // Primary path: use `/api/threads/:id/messages/:eventId/entry` or `/api/threads/:id/entry`
            // (supports external-to-workspace folders, safe subpath drill-down, extensionless files, and symlink containment).
            match api
                .inspect_entry(&thread_id, event_id.as_deref(), &anchor_path, sub_opt, base.as_deref())
                .await
            {
                Ok(entry) => {
                    if entry.kind == "directory" {
                        let items = entry.entries.unwrap_or_default();
                        send_ql(
                            true,
                            entry.parent_subpath,
                            entry.path.clone(),
                            entry.name,
                            QuickLookBody::Folder {
                                dir: entry.path,
                                entries: items,
                            },
                        );
                        return;
                    }

                    // File entry
                    if entry.is_image.unwrap_or(false) {
                        match api
                            .get_file_bytes(&thread_id, event_id.as_deref(), &anchor_path, sub_opt, base.as_deref(), &on_progress)
                            .await
                        {
                            Ok((bytes, mime_type)) => {
                                let (gpui_image, dimensions) =
                                    decode_gpui_image(&bytes, &mime_type);
                                let len = bytes.len();
                                send_ql(
                                    false,
                                    entry.parent_subpath,
                                    entry.path,
                                    entry.name,
                                    QuickLookBody::Image {
                                        mime_type,
                                        bytes_len: len,
                                        raw_bytes: Arc::new(bytes),
                                        gpui_image,
                                        dimensions,
                                    },
                                );
                            }
                            Err(e) => {
                                send_ql(
                                    false,
                                    entry.parent_subpath,
                                    entry.path,
                                    entry.name,
                                    QuickLookBody::Error(format!("無法載入圖片：{e}")),
                                );
                            }
                        }
                        return;
                    }

                    let ext = entry.name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
                    // Not worth fetching what this platform cannot show.
                    if !can_show(&ext) {
                        let body = QuickLookBody::Unsupported { reason: entry.name.clone() };
                        send_ql(false, entry.parent_subpath, entry.path, entry.name, body);
                        return;
                    }
                    if let Some(mime) = crate::media::video_mime_for(&ext) {
                        // A video on this computer plays from the disk. One elsewhere is fetched first.
                        let file = if base.is_none() {
                            Ok(VideoFile::Local(entry.path.clone()))
                        } else if entry.size.is_some_and(|size| size > crate::video::MAX_REMOTE_BYTES) {
                            Err("檔案超過預覽上限，請下載原檔".to_string())
                        } else {
                            api.get_file_bytes(&thread_id, event_id.as_deref(), &anchor_path, sub_opt, base.as_deref(), &on_progress)
                                .await
                                .map(|(bytes, _)| VideoFile::Bytes(bytes))
                                .map_err(|e| format!("無法讀取檔案：{e}"))
                        };
                        let opened = match file {
                            Ok(file) => tokio::task::spawn_blocking(move || platform().open_video(file, mime))
                                .await
                                .unwrap_or_else(|e| Err(e.to_string())),
                            Err(reason) => Err(reason),
                        };
                        let body = match opened {
                            Ok(player) => QuickLookBody::Video(Arc::new(crate::video::Video::new(player))),
                            Err(reason) => QuickLookBody::Unsupported { reason },
                        };
                        send_ql(false, entry.parent_subpath, entry.path, entry.name, body);
                        return;
                    }

                    // Non-image file: read raw bytes via message-verified endpoint (supports external-to-workspace!)
                    match api
                        .get_file_bytes(&thread_id, event_id.as_deref(), &anchor_path, sub_opt, base.as_deref(), &on_progress)
                        .await
                    {
                        Ok((bytes, _)) if is_rich_file(&ext) => {
                            let body = tokio::task::spawn_blocking(move || rich_preview(bytes, &ext))
                                .await
                                .unwrap_or_else(|e| QuickLookBody::Unsupported { reason: e.to_string() });
                            send_ql(false, entry.parent_subpath, entry.path, entry.name, body);
                        }
                        Ok((bytes, _mime)) => {
                            let is_binary = bytes.iter().take(4096).any(|&b| b == 0);
                            if is_binary {
                                send_ql(
                                    false,
                                    entry.parent_subpath,
                                    entry.path,
                                    entry.name,
                                    QuickLookBody::Unsupported {
                                        reason: "這種檔案無法預覽。".to_string(),
                                    },
                                );
                            } else {
                                let max_bytes = 512 * 1024;
                                let truncated = bytes.len() > max_bytes;
                                let slice = if truncated { &bytes[..max_bytes] } else { &bytes[..] };
                                let content = String::from_utf8_lossy(slice).to_string();
                                send_ql(
                                    false,
                                    entry.parent_subpath,
                                    entry.path,
                                    entry.name,
                                    QuickLookBody::TextFile {
                                        content,
                                        truncated,
                                        target_line: line,
                                        end_line,
                                    },
                                );
                            }
                        }
                        Err(e) => {
                            send_ql(
                                false,
                                entry.parent_subpath,
                                entry.path,
                                entry.name,
                                QuickLookBody::Error(format!("無法讀取檔案：{e}")),
                            );
                        }
                    }
                }
                Err(entry_err) => {
                    // Never bypass `/entry` permission/containment errors via looser `/file` or `/files` endpoints.
                    send_ql(
                        false,
                        None,
                        String::new(),
                        String::new(),
                        QuickLookBody::Error(format!("無法開啟預覽：{entry_err}")),
                    );
                }
            }
        });
    }

    pub(crate) fn turn_pdf_page(&mut self, step: i32) {
        let Some(QuickLookState { request_id, body: QuickLookBody::Pdf { bytes, page, pages, .. }, .. }) =
            &self.quick_look
        else {
            return;
        };
        let next = page.saturating_add_signed(step).min(pages.saturating_sub(1));
        if next == *page {
            return;
        }
        let (request_id, bytes, ui_tx) = (*request_id, bytes.clone(), self.ui_tx.clone());
        self.rt.spawn_blocking(move || {
            let body = pdf_body(bytes, next);
            let _ = ui_tx.send(UiSignal::PdfPageLoaded { request_id, body });
        });
    }

    pub(crate) fn quick_look_local_open(&mut self) {
        let Some(ql) = &self.quick_look else { return };
        if !ql.authorized
            || ql.resolved_path.is_empty()
            || matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_))
        {
            self.toast("預覽尚未通過授權驗證，無法開啟本機檔案", true);
            return;
        }
        if !ql.capabilities.is_local_device || !ql.capabilities.can_open_in_os {
            self.toast("遠端裝置檔案不可直接由本機程式開啟", true);
            return;
        }
        let target = if std::path::Path::new(&ql.resolved_path).is_absolute() {
            ql.resolved_path.clone()
        } else if let Some(resolved) = resolve_within_workspace(&ql.thread_cwd, &ql.resolved_path) {
            resolved.to_string_lossy().to_string()
        } else {
            self.toast("路徑超出安全範圍", true);
            return;
        };
        if let Err(e) = platform().open_file(&target) {
            self.toast(e.to_string(), true);
        }
    }

    pub(crate) fn quick_look_local_reveal(&mut self) {
        let Some(ql) = &self.quick_look else { return };
        if !ql.authorized
            || ql.resolved_path.is_empty()
            || matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_))
        {
            self.toast("預覽尚未通過授權驗證，無法於檔案總管顯示", true);
            return;
        }
        if !ql.capabilities.is_local_device || !ql.capabilities.can_reveal_in_explorer {
            self.toast("遠端裝置檔案不可於本機檔案總管顯示", true);
            return;
        }
        let target = if std::path::Path::new(&ql.resolved_path).is_absolute() {
            ql.resolved_path.clone()
        } else if let Some(resolved) = resolve_within_workspace(&ql.thread_cwd, &ql.resolved_path) {
            resolved.to_string_lossy().to_string()
        } else {
            self.toast("路徑超出安全範圍", true);
            return;
        };
        if let Err(e) = platform().reveal_file(&target) {
            self.toast(e.to_string(), true);
        }
    }

    pub(crate) fn quick_look_local_open_folder(&mut self) {
        let Some(ql) = &self.quick_look else { return };
        if !ql.authorized
            || ql.resolved_path.is_empty()
            || matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_))
        {
            self.toast("預覽尚未通過授權驗證，無法於檔案總管開啟", true);
            return;
        }
        if !ql.capabilities.is_local_device || !ql.capabilities.can_open_folder_in_explorer {
            self.toast("遠端裝置資料夾不可於本機檔案總管開啟", true);
            return;
        }
        let target = if std::path::Path::new(&ql.resolved_path).is_absolute() {
            ql.resolved_path.clone()
        } else if let Some(resolved) = resolve_within_workspace(&ql.thread_cwd, &ql.resolved_path) {
            resolved.to_string_lossy().to_string()
        } else {
            self.toast("路徑超出安全範圍", true);
            return;
        };
        if let Err(e) = platform().open_folder(&target) {
            self.toast(e.to_string(), true);
        }
    }

    pub(crate) fn quick_look_remote_download(&mut self) {
        self.fetch_quick_look(false);
    }

    /// Opens the file in the system's own viewer.
    pub(crate) fn quick_look_view(&mut self) {
        self.fetch_quick_look(true);
    }

    fn fetch_quick_look(&mut self, view: bool) {
        let Some(ql) = &self.quick_look else { return };
        if !ql.authorized
            || ql.resolved_path.is_empty()
            || matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_))
        {
            self.toast("預覽尚未通過授權驗證，無法下載", true);
            return;
        }
        if ql.capabilities.is_local_device || !ql.capabilities.can_download {
            return;
        }
        let tid = ql.thread_id.clone();
        let eid = ql.event_id.clone();
        let anchor = ql.anchor_path.clone();
        let sub = if ql.subpath.is_empty() {
            None
        } else {
            Some(ql.subpath.clone())
        };
        let name = ql.display_name.clone();
        let base = match self.base_url_for_env(&ql.thread_env_id) {
            Ok(b) => b,
            Err(err) => {
                self.toast(err, true);
                return;
            }
        };
        self.download_file(tid, eid, anchor, sub, name, base, view);
    }

    pub(crate) fn toggle_ql_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawer_state.ql_find_open {
            self.drawer_state.ql_find_open = false;
            self.drawer_state.ql_find_query.clear();
            self.drawer_state.ql_find_match_idx = 0;
        } else {
            self.drawer_state.ql_find_open = true;
            // Switch to source view when searching Markdown/CSV so exact line matches are visible
            self.drawer_state.ql_source_mode = true;
            self.drawer_state.ql_find_query.clear();
            self.drawer_state.ql_find_match_idx = 0;
            self.ql_find_input.update(cx, |i, cx| i.clear(cx));
            let handle = self.ql_find_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    pub(crate) fn ql_find_matches(&self) -> Vec<usize> {
        let q = self.drawer_state.ql_find_query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let Some(ql) = &self.quick_look else {
            return Vec::new();
        };
        let QuickLookBody::TextFile { content, .. } = &ql.body else {
            return Vec::new();
        };
        content
            .lines()
            .enumerate()
            .filter_map(|(i, line)| line.to_lowercase().contains(&q).then_some(i + 1))
            .collect()
    }

    pub(crate) fn scroll_ql_to_active_match(&self) {
        let matches = self.ql_find_matches();
        if matches.is_empty() {
            return;
        }
        let line = matches[self.drawer_state.ql_find_match_idx % matches.len()];
        let row = line.saturating_sub(5);
        self.ql_scroll
            .set_offset(point(px(0.0), px(-(row as f32) * quick_look::SOURCE_LINE_HEIGHT)));
    }

    pub(crate) fn step_ql_find_match(&mut self, delta: isize) {
        let matches = self.ql_find_matches();
        if matches.is_empty() {
            return;
        }
        let len = matches.len() as isize;
        self.drawer_state.ql_find_match_idx =
            (self.drawer_state.ql_find_match_idx as isize + delta).rem_euclid(len) as usize;
        self.scroll_ql_to_active_match();
    }

    pub(crate) fn ql_zoom_by(&mut self, factor: f32) {
        let next = (self.drawer_state.effective_ql_zoom() * factor).clamp(0.25, 6.0);
        self.drawer_state.ql_zoom = next;
        self.drawer_state.ql_zoomed = (next - 1.0).abs() > 0.02;
        if next <= 1.01 {
            self.drawer_state.ql_pan_x = 0.0;
            self.drawer_state.ql_pan_y = 0.0;
        }
    }

    /// A finger moves the picture from where it is shown; a wheel or trackpad zooms it.
    pub(crate) fn ql_scroll_image(&mut self, event: &gpui::ScrollEvent, pan_x: f32, pan_y: f32) {
        let delta = event.delta.pixel_delta(px(24.0));
        if event.source == gpui::ScrollSource::Touch {
            self.drawer_state.ql_pan_x = pan_x + f32::from(delta.x);
            self.drawer_state.ql_pan_y = pan_y + f32::from(delta.y);
        } else if delta.y > px(0.0) {
            self.ql_zoom_by(1.15);
        } else if delta.y < px(0.0) {
            self.ql_zoom_by(1.0 / 1.15);
        }
    }

    pub(crate) fn ql_reset_zoom(&mut self) {
        self.drawer_state.ql_panning = false;
        self.drawer_state.ql_pan_anchor = None;
        self.drawer_state.ql_zoom = 1.0;
        self.drawer_state.ql_zoomed = false;
        self.drawer_state.ql_pan_x = 0.0;
        self.drawer_state.ql_pan_y = 0.0;
    }

    pub(crate) fn ql_selected_text(&self) -> Option<String> {
        let (a, b) = self.drawer_state.ql_selected_lines?;
        let ql = self.quick_look.as_ref()?;
        let QuickLookBody::TextFile { content, .. } = &ql.body else {
            return None;
        };
        let lo = a.min(b).max(1);
        let hi = a.max(b);
        let picked: Vec<&str> = content
            .lines()
            .enumerate()
            .filter_map(|(i, l)| {
                let ln = i + 1;
                (ln >= lo && ln <= hi).then_some(l)
            })
            .collect();
        (!picked.is_empty()).then(|| picked.join("\n"))
    }
}

/// Whether a file of this computer is binary and of no type the preview reads.
fn is_unknown_binary(path: &str) -> bool {
    use std::io::Read;
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if is_rich_file(&ext) || crate::media::video_mime_for(&ext).is_some() {
        return false;
    }
    let mut head = Vec::new();
    std::fs::File::open(path).is_ok_and(|file| file.take(4096).read_to_end(&mut head).is_ok()) && head.contains(&0)
}

fn is_rich_file(ext: &str) -> bool {
    ext == "pdf" || crate::document::is_supported(ext) || crate::media::mime_for(ext).is_some()
}

/// Whether the platform has what a preview of this file type needs.
fn can_show(ext: &str) -> bool {
    let needs = if ext == "pdf" {
        Feature::PdfPreview
    } else if crate::media::mime_for(ext).is_some() {
        Feature::AudioPreview
    } else if crate::media::video_mime_for(ext).is_some() {
        Feature::VideoPreview
    } else {
        return true;
    };
    supports(needs)
}

/// Reads a PDF, office or audio file. A file that cannot be shown can still be opened elsewhere.
fn rich_preview(bytes: Vec<u8>, ext: &str) -> QuickLookBody {
    if ext == "pdf" {
        return pdf_body(Arc::new(bytes), 0);
    }
    let body = match crate::media::mime_for(ext) {
        Some(mime) => platform().open_audio(&bytes, mime).map(|p| QuickLookBody::Audio(p.into())),
        None => crate::document::sections(&bytes, ext).map(|s| QuickLookBody::Document(Arc::new(s))),
    };
    body.unwrap_or_else(|reason| QuickLookBody::Unsupported { reason })
}

fn pdf_body(bytes: Arc<Vec<u8>>, page: u32) -> QuickLookBody {
    match platform().pdf_page(&bytes, page) {
        Err(reason) => QuickLookBody::Unsupported { reason },
        Ok((png, pages)) => match decode_gpui_image(&png, "image/png") {
            (Some(image), dimensions) => QuickLookBody::Pdf { bytes, page, pages, image, dimensions },
            _ => QuickLookBody::Unsupported { reason: "無法解碼這一頁".into() },
        },
    }
}

/// Decode raw image bytes (PNG, JPEG, GIF, WebP, BMP, ICO, or SVG) into a GPUI `Image`
/// suitable for direct GPU rendering via `gpui::img(...)`, along with pixel dimensions when available.
pub fn decode_gpui_image(
    bytes: &[u8],
    mime_type: &str,
) -> (Option<Arc<gpui::Image>>, Option<(u32, u32)>) {
    if bytes.is_empty() {
        return (None, None);
    }
    let mime_lower = mime_type.to_ascii_lowercase();
    let trimmed = bytes
        .iter()
        .skip_while(|b| b.is_ascii_whitespace())
        .take(64)
        .copied()
        .collect::<Vec<u8>>();
    let looks_svg = mime_lower.contains("svg")
        || trimmed.starts_with(b"<svg")
        || trimmed.starts_with(b"<?xml");
    if looks_svg {
        return (
            Some(Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Svg,
                bytes.to_vec(),
            ))),
            None,
        );
    }

    let dimensions = match image::load_from_memory(bytes) {
        Ok(img) => Some((img.width(), img.height())),
        Err(_) => {
            // Corrupt or undecodable raster image: return None so Quick Look shows an explicit error
            return (None, None);
        }
    };

    let gpui_fmt = match image::guess_format(bytes).ok() {
        Some(image::ImageFormat::Png) => Some(gpui::ImageFormat::Png),
        Some(image::ImageFormat::Jpeg) => Some(gpui::ImageFormat::Jpeg),
        Some(image::ImageFormat::WebP) => Some(gpui::ImageFormat::Webp),
        Some(image::ImageFormat::Gif) => Some(gpui::ImageFormat::Gif),
        Some(image::ImageFormat::Bmp) => Some(gpui::ImageFormat::Bmp),
        Some(image::ImageFormat::Ico) => Some(gpui::ImageFormat::Ico),
        _ => {
            if mime_lower.contains("png") {
                Some(gpui::ImageFormat::Png)
            } else if mime_lower.contains("jpeg") || mime_lower.contains("jpg") {
                Some(gpui::ImageFormat::Jpeg)
            } else if mime_lower.contains("webp") {
                Some(gpui::ImageFormat::Webp)
            } else if mime_lower.contains("gif") {
                Some(gpui::ImageFormat::Gif)
            } else if mime_lower.contains("bmp") {
                Some(gpui::ImageFormat::Bmp)
            } else {
                None
            }
        }
    };

    if let Some(fmt) = gpui_fmt {
        return (
            Some(Arc::new(gpui::Image::from_bytes(fmt, bytes.to_vec()))),
            dimensions,
        );
    }

    // Fallback: transcode any `image`-supported format into PNG for GPUI GPU rendering
    if let Ok(decoded) = image::load_from_memory(bytes) {
        let dims = (decoded.width(), decoded.height());
        let mut png_buf = std::io::Cursor::new(Vec::new());
        if decoded.write_to(&mut png_buf, image::ImageFormat::Png).is_ok() {
            return (
                Some(Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::Png,
                    png_buf.into_inner(),
                ))),
                Some(dims),
            );
        }
    }

    (None, dimensions)
}

use super::*;

impl TavcodeApp {
    pub(crate) fn wire_composer_input(
        input: &Entity<TextInput>,
        target_thread_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let tid = target_thread_id;
        cx.subscribe(input, move |this, _, ev: &TextInputEvent, cx| match ev {
            TextInputEvent::Changed(_) => {
                this.autocomplete_dismissed = false;
                this.autocomplete_index = 0;
                this.autocomplete_scroll.scroll_to_item(0);
                this.save_ui_state_soon(cx);
                cx.notify();
            }
            TextInputEvent::Submitted(text) => {
                let trimmed = text.trim().to_string();
                let key = composer_key(tid.as_deref());
                let has_att = this
                    .pending_attachments_by_key
                    .get(&key)
                    .is_some_and(|v| !v.is_empty());
                if !trimmed.is_empty() || has_att {
                    this.send_message_for_thread(tid.clone(), trimmed, cx);
                }
            }
            TextInputEvent::Menu(key) => {
                this.handle_composer_menu_key(tid.as_deref(), *key, cx);
            }
            TextInputEvent::PreviewAttachment(id) => {
                this.preview_attachment(&composer_key(tid.as_deref()), *id, cx);
            }
            TextInputEvent::RemoveAttachment(id) => {
                this.remove_attachment(&composer_key(tid.as_deref()), *id, cx);
            }
            TextInputEvent::PastedFiles(paths) => {
                this.upload_local_paths_for_target(tid.clone(), paths.clone(), cx);
            }
            TextInputEvent::PastedImage(img) => {
                this.upload_pasted_image_for_target(tid.clone(), img.clone(), cx);
            }
        })
        .detach();
    }

    pub(crate) fn composer_input_for(
        &mut self,
        target_thread_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        let Some(tid) = target_thread_id else {
            return self.composer_input.clone();
        };
        if let Some(existing) = self.composer_inputs.get(tid) {
            return existing.clone();
        }
        let inp = cx.new(|cx| TextInput::new(cx, "", true));
        let mut sel: gpui::Hsla = self.theme.accent.into();
        sel.a = 0.25;
        let (t, p, a) = (self.theme.text, self.theme.placeholder, self.theme.accent);
        inp.update(cx, |i, _| i.set_colors(t, p, a, sel));
        Self::wire_composer_input(&inp, Some(tid.to_string()), cx);
        if let Some(text) = self.unopened_drafts.remove(tid) {
            inp.update(cx, |i, cx| i.set_text(text, cx));
        }
        self.composer_inputs.insert(tid.to_string(), inp.clone());
        self.restore_attachments(tid, cx);
        inp
    }

    /// Keeps favourites and unsent text for the next start, once typing pauses.
    pub(crate) fn save_ui_state_soon(&mut self, cx: &mut Context<Self>) {
        self.ui_state_change += 1;
        let change = self.ui_state_change;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, |this, cx| {
                if this.ui_state_change == change {
                    this.save_ui_state(cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn save_ui_state(&mut self, cx: &mut Context<Self>) {
        let mut drafts = self.unopened_drafts.clone();
        let mut attachments = self.unopened_attachments.clone();
        let open = self.composer_inputs.iter().map(|(id, input)| (id.as_str(), input));
        for (id, input) in open.chain([("", &self.composer_input)]) {
            let key = if id.is_empty() { "new" } else { id };
            let current = input.read(cx).text();
            let pending = self.sending.get(key).map(|m| m.restore(current));
            let (text, files) = self.draft_to_save(key, pending.as_deref().unwrap_or(current));
            if !text.trim().is_empty() {
                drafts.insert(id.to_owned(), text);
            }
            if let Some(files) = files {
                attachments.insert(id.to_owned(), files);
            }
        }
        let favorite_models = self.favorite_models.iter().cloned().collect();
        if self.daemon_cfg.is_unpaired() { return; }
        let dir = if self.remote.connected {
            let Some(id) = self.paired_hosts.group_id.as_deref() else { return };
            remote::draft_dir(id)
        } else {
            platform().data_dir()
        };
        if let Err(e) = save_ui_state(&dir, &UiState { favorite_models, drafts, attachments }) {
            self.toast(format!("無法保存草稿與收藏：{e}"), true);
        }
    }

    pub(crate) fn refresh_models(&mut self, instance: String, env_id: Option<&str>, cx: &mut Context<Self>) {
        if self.discovering_models.is_some() {
            return;
        }
        let base = match env_id.map_or(Ok(None), |id| self.base_url_for_env(id)) {
            Ok(base) => base,
            Err(error) => {
                self.toast(error, true);
                cx.notify();
                return;
            }
        };
        self.discovering_models = Some(instance.clone());
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            // The list itself arrives with the updated accounts.
            let result = api.discover_models(&instance, "", base.as_deref()).await;
            let _ = tx.send(UiSignal::ModelsDiscovered(result.map(drop).map_err(|e| e.to_string())));
        });
        cx.notify();
    }

    pub(crate) fn composer_input_existing(&self, target_thread_id: Option<&str>) -> Option<&Entity<TextInput>> {
        match target_thread_id {
            None => Some(&self.composer_input),
            Some(tid) => self.composer_inputs.get(tid),
        }
    }

    pub(crate) fn attachments_for(&self, key: &str) -> &[(u64, AttachmentInput)] {
        self.pending_attachments_by_key
            .get(key)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    pub(crate) fn send_mode_for(&self, key: &str) -> &str {
        self.send_mode_by_key
            .get(key)
            .map(String::as_str)
            .unwrap_or("steer")
    }

    pub(crate) fn set_send_mode_for(&mut self, key: &str, mode: &str) {
        self.send_mode_by_key
            .insert(key.to_string(), mode.to_string());
    }

    pub(crate) fn sync_provider_editor_inputs(&mut self, cx: &mut Context<Self>) {
        let sel = self
            .selected_provider_id
            .as_deref()
            .and_then(|id| self.instances.iter().find(|i| i.id == id))
            .or_else(|| self.instances.first())
            .cloned();
        if let Some(inst) = sel {
            self.selected_provider_id = Some(inst.id.clone());
            self.prov_display_name_input
                .update(cx, |i, cx| i.set_text(inst.display_name.clone(), cx));
            self.prov_name_input
                .update(cx, |i, cx| i.set_text(inst.name.clone(), cx));
            self.prov_badge_input
                .update(cx, |i, cx| i.set_text(inst.badge.clone(), cx));
            self.prov_default_model_input.update(cx, |i, cx| {
                i.set_text(inst.default_model.clone().unwrap_or_default(), cx)
            });
        }
        if let Some(rt) = self
            .runtimes
            .iter()
            .find(|r| r.driver == self.selected_runtime_driver)
        {
            let path = rt.custom_binary_path.clone().unwrap_or_default();
            self.runtime_custom_bin_input
                .update(cx, |i, cx| i.set_text(path, cx));
        }
    }
}

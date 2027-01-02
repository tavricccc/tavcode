use super::*;

impl TavcodeApp {
    /// Native one-click start / stop microphone recording with retryable transcription.
    /// Never opens a file picker and never starts recording automatically.
    pub(crate) fn handle_mic_click_for_target(&mut self, target_thread_id: Option<String>, cx: &mut Context<Self>) {
        if matches!(self.voice_state, VoiceState::Transcribing) {
            return;
        }
        let target_key = composer_key(target_thread_id.as_deref());
        if matches!(self.voice_state, VoiceState::Failed(_)) {
            self.toast("請先重試或清除上次錄音", true);
            return;
        }
        if self.voice_recorder.is_some() {
            self.finish_recording(None, cx);
            return;
        }

        if !self.settings.has_voice_api_key && self.settings.voice_base_url.is_empty() {
            self.open_settings(SettingsSection::Voice, cx);
            self.toast("請先在「設定 → 語音輸入」設定語音 API 金鑰或端點", false);
            cx.notify();
            return;
        }

        if let Some(answer) = platform().ask_microphone() {
            cx.spawn(async move |this, cx| {
                if answer.await {
                    let _ = this.update(cx, |this, cx| this.record_for(target_key, cx));
                }
            })
            .detach();
            return;
        }
        self.record_for(target_key, cx);
    }

    fn record_for(&mut self, target_key: String, cx: &mut Context<Self>) {
        if self.voice_recorder.is_some() {
            return;
        }
        self.voice_target_key = Some(target_key);
        self.voice_started = Some(Instant::now());
        self.voice_chunked = self.settings.voice_record_mode == "chunked";
        let seconds = self.settings.voice_segment_seconds;
        let limit = (self.voice_chunked || self.settings.voice_record_mode == "limit")
            .then_some(if seconds == 0 { 60 } else { seconds.clamp(5, 600) });
        self.start_recording(limit, cx);
        if self.voice_recorder.is_none() {
            self.voice_target_key = None;
        }
        cx.notify();
    }

    fn start_recording(&mut self, seconds: Option<u64>, cx: &mut Context<Self>) {
        match platform().start_recording(seconds) {
            Ok(rec) => {
                self.voice_recorder = Some(rec);
                self.voice_state = VoiceState::Recording;
                let repeat = self.voice_chunked;
                self.voice_timer = seconds.map(|secs| cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(std::time::Duration::from_secs(secs)).await;
                    let _ = weak.update(cx, |this, cx| this.finish_recording(repeat.then_some(secs), cx));
                }));
            }
            // Nothing was recorded, so there is nothing to retry or clear either.
            Err(e) => self.toast(format!("無法啟動麥克風：{e}"), true),
        }
    }

    fn finish_recording(&mut self, repeat: Option<u64>, cx: &mut Context<Self>) {
        self.voice_timer = None;
        let Some(rec) = self.voice_recorder.take() else { return };
        match rec.finish() {
            Ok(bytes) if bytes.len() > 44 => {
                self.voice_queue.push_back(Arc::new(bytes));
                if repeat.is_some() && self.voice_queue.len() < 12 {
                    self.start_recording(repeat, cx);
                } else if repeat.is_some() {
                    self.toast("待轉錄音檔過多，已停止錄音", true);
                }
            }
            Ok(_) => self.toast("未錄到有效音訊", true),
            Err(e) => self.toast(format!("結束錄音失敗：{e}"), true),
        }
        self.send_next_recording(cx);
        cx.notify();
    }

    pub(super) fn send_next_recording(&mut self, cx: &mut Context<Self>) {
        if self.voice_recorder.is_none() {
            self.voice_state = VoiceState::Transcribing;
        }
        if self.last_voice_wav.is_some() { return; }
        if let Some(wav) = self.voice_queue.pop_front() {
            let target = self.voice_target_key.clone().unwrap_or_else(|| "new".into());
            self.last_voice_wav = Some(wav.clone());
            self.transcribe_voice_wav(target, wav, cx);
        } else if self.voice_recorder.is_none() {
            self.voice_state = VoiceState::Idle;
            self.voice_target_key = None;
        }
    }

    pub(crate) fn retry_voice_transcription(&mut self, cx: &mut Context<Self>) {
        if let Some(wav) = self.last_voice_wav.clone() {
            let tk = self
                .voice_target_key
                .clone()
                .unwrap_or_else(|| composer_key(self.active_thread_id.as_deref()));
            self.transcribe_voice_wav(tk, wav, cx);
        }
    }

    pub(super) fn cancel_recording(&mut self, cx: &mut Context<Self>) {
        self.voice_timer = None;
        if let Some(recorder) = self.voice_recorder.take() {
            recorder.cancel();
        }
        // Discard late results from segments already sent for transcription.
        self.voice_generation = self.voice_generation.wrapping_add(1);
        self.clear_voice_error(cx);
    }

    pub(crate) fn clear_voice_error(&mut self, cx: &mut Context<Self>) {
        self.voice_queue.clear();
        self.voice_state = VoiceState::Idle;
        self.voice_target_key = None;
        self.last_voice_wav = None;
        cx.notify();
    }

    fn transcribe_voice_wav(&mut self, target_key: String, wav: Arc<Vec<u8>>, cx: &mut Context<Self>) {
        let generation = self.voice_generation;
        let env_id = (target_key != "new")
            .then(|| self.threads.iter().find(|t| t.id == target_key))
            .flatten()
            .map(|t| t.environment_id.as_str())
            .or(self.draft_env_id.as_deref());
        let base = match env_id.map(|eid| self.base_url_for_env(eid)) {
            Some(Ok(b)) => b,
            Some(Err(err)) => {
                let _ = self.ui_tx.send(UiSignal::VoiceFailed(generation, err));
                return;
            }
            None => None,
        };
        if self.voice_recorder.is_none() { self.voice_state = VoiceState::Transcribing; }
        let allow_empty = self.voice_chunked;
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            let b64 = encode_base64(&wav);
            match api.transcribe_voice(&b64, "audio/wav", allow_empty, base.as_deref()).await {
                Ok(text) => {
                    let _ = ui_tx.send(UiSignal::VoiceTranscribed { generation, target_key, text });
                }
                Err(e) => {
                    let _ = ui_tx.send(UiSignal::VoiceFailed(generation, e.to_string()));
                }
            }
        });
        cx.notify();
    }
}

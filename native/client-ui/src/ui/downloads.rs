use super::*;

/// Something in the background that the user can stop.
#[derive(Debug, Clone)]
pub struct RunningTask {
    pub(super) id: u64,
    pub(super) task: tokio::task::AbortHandle,
}

impl TavcodeApp {
    /// Check native desktop release feed (never claims "current" from `/api/health` alone,
    /// rejects Electron installers, and never auto-executes any installer).
    pub(crate) fn check_for_updates_now(&mut self, cx: &mut Context<Self>) {
        self.update_state.stage = "checking".to_string();
        self.update_state.message = Some("正在檢查原生桌面發布資訊…".to_string());
        cx.notify();
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        let cur_ver = self.update_state.version.clone();

        self.rt.spawn(async move {
            let res = platform().check_update().await;
            let mut msg = res.message;
            if res.stage == "available" {
                match api.health(None).await {
                    Ok(h) if !h.supports_idle_shutdown.unwrap_or(false) => {
                        msg.push_str("（本機背景服務尚未支援安全停機更新）");
                    }
                    Err(_) => {
                        msg.push_str("（無法確認本機背景服務停機介面）");
                    }
                    _ => {}
                }
            }
            let _ = tx.send(UiSignal::UpdateChecked(UpdateState {
                version: cur_ver,
                automatic: false,
                stage: res.stage,
                next: res.next_version,
                percent: None,
                message: Some(msg),
            }));
        });
    }

    pub(crate) fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(version) = self.update_state.next.clone() else { return };
        self.update_state.stage = "downloading".into();
        self.update_state.message = Some(format!("正在下載並驗證 v{version}…"));
        cx.notify();
        let mut state = self.update_state.clone();
        let tx = self.ui_tx.clone();
        let task = self.rt.spawn(async move {
            match platform().install_update(version).await {
                Ok(()) => {
                    state.stage = "idle".into();
                    state.message = Some("已開啟更新程式，工作完成後會自動重新啟動。".into());
                }
                Err(err) => {
                    state.stage = "error".into();
                    state.message = Some(format!("更新失敗：{err}"));
                }
            }
            let _ = tx.send(UiSignal::UpdateChecked(state));
        });
        self.update_download = Some(task.abort_handle());
    }

    pub(crate) fn cancel_update(&mut self) {
        if let Some(task) = self.update_download.take() {
            task.abort();
            self.update_state.stage = "available".into();
            self.update_state.message = Some("已取消下載".into());
        }
    }

    pub(super) fn hand_over_file(&mut self, name: String, bytes: Vec<u8>, view: bool, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let (text, is_error) = if view {
                match platform().view_file(&name, bytes).await {
                    Ok(()) => return,
                    Err(e) => (format!("無法開啟檔案：{e}"), true),
                }
            } else {
                match platform().save_file(&name, bytes).await {
                    Ok(Some(saved)) => (format!("已下載至 {}", saved.display()), false),
                    Ok(None) => return,
                    Err(e) => (format!("儲存失敗：{e}"), true),
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.toast(text, is_error);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn running_toast(&self, id: u64) -> Option<usize> {
        self.toasts.iter().position(|toast| toast.running.as_ref().is_some_and(|running| running.id == id))
    }

    pub(super) fn cancel_running(&mut self, id: u64) {
        if let Some(running) = self.running_toast(id).and_then(|at| self.toasts.remove(at).running) {
            running.task.abort();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn download_file(
        &mut self,
        tid: String,
        eid: Option<String>,
        anchor: String,
        sub: Option<String>,
        name: String,
        base: Option<String>,
        view: bool,
    ) {
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let text = format!("正在下載 {name}…");
        let task = self.rt.spawn(async move {
            let notice = |text| {
                let _ = ui_tx.send(UiSignal::RunningNotice { id, text });
            };
            let fetched = api
                .get_file_bytes(&tid, eid.as_deref(), &anchor, sub.as_deref(), base.as_deref(), |percent| {
                    notice(Some(format!("正在下載 {name}… {percent}%")))
                })
                .await;
            notice(None);
            match fetched {
                Ok((bytes, _)) => {
                    let _ = ui_tx.send(UiSignal::FileFetched { name, bytes, view });
                }
                Err(e) => {
                    let _ = ui_tx.send(UiSignal::Toast {
                        text: format!("下載失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
        self.toasts.push(ToastMessage {
            text,
            is_error: false,
            created: Instant::now(),
            running: Some(RunningTask { id, task: task.abort_handle() }),
        });
    }
}

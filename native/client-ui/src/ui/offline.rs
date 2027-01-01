//! Reading recent conversations while the computer is out of reach.

use crate::ui::parts::Tactile;
use super::{TavcodeApp, UiSignal, parts, platform};
use crate::offline_cache::{CachedThreads, OfflineCache, recent};
use crate::protocol::HistoryPageResponse;
use gpui::{Context, FontWeight, Stateful, div, prelude::*, px};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(super) struct Offline {
    /// Set while the screen shows saved conversations.
    shown: Option<(OfflineCache, u64)>,
    /// Conversations with news since the last save.
    pub changed: HashSet<String>,
    /// One save at a time, in the order they were asked for.
    writing: Arc<Mutex<()>>,
}

impl Offline {
    pub fn active(&self) -> bool {
        self.shown.is_some()
    }
}

impl TavcodeApp {
    /// Writes news to this device in the background. Without news it only writes when `list` is
    /// set, which saves the list of conversations alone.
    pub(super) fn save_offline(&mut self, list: bool) {
        let Some(host) = self.primary_environment.as_ref().filter(|_| !self.offline.active()) else { return };
        if self.offline.changed.is_empty() && !list {
            return;
        }
        let key = if self.remote.connected {
            self.paired_hosts.group_id.as_deref().unwrap_or(&host.id)
        } else {
            &host.id
        };
        let cache = OfflineCache::new(&platform().data_dir(), key);
        let projects = self.projects.clone();
        let mut threads = recent(&self.threads);
        for open in self.layout.panes.iter().flatten() {
            if !threads.iter().any(|t| &t.id == open) {
                if let Some(thread) = self.threads.iter().find(|t| &t.id == open) {
                    threads.push(thread.clone());
                }
            }
        }
        let mut changed = std::mem::take(&mut self.offline.changed);
        let changed = threads
            .iter()
            .filter(|thread| changed.remove(&thread.id))
            .filter_map(|thread| Some((thread.id.clone(), self.events_by_thread.get(&thread.id)?.clone())))
            .collect();
        let saved_at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |at| at.as_secs());
        let writing = self.offline.writing.clone();
        self.rt.spawn_blocking(move || {
            let _writing = writing.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(error) = cache.save(&CachedThreads { saved_at, threads, projects }, changed) {
                eprintln!("could not save conversations for offline reading: {error}");
            }
        });
    }

    /// Shows the saved conversations when there is nothing else to show.
    pub(super) fn enter_offline(&mut self, cx: &mut Context<Self>) {
        if self.offline.active() || !self.threads.is_empty() {
            return;
        }
        let dir = platform().data_dir();
        let cache = match self.paired_hosts.group_id.as_deref() {
            Some(host) => Some(OfflineCache::new(&dir, host)),
            None => OfflineCache::last(&dir),
        };
        let Some((cache, list)) = cache.and_then(|cache| cache.threads().map(|list| (cache, list))) else {
            return;
        };
        self.offline.shown = Some((cache, list.saved_at));
        self.projects = list.projects;
        self.threads = list.threads;
        cx.notify();
    }

    /// Replaces the saved conversations on screen by those of the service that just answered.
    pub(super) fn leave_offline(&mut self, cx: &mut Context<Self>) {
        if self.offline.shown.take().is_none() {
            return;
        }
        self.events_by_thread.clear();
        self.history_before.clear();
        self.loading_history.clear();
        self.blocks_cache.clear();
        self.offline.changed.clear();
        let open: Vec<String> = self.layout.panes.iter().flatten().cloned().collect();
        for id in open {
            if self.threads.iter().any(|thread| thread.id == id) {
                self.fetch_thread_history(id);
            } else {
                self.remove_thread_local(&id, cx);
            }
        }
    }

    pub(super) fn load_offline_history(&mut self, thread_id: String) {
        let cache = if let Some((cache, _)) = self.offline.shown.clone() {
            cache
        } else if let Some(group) = self.paired_hosts.group_id.as_deref() {
            OfflineCache::new(&platform().data_dir(), group)
        } else {
            return;
        };
        self.loading_history.insert(thread_id.clone(), None);
        let tx = self.ui_tx.clone();
        self.rt.spawn_blocking(move || {
            let result = cache
                .events(&thread_id)
                .map(|events| HistoryPageResponse { events, commands: None, turns: Vec::new(), before: 0 })
                .ok_or_else(|| "這個對話沒有存在這台裝置上".to_string());
            let _ = tx.send(UiSignal::HistoryLoaded { thread_id, requested_before: None, result });
        });
    }

    pub(super) fn render_offline_bar(&self, cx: &mut Context<Self>) -> Option<Stateful<gpui::Div>> {
        let (_, saved_at) = self.offline.shown.as_ref()?;
        let t = &self.theme;
        let saved = i64::try_from(*saved_at).ok()
            .and_then(|time| chrono::DateTime::from_timestamp(time, 0))
            .map(|at| {
                let at = at.with_timezone(&chrono::Local);
                let format = if at.date_naive() == chrono::Local::now().date_naive() { "%H:%M" } else { "%-m/%-d %H:%M" };
                format!("最後同步 {}", at.format(format))
            });
        let retry = self.remote.retry && !self.remote.busy;
        let padding = t.ui.components.phone.page_padding_x;
        Some(
            div()
                .id("offline-bar")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(30.0))
                .pl(px(padding))
                .pr(px(padding + if self.phone.active() { 0.0 } else { parts::caption_space() }))
                .text_size(t.font(12.0))
                .line_height(px(16.0))
                .text_color(t.text_muted)
                .child(parts::icon("wifi-off", 14.0, t.text_muted))
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(t.text).child("離線"))
                .child(div().flex_1().min_w_0().truncate().children(saved))
                .when(self.remote.busy, |el| {
                    el.child(parts::loader("offline-connecting", 11.0, t.text_muted))
                        .child(div().flex_none().child("連線中"))
                })
                .when(retry, |el| {
                    el
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.resume_pairing();
                            cx.notify();
                        }))
                        .child(parts::icon("rotate-cw", 12.0, t.accent))
                        .child(div().flex_none().text_color(t.accent).child("重新連線"))
                }),
        )
    }
}

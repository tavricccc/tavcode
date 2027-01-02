//! Recent conversations saved on this device, shown until their computer answers and while it is out of reach.

use crate::ui::parts::Tactile;
use super::{TavcodeApp, UiSignal, parts, platform, replay_thread_events};
use crate::offline_cache::{CachedThreads, OfflineCache, recent};
use crate::protocol::ThreadEvent;
use gpui::{Context, FontWeight, Stateful, div, prelude::*, px};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const RETRY_AFTER: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Offline {
    /// Set while the screen shows saved conversations.
    shown: Option<(OfflineCache, u64)>,
    /// Conversations with news since the last save.
    pub changed: HashSet<String>,
    /// Paired devices whose saved conversations are listed and that have not answered yet.
    pub connecting: HashSet<String>,
    /// Conversations that wait for their saved messages, or for their device when there are none.
    pub loading: HashSet<String>,
    /// Conversations that show saved messages, to be read again when their device answers.
    pub saved: HashSet<String>,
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
        if self.offline.active() {
            return;
        }
        let Some(cache) = self.offline_cache() else { return };
        if self.offline.changed.is_empty() && !list {
            return;
        }
        let projects = self.projects.clone();
        let mut threads = recent(&self.threads);
        let open: HashSet<String> = self.layout.panes.iter().flatten().cloned().collect();
        for open in &open {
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
            if let Err(error) = cache.save(&CachedThreads { saved_at, threads, projects }, &open, changed) {
                eprintln!("could not save conversations for offline reading: {error}");
            }
        });
    }

    /// Where the conversations of the connected group or computer are saved.
    fn offline_cache(&self) -> Option<OfflineCache> {
        if let Some((cache, _)) = &self.offline.shown {
            return Some(cache.clone());
        }
        let host = self.primary_environment.as_ref().map(|host| host.id.as_str());
        let group = self.paired_hosts.group_id.as_deref().filter(|_| self.remote.connected);
        Some(OfflineCache::new(&platform().data_dir(), group.or(host)?))
    }

    /// Lists what is saved of the paired devices until each of them answers.
    pub(super) fn show_saved_peers(&mut self) {
        let peers: HashSet<String> = self
            .peers
            .iter()
            .filter(|p| !p.is_local && !self.is_primary_env(&p.id) && !self.peer_link_works(&p.id))
            .map(|p| p.id.clone())
            .collect();
        if !self.offline.active()
            && !peers.is_empty()
            && let Some(list) = self.offline_cache().and_then(|cache| cache.threads())
        {
            self.threads.extend(list.threads.into_iter().filter(|thread| peers.contains(&thread.environment_id)));
            self.projects.extend(list.projects.into_iter().filter(|project| peers.contains(&project.environment_id)));
        }
        self.offline.connecting = peers;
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
        let open: Vec<String> = self.layout.panes.iter().flatten().cloned().collect();
        // What is on screen stays there until the new messages arrive.
        self.events_by_thread.retain(|id, _| open.contains(id));
        self.history_before.clear();
        self.loading_history.clear();
        self.blocks_cache.clear();
        self.offline.changed.clear();
        // Also those in the side panel or on a page of their own.
        for id in std::mem::take(&mut self.offline.loading) {
            if !open.contains(&id) {
                self.fetch_thread_history(id);
            }
        }
        for id in open {
            if self.threads.iter().any(|thread| thread.id == id) {
                self.fetch_thread_history(id);
            } else {
                self.remove_thread_local(&id, cx);
            }
        }
    }

    /// Reads the saved messages of a conversation whose device does not answer, or not yet.
    pub(super) fn load_offline_history(&mut self, thread_id: String) {
        self.wait_for_history(thread_id.clone());
        if !self.events_by_thread.contains_key(&thread_id) {
            self.read_saved_history(thread_id);
        }
    }

    /// Reads the saved messages in the background, to show them until newer ones arrive.
    pub(super) fn read_saved_history(&mut self, thread_id: String) {
        let Some(cache) = self.offline_cache() else { return };
        let tx = self.ui_tx.clone();
        self.rt.spawn_blocking(move || {
            let events = cache.events(&thread_id);
            let _ = tx.send(UiSignal::SavedHistory { thread_id, events });
        });
    }

    pub(super) fn show_saved_history(&mut self, thread_id: String, events: Option<Vec<ThreadEvent>>) {
        // Without saved messages the conversation goes on waiting for its device.
        if let Some(events) = events {
            self.offline.loading.remove(&thread_id);
            if !self.events_by_thread.contains_key(&thread_id) && self.threads.iter().any(|t| t.id == thread_id) {
                self.blocks_cache.remove(&thread_id);
                self.events_by_thread.insert(thread_id.clone(), Arc::new(replay_thread_events(events)));
                self.timeline_state.set_following(&thread_id, true);
                self.offline.saved.insert(thread_id);
            }
        }
    }

    /// Marks a conversation to be read again when its device answers.
    fn wait_for_history(&mut self, thread_id: String) {
        if self.events_by_thread.contains_key(&thread_id) {
            self.offline.saved.insert(thread_id);
        } else {
            self.offline.loading.insert(thread_id);
        }
    }

    /// Tries again after a request got lost. A connection that is down for longer is
    /// noticed elsewhere, and its return reads the conversation again.
    pub(super) fn retry_history_soon(&mut self, thread_id: String) {
        self.wait_for_history(thread_id.clone());
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(RETRY_AFTER).await;
            let _ = tx.send(UiSignal::RetryHistory(thread_id));
        });
    }

    /// Reads a conversation again if it still waits for its messages.
    pub(super) fn retry_history(&mut self, thread_id: String) {
        if self.waits_for_history(&thread_id) {
            self.fetch_thread_history(thread_id);
        }
    }

    /// Reads the waiting conversations of a device that answers again.
    pub(super) fn retry_histories_of(&mut self, env_id: &str) {
        let waiting: Vec<String> = self
            .threads
            .iter()
            .filter(|t| t.environment_id == env_id && self.waits_for_history(&t.id))
            .map(|t| t.id.clone())
            .collect();
        for id in waiting {
            self.fetch_thread_history(id);
        }
    }

    fn waits_for_history(&self, thread_id: &str) -> bool {
        self.offline.loading.contains(thread_id) || self.offline.saved.contains(thread_id)
    }

    /// Whether the device of a conversation is out of reach, and not just being connected.
    pub(super) fn out_of_reach(&self, env_id: &str) -> bool {
        if self.offline.active() {
            return !self.first_connection();
        }
        !self.offline.connecting.contains(env_id) && self.base_url_for_env(env_id).is_err()
    }

    /// The first try after the start, before anything went wrong.
    fn first_connection(&self) -> bool {
        self.remote.busy && self.remote.error.is_none()
    }

    /// Whether a conversation has nothing to show yet, but will.
    pub(super) fn opening(&self, thread_id: &str) -> bool {
        !self.events_by_thread.contains_key(thread_id)
            && (self.loading_history.contains_key(thread_id) || self.offline.loading.contains(thread_id))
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
        let starting = self.first_connection();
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
                .when(!starting, |el| {
                    el.child(parts::icon("wifi-off", 14.0, t.text_muted))
                        .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(t.text).child("離線"))
                })
                .child(div().flex_1().min_w_0().truncate().children(saved))
                .when(self.remote.busy, |el| {
                    el.child(parts::loader("offline-connecting", 11.0, t.text_muted, t))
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

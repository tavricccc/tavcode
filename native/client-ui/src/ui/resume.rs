//! Messages that wait for a quota to reset: the card above the reply box and what its buttons do.

use crate::ui::shapes::Smooth;
use crate::format::{format_reset_time, format_wait};
use crate::protocol::{AutoResumeItem, Thread, WithdrawnMessage};
use crate::theme::ThemeTokens;
use crate::ui::bounce::bouncy_box;
use crate::ui::controls::{BtnVariant, button};
use crate::ui::parts::{icon, icon_button, loader};
use crate::ui::modals::usage;
use crate::ui::{TavcodeApp, UiSignal};
use gpui::{AnyElement, App, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use serde_json::json;
use std::collections::HashMap;

/// How the background service starts the detail of a schedule it could not send.
const SEND_FAILED: &str = "自動送出失敗：";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeAction {
    /// Sends without waiting for the reset.
    Send,
    /// Reads the quota again and sends if there is room.
    Check,
    Cancel,
}

/// What was asked of each schedule and has not been answered, and what went wrong last.
#[derive(Default)]
pub struct ResumeState {
    busy: HashMap<String, ResumeAction>,
    errors: HashMap<String, String>,
}

/// What somebody typed and has not been in the conversation yet.
fn unsent(items: &[AutoResumeItem]) -> impl Iterator<Item = &AutoResumeItem> {
    items.iter().filter(|item| item.attempted != Some(true))
}

impl TavcodeApp {
    fn act_on_resume(&mut self, thread_id: &str, action: ResumeAction, cx: &mut Context<Self>) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id) else { return };
        if self.resume.busy.contains_key(thread_id) {
            return;
        }
        self.resume.errors.remove(thread_id);
        cx.notify();
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(base) => base,
            Err(error) => {
                self.resume.errors.insert(thread_id.to_owned(), error);
                return;
            }
        };
        // Cancelling gives the words back.
        let drafts: Vec<_> = thread
            .auto_resume
            .iter()
            .flat_map(|schedule| unsent(&schedule.items))
            .map(|item| WithdrawnMessage { content: item.content.clone(), attachments: item.attachments.clone() })
            .collect();
        self.resume.busy.insert(thread_id.to_owned(), action);
        let (id, api, tx) = (thread_id.to_owned(), self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            let base = base.as_deref();
            let result = match action {
                ResumeAction::Send => api.trigger_auto_resume_now(&id, base).await,
                ResumeAction::Check => api.check_auto_resume(&id, base).await,
                ResumeAction::Cancel => api.cancel_auto_resume(&id, base).await,
            };
            if result.is_ok() && action == ResumeAction::Cancel {
                for draft in drafts {
                    let _ = tx.send(UiSignal::RestoreDraft(id.clone(), draft));
                }
            }
            let result = result.map(Box::new).map_err(|error| error.to_string());
            let _ = tx.send(UiSignal::ResumeAnswered { thread_id: id, action, result });
        });
    }

    pub(super) fn resume_answered(&mut self, thread_id: String, action: ResumeAction, result: Result<Box<Thread>, String>) {
        self.resume.busy.remove(&thread_id);
        match result {
            Ok(thread) => {
                if action == ResumeAction::Check {
                    let waits = thread.auto_resume.is_some();
                    self.toast(if waits { "額度還沒恢復，會繼續等" } else { "額度已恢復，已送出" }, false);
                }
                self.upsert_thread(*thread);
            }
            Err(error) => {
                let what = match action {
                    ResumeAction::Send => "沒有送出",
                    ResumeAction::Check => "無法檢查額度",
                    ResumeAction::Cancel => "沒有取消",
                };
                self.resume.errors.insert(thread_id, format!("{what}：{error}"));
            }
        }
    }

    /// Takes one message out of the schedule, into the reply box when `edit`.
    fn remove_resume_item(&mut self, thread_id: &str, item: &AutoResumeItem, edit: bool) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id) else { return };
        let base = self.base_url_for_env(&thread.environment_id);
        let draft = edit.then(|| WithdrawnMessage { content: item.content.clone(), attachments: item.attachments.clone() });
        let (id, item_id) = (thread_id.to_owned(), item.id.clone());
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            let result = match base {
                Ok(base) => api.remove_auto_resume_item(&id, &item_id, base.as_deref()).await.map_err(|e| e.to_string()),
                Err(error) => Err(error),
            };
            match result {
                Ok(updated) => {
                    if let Some(draft) = draft {
                        let _ = tx.send(UiSignal::RestoreDraft(id, draft));
                    }
                    let _ = tx.send(UiSignal::ThreadUpdated(Box::new(updated)));
                }
                Err(error) => {
                    let _ = tx.send(UiSignal::Toast { text: format!("移除失敗：{error}"), is_error: true });
                }
            }
        });
    }

    /// Turns sending after a reset back on, on the device of a waiting conversation.
    fn enable_auto_resume(&mut self, env_id: &str, cx: &mut Context<Self>) {
        let base = match self.base_url_for_env(env_id) {
            Ok(base) => base,
            Err(error) => return self.toast(error, true),
        };
        if self.is_primary_env(env_id) {
            self.settings.auto_resume_enabled = true;
        } else {
            self.peer_auto_resume.insert(env_id.to_owned(), true);
        }
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            if let Err(error) = api.patch_settings(&json!({ "autoResumeEnabled": true }), base.as_deref()).await {
                let _ = tx.send(UiSignal::Toast { text: format!("開啟失敗：{error}"), is_error: true });
            }
        });
        cx.notify();
    }
}

fn card(t: &ThemeTokens) -> gpui::Div {
    div()
        .mb(px(8.0))
        .px(px(14.0))
        .py(px(12.0))
        .smooth_bordered(t.card_radius(), t.muted, t.border)
        .flex()
        .flex_col()
        .gap(px(10.0))
}

/// The schedule of a conversation, or a word of warning when its account has nothing left.
pub fn render_resume_card(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    match thread.filter(|thread| thread.auto_resume.is_some()) {
        Some(thread) => render_schedule(app, thread, t, cx),
        None => render_exhausted(app, thread, t, cx),
    }
}

fn render_schedule(app: &TavcodeApp, thread: &Thread, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
    let schedule = thread.auto_resume.as_ref()?;
    let phone = app.phone.active();
    let (title_size, detail_size) = if phone { (15.0, 13.0) } else { (13.0, 12.0) };
    let id = &thread.id;
    let now = chrono::Utc::now();
    let manual = schedule.reason == "manual";
    let continues = schedule.reason == "limit_reached";
    let switched = schedule.provider_instance_id != thread.provider_instance_id;
    let turned_off = !manual && !app.auto_resume_for(Some(&thread.environment_id));
    let paused = switched || turned_off;
    let wait = format_wait(&schedule.resume_at, now);
    let busy = app.resume.busy.get(id).copied();
    let checking = busy == Some(ResumeAction::Check) || (!paused && !manual && wait.is_none());

    let title = match (switched, turned_off, manual, continues) {
        (true, ..) => "排程已暫停",
        (_, true, ..) => "自動送出已關閉",
        (_, _, true, _) => "已排定送出",
        (_, _, _, true) => "額度用完，重置後自動繼續",
        _ => "額度重置後自動送出",
    };
    let detail = match &wait {
        _ if switched => "切回原本的供應商後才會送出".to_owned(),
        _ if turned_off => "開啟後會在額度重置時送出".to_owned(),
        Some(wait) => format!("{} · 還有 {wait}", format_reset_time(&schedule.resume_at, now)),
        None if manual => "即將送出".to_owned(),
        None => "正在確認額度".to_owned(),
    };
    let failed = schedule.detail.as_ref().filter(|detail| detail.starts_with(SEND_FAILED));
    let error = app.resume.errors.get(id).or(failed).cloned();

    let view = cx.entity().downgrade();
    let act = |action: ResumeAction| {
        let (id, view) = (id.clone(), view.clone());
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |this, cx| this.act_on_resume(&id, action, cx));
        }
    };
    let mut buttons = Vec::new();
    if turned_off && !switched {
        let env = thread.environment_id.clone();
        buttons.push(button(format!("resume-on-{id}"), "開啟自動送出", None, BtnVariant::Tonal, !phone, busy.is_some(), false, t,
            cx.listener(move |this, _, _, cx| this.enable_auto_resume(&env, cx))));
    } else if !manual && !switched {
        buttons.push(button(format!("resume-check-{id}"), "檢查額度", None, BtnVariant::Secondary, !phone, busy.is_some(),
            busy == Some(ResumeAction::Check), t, act(ResumeAction::Check)));
    }
    if !switched {
        let label = if continues { "立即繼續" } else { "立即送出" };
        let look = if turned_off { BtnVariant::Secondary } else { BtnVariant::Tonal };
        buttons.push(button(format!("resume-send-{id}"), label, None, look, !phone, busy.is_some(),
            busy == Some(ResumeAction::Send), t, act(ResumeAction::Send)));
    }
    let size = if phone { 38.0 } else { 28.0 };
    let cancel = icon_button(SharedString::from(format!("resume-cancel-{id}")), "x", "取消排程", size, false, t, act(ResumeAction::Cancel))
        .when(busy.is_some(), |s| s.opacity(0.45));

    let mark = if checking && !paused {
        loader(SharedString::from(format!("resume-loader-{id}")), 16.0, t.accent).into_any_element()
    } else {
        icon("clock-3", 16.0, if paused { t.text_muted } else { t.accent }).into_any_element()
    };
    let head = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).text_size(px(title_size)).text_color(t.text).child(title))
                .child(div().truncate().text_size(px(detail_size)).text_color(t.text_muted).child(detail)),
        );
    // A phone has the buttons side by side below, in reach of the thumb.
    let (head, below) = if phone {
        let row = (!buttons.is_empty()).then(|| div().flex().gap(px(8.0)).children(buttons.into_iter().map(|button| button.flex_1())));
        (head.child(cancel), row)
    } else {
        (head.child(div().flex_none().flex().items_center().gap(px(6.0)).children(buttons).child(cancel)), None)
    };

    let items: Vec<_> = unsent(&schedule.items).cloned().collect();
    let rows = (!items.is_empty()).then(|| {
        let list = div()
            .id(SharedString::from(format!("resume-items-{id}")))
            .max_h(px(if phone { 144.0 } else { 120.0 }))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.0));
        bouncy_box(SharedString::from(format!("resume-bounce-{id}")), list).children(items.into_iter().map(|item| {
            let files = item.attachments.as_ref().map_or(0, Vec::len);
            let text = match (item.content.trim(), files) {
                ("", files) => format!("{files} 個附件"),
                (text, 0) => text.replace('\n', " "),
                (text, files) => format!("{} · {files} 個附件", text.replace('\n', " ")),
            };
            let tool = |name: &'static str, tip: &'static str, edit: bool| {
                let (id, item) = (id.clone(), item.clone());
                icon_button(SharedString::from(format!("resume-{name}-{}", item.id)), name, tip, size, false, t,
                    cx.listener(move |this, _, _, _| this.remove_resume_item(&id, &item, edit)))
            };
            div()
                .flex_none()
                .pl(px(12.0))
                .pr(px(4.0))
                .py(px(2.0))
                .rounded(px(t.nested_radius(t.card_radius(), 12.0)))
                .bg(t.canvas)
                .flex()
                .items_center()
                .text_size(px(title_size))
                .child(div().flex_1().min_w_0().truncate().text_color(t.text).child(text))
                .child(tool("pencil", "移回輸入框", true))
                .child(tool("trash-2", "刪除", false))
        }))
    });
    Some(
        card(t)
            .child(head)
            .children(error.map(|error| div().text_size(px(detail_size)).text_color(t.error).child(error)))
            .children(rows)
            .children(below)
            .into_any_element(),
    )
}

fn render_exhausted(app: &TavcodeApp, thread: Option<&Thread>, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
    let provider = thread.map(|t| t.provider_instance_id.as_str()).or(app.selected_provider_instance_id.as_deref());
    let env = thread.map(|t| t.environment_id.as_str()).or_else(|| app.draft_env());
    let reset_at = app.quota_exhausted_reset_at(provider, env).filter(|_| app.auto_resume_for(env))?;
    let phone = app.phone.active();
    let when = format_reset_time(&reset_at, chrono::Utc::now());
    let size = if phone { 38.0 } else { 28.0 };
    let refreshing = app.modal_state.usage_refreshing;
    Some(
        card(t)
            .py(px(6.0))
            .pr(px(6.0))
            .flex_row()
            .items_center()
            .text_size(px(if phone { 14.0 } else { 13.0 }))
            .text_color(t.text_muted)
            .child(icon("clock-3", 16.0, t.accent))
            .child(div().flex_1().min_w_0().child(format!("額度用完了，訊息會在 {when} 重置後送出")))
            .child(if refreshing {
                div().size(px(size)).flex_none().flex().items_center().justify_center().child(loader("quota-checking", 16.0, t.text_muted)).into_any_element()
            } else {
                icon_button("quota-check", "rotate-cw", "重新檢查額度", size, false, t, cx.listener(|this, _, _, cx| {
                    usage::refresh_quotas(this);
                    cx.notify();
                }))
                .into_any_element()
            })
            .into_any_element(),
    )
}

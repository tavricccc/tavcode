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
    Recovery(&'static str),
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
        let version = thread.auto_resume.as_ref().map(|ar| ar.updated_at.clone()).unwrap_or_default();
        // Cancelling gives the words back.
        let drafts: Vec<_> = thread
            .auto_resume
            .iter()
            .filter(|_| action == ResumeAction::Cancel)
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
                ResumeAction::Recovery(change) => api.change_recovery(&id, change, &version, base).await,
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
                    ResumeAction::Recovery(_) => "無法更新自動送出",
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
    let turned_off = !manual && !schedule.automatic.unwrap_or_else(|| app.auto_resume_for(Some(&thread.environment_id)));
    let snoozed = schedule.snoozed_until.as_deref()
        .filter(|at| chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|at| at > now));
    let paused = switched || turned_off;
    let display_at = snoozed.filter(|at| chrono::DateTime::parse_from_rfc3339(at).ok()
        > chrono::DateTime::parse_from_rfc3339(&schedule.resume_at).ok()).unwrap_or(&schedule.resume_at);
    let wait = format_wait(display_at, now);
    let busy = app.resume.busy.get(id).copied();
    let unknown = schedule.resume_at.is_empty();
    let checking = busy == Some(ResumeAction::Check) || (!unknown && !paused && !manual && wait.is_none());

    let title = if switched { "排程已暫停" } else if manual { "已排定送出" } else { "已達用量上限" };
    let detail = match &wait {
        _ if switched => "切回原本的供應商後才會送出".to_owned(),
        _ if unknown => "無法取得重置時間，請手動重試".to_owned(),
        Some(wait) => {
            let at = format_reset_time(display_at, now);
            let state = if manual { "送出" } else if turned_off { "重置，自動送出已暫停" }
                else if snoozed.is_some() { "解除暫停並檢查額度" }
                else if continues { "自動繼續" } else { "自動送出" };
            format!("{at} {state} · 還有 {wait}")
        }
        None if turned_off => "自動送出已暫停，待送訊息已保留".to_owned(),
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
    if !manual && !switched && !unknown {
        let (toggle, label) = if turned_off {
            ("resume", if wait.is_some() { "重置後繼續" } else { "恢復自動送出" })
        } else { ("pause", "暫停自動送出") };
        let toggle = ResumeAction::Recovery(toggle);
        buttons.push(button(format!("resume-toggle-{id}"), label, None, BtnVariant::Text, true,
            busy.is_some(), busy == Some(toggle), t, act(toggle)));
        if wait.is_some() && (!turned_off || snoozed.is_some()) {
            let (change, label) = if snoozed.is_some() { ("wake", "立即喚醒") } else { ("snooze", "等到重置") };
            let change = ResumeAction::Recovery(change);
            buttons.push(button(format!("snooze-{id}"), label, None, BtnVariant::Text, true,
                busy.is_some(), busy == Some(change), t, act(change)));
        }
    }
    if !switched {
        let label = if unknown { "重試" } else if continues { "立即繼續" } else { "立即送出" };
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
    let head = head.when(!manual && !switched && !paused && snoozed.is_none(), |head| head.child(
        icon_button(SharedString::from(format!("resume-check-{id}")), "rotate-cw", "檢查額度，恢復後立即送出",
            size, false, t, act(ResumeAction::Check))
    )).child(cancel);
    let below = (!buttons.is_empty()).then(|| div().flex().flex_wrap().items_center().gap(px(4.0)).children(buttons));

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
    let reset_at = app.quota_exhausted_reset_at(provider, env)?;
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
            .child(div().flex_1().min_w_0().child(if app.auto_resume_for(env) { format!("已達用量上限 · {when} 重置後自動送出") } else { format!("已達用量上限 · {when} 重置，自動送出已關閉") }))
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

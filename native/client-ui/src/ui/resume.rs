//! Work and messages that wait for a quota to reset: the first line of the tray and what it offers.

use crate::format::{format_reset_time, format_wait};
use crate::protocol::{AutoResumeItem, Thread, ThreadAutoResume, WithdrawnMessage};
use crate::theme::ThemeTokens;
use crate::ui::controls::{BtnVariant, button};
use crate::ui::parts::{icon, icon_button, loader};
use crate::ui::modals::usage;
use crate::ui::queue::menu_button;
use crate::ui::{TavcodeApp, UiSignal};
use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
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
    pub(super) fn act_on_resume(&mut self, thread_id: &str, action: ResumeAction, cx: &mut Context<Self>) {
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
                // Restoring prepends each message to the existing draft.
                for draft in drafts.into_iter().rev() {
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
}

/// What is known about a schedule, as far as it decides what the screen says and offers.
struct Standing {
    /// Sent at a time somebody chose, not after a quota.
    manual: bool,
    /// Another provider was picked since.
    switched: bool,
    turned_off: bool,
    /// Waits for the reset even if the quota comes back before.
    snoozed: bool,
    unknown: bool,
    /// When it goes on, and how long until then.
    at: String,
    wait: Option<String>,
    /// Whether it takes up interrupted work, or only sends what was written.
    continues: bool,
}

fn standing(app: &TavcodeApp, thread: &Thread, schedule: &ThreadAutoResume) -> Standing {
    let now = chrono::Utc::now();
    let time = |at: &str| chrono::DateTime::parse_from_rfc3339(at).ok();
    let manual = schedule.reason == "manual";
    let snoozed = schedule.snoozed_until.as_deref().filter(|at| time(at).is_some_and(|at| at > now));
    let at = snoozed.filter(|at| time(at) > time(&schedule.resume_at)).unwrap_or(&schedule.resume_at);
    Standing {
        manual,
        switched: schedule.provider_instance_id != thread.provider_instance_id,
        turned_off: !schedule.is_on(app.auto_resume_for(Some(&thread.environment_id))),
        snoozed: snoozed.is_some(),
        unknown: schedule.resume_at.is_empty(),
        at: format_reset_time(at, now),
        wait: format_wait(at, now),
        continues: schedule.reason == "limit_reached",
    }
}

/// The less common things to do with a schedule.
pub(super) fn menu_actions(app: &TavcodeApp, thread: &Thread) -> Vec<(&'static str, &'static str, ResumeAction)> {
    let Some(schedule) = &thread.auto_resume else { return Vec::new() };
    let now = standing(app, thread, schedule);
    if now.switched || now.unknown || now.manual && !now.turned_off {
        return Vec::new();
    }
    let mut actions = Vec::new();
    if now.turned_off {
        actions.push(("arrow-up", if now.continues { "立即繼續" } else { "立即送出" }, ResumeAction::Send));
    } else {
        actions.push(("pause", if now.continues { "暫停自動繼續" } else { "暫停自動送出" }, ResumeAction::Recovery("pause")));
        if !now.snoozed {
            actions.push(("rotate-cw", "檢查額度", ResumeAction::Check));
        }
    }
    if now.snoozed {
        actions.push(("clock-3", "不等到重置", ResumeAction::Recovery("wake")));
    } else if now.wait.is_some() && !now.turned_off {
        actions.push(("clock-3", "等到重置", ResumeAction::Recovery("snooze")));
    }
    actions
}

/// The schedule of a conversation, or a word of warning when its account has nothing left.
pub(super) fn render_head(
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

/// One line: a mark, what happens, a detail, and what can be done about it.
fn head(app: &TavcodeApp, mark: AnyElement, title: String, detail: Option<String>, t: &ThemeTokens) -> gpui::Div {
    let phone = app.phone.active();
    div()
        .min_h(px(if phone { 48.0 } else { 40.0 }))
        .pl(px(11.0))
        .pr(px(if phone { 2.0 } else { 5.0 }))
        .flex()
        .items_center()
        .gap(px(if phone { 6.0 } else { 10.0 }))
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                // A phone has no room for both on one line.
                .when(phone, |s| s.flex_col())
                .when(!phone, |s| s.items_baseline().gap(px(10.0)))
                .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
                .children(detail.map(|detail| {
                    div().min_w_0().truncate().text_size(t.font(13.0)).text_color(t.text_muted).child(detail)
                })),
        )
}

fn render_schedule(app: &TavcodeApp, thread: &Thread, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
    let schedule = thread.auto_resume.as_ref()?;
    let id = &thread.id;
    let now = standing(app, thread, schedule);
    let busy = app.resume.busy.get(id).copied();
    let verb = if now.continues { "繼續" } else { "送出" };
    let remaining = now.wait.as_ref().map(|wait| format!("還有 {wait}"));
    let quiet = now.switched || now.turned_off || now.unknown;
    let checking = busy == Some(ResumeAction::Check) || (!quiet && !now.manual && now.wait.is_none());

    let (title, detail) = if now.switched {
        ("排程已暫停".to_owned(), Some("切回原本的供應商後才會送出".to_owned()))
    } else if now.unknown {
        (format!("不會自動{verb}"), Some("查不到重置時間".to_owned()))
    } else if now.turned_off {
        (format!("自動{verb}已暫停"), now.wait.is_some().then(|| if now.manual { format!("原定 {} 送出", now.at) } else { format!("{} 重置", now.at) }))
    } else if checking {
        ("正在確認額度".to_owned(), None)
    } else if now.manual {
        (if remaining.is_some() { format!("{} 送出", now.at) } else { "即將送出".to_owned() }, remaining)
    } else {
        (format!("{} 自動{verb}", now.at), remaining)
    };
    let failed = schedule.detail.as_ref().filter(|detail| detail.starts_with(SEND_FAILED));
    let error = app.resume.errors.get(id).or(failed).cloned();

    let act = |action: ResumeAction, cx: &mut Context<TavcodeApp>| {
        let (id, view) = (id.clone(), cx.entity().downgrade());
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = view.update(cx, |this, cx| this.act_on_resume(&id, action, cx));
        }
    };
    let (label, action) = if now.turned_off && !now.unknown {
        let label = match (now.wait.is_some() && !now.manual, now.continues) {
            (true, true) => "重置後繼續",
            (true, false) => "重置後送出",
            (false, true) => "恢復自動繼續",
            (false, false) => "恢復自動送出",
        };
        (label, ResumeAction::Recovery("resume"))
    } else {
        (if now.unknown { "重試" } else if now.continues { "立即繼續" } else { "立即送出" }, ResumeAction::Send)
    };
    let size = if app.phone.active() { 40.0 } else { 28.0 };
    let mark = if checking {
        loader(SharedString::from(format!("resume-loader-{id}")), 16.0, t.accent, t).into_any_element()
    } else {
        icon("clock-3", 16.0, if quiet { t.text_muted } else { t.accent }).into_any_element()
    };
    let has_menu = !menu_actions(app, thread).is_empty();
    let line = head(app, mark, title, detail, t)
        .when(!now.switched, |line| {
            line.child(button(format!("resume-main-{id}"), label, None, BtnVariant::Text, true, busy.is_some(),
                busy == Some(action), t, act(action, cx)))
        })
        .child(
            div()
                .flex_none()
                .flex()
                .when(busy.is_some(), |s| s.opacity(0.45))
                .when(has_menu, |s| s.child(menu_button(id, None, size, t, cx)))
                .child(icon_button(SharedString::from(format!("resume-cancel-{id}")), "x", "取消排程", size, false, t,
                    act(ResumeAction::Cancel, cx))),
        );
    Some(
        div()
            .flex()
            .flex_col()
            .child(line)
            .children(error.map(|error| {
                div().px(px(11.0)).pb(px(6.0)).text_size(t.font(13.0)).text_color(t.error).child(error)
            }))
            .into_any_element(),
    )
}

fn render_exhausted(app: &TavcodeApp, thread: Option<&Thread>, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
    let provider = thread.map(|t| t.provider_instance_id.as_str()).or(app.selected_provider_instance_id.as_deref());
    let env = thread.map(|t| t.environment_id.as_str()).or_else(|| app.draft_env());
    let reset_at = app.quota_exhausted_reset_at(provider, env)?;
    let when = format_reset_time(&reset_at, chrono::Utc::now());
    let size = if app.phone.active() { 40.0 } else { 28.0 };
    let detail = if app.auto_resume_for(env) { format!("{when} 重置後自動送出") } else { format!("{when} 重置，自動送出已關閉") };
    let mark = icon("clock-3", 16.0, t.accent).into_any_element();
    Some(
        head(app, mark, "已達用量上限".to_owned(), Some(detail), t)
            .child(if app.modal_state.usage_refreshing {
                div().size(px(size)).flex_none().flex().items_center().justify_center().child(loader("quota-checking", 16.0, t.text_muted, t)).into_any_element()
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

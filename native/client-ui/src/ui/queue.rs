//! Pending turns stay outside the transcript until the agent starts them.
use super::controls::{BtnVariant, button};
use super::parts::{TooltipExt, icon_button};
use super::shapes::Smooth;
use super::{TavcodeApp, UiSignal};
use crate::protocol::{Thread, ThreadEvent};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::ThemeTokens;
use crate::timeline::event_text_ref;
use gpui::{AnyElement, Context, Entity, Focusable, SharedString, Window, div, prelude::*, px};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct QueueState {
    pub(super) expanded: HashSet<String>,
    busy: HashSet<String>,
    pub(super) edits: HashMap<String, (String, Entity<TextInput>)>,
}

pub(super) fn waiting(event: &ThreadEvent) -> bool {
    event.kind == "user_message"
        && event.payload.get("pending").and_then(|v| v.as_bool()) == Some(true)
        && event.payload.get("sent").and_then(|v| v.as_bool()) != Some(true)
        && event.payload.get("source").and_then(|v| v.as_str()) != Some("subagent")
}

impl TavcodeApp {
    fn change_queue(&mut self, tid: &str, id: &str, action: &'static str, cx: &mut Context<Self>) {
        if self.queue.busy.contains(tid) {
            return;
        }
        let Some(thread) = self.threads.iter().find(|t| t.id == tid) else {
            return;
        };
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(base) => base,
            Err(error) => return self.toast(error, true),
        };
        let scheduled = thread
            .auto_resume
            .as_ref()
            .is_some_and(|ar| ar.items.iter().any(|item| item.id == id));
        let content = self
            .queue
            .edits
            .get(tid)
            .filter(|(edited, _)| edited == id)
            .map(|(_, input)| input.read(cx).text().to_owned());
        let (tid, id) = (tid.to_owned(), id.to_owned());
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        self.queue.busy.insert(tid.clone());
        cx.notify();
        self.rt.spawn(async move {
            let result = if action == "remove" && scheduled {
                api.remove_auto_resume_item(&tid, &id, base.as_deref())
                    .await
                    .map(|thread| {
                        let _ = tx.send(UiSignal::ThreadUpdated(Box::new(thread)));
                    })
            } else if action == "remove" {
                api.withdraw_queued_message(&tid, &id, base.as_deref())
                    .await
                    .map(|_| ())
            } else {
                api.change_queue(&tid, &id, action, content.as_deref(), base.as_deref())
                    .await
            };
            let _ = tx.send(UiSignal::QueueAnswered {
                thread_id: tid,
                action: action.into(),
                result: result.map_err(|e| e.to_string()),
            });
        });
    }

    pub(super) fn queue_answered(
        &mut self,
        tid: String,
        action: String,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.queue.busy.remove(&tid);
        match result {
            Ok(()) if action == "edit" => {
                self.queue.edits.remove(&tid);
            }
            Err(error) => self.toast(format!("無法更新佇列：{error}"), true),
            _ => {}
        }
        cx.notify();
    }

    fn edit_queue(&mut self, tid: String, id: String, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| TextInput::new(cx, "編輯待送訊息", true));
        input.update(cx, |i, cx| i.set_text(text, cx));
        window.focus(&input.focus_handle(cx), cx);
        self.queue.edits.insert(tid.clone(), (id.clone(), input.clone()));
        self.sync_input_colors(cx);
        cx.subscribe(&input, move |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submitted(_)) {
                this.change_queue(&tid, &id, "edit", cx);
            }
        })
        .detach();
        cx.notify();
    }
}

struct Item<'a> {
    id: &'a String,
    text: &'a str,
    files: usize,
    steer: bool,
    scheduled: bool,
}

pub(super) fn render(
    app: &TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    let tid = &thread.id;
    let mut items = Vec::new();
    if let Some(events) = app.events_by_thread.get(tid) {
        items.extend(
            events
                .iter()
                .rev()
                .take_while(|e| e.kind == "user_message")
                .filter(|e| waiting(e))
                .map(|e| Item {
                    id: &e.id,
                    text: event_text_ref(e),
                    files: e
                        .payload
                        .get("attachments")
                        .and_then(|v| v.as_array())
                        .map_or(0, Vec::len),
                    steer: e.payload.get("mode").and_then(|v| v.as_str()) == Some("steer"),
                    scheduled: false,
                }),
        );
        items.reverse();
        items.sort_by_key(|item| !item.steer);
    }
    if let Some(ar) = &thread.auto_resume {
        items.extend(ar.items.iter().filter(|m| m.attempted != Some(true)).map(|m| Item {
            id: &m.id,
            text: &m.content,
            files: m.attachments.as_ref().map_or(0, Vec::len),
            steer: false,
            scheduled: true,
        }));
    }
    // A turn can start on another device while this editor still has unsaved text.
    if let Some((id, input)) = app.queue.edits.get(tid)
        && !items.iter().any(|e| e.id == id)
        && !app.queue.busy.contains(tid)
    {
        let key = tid.clone();
        let discard = tid.clone();
        return Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(8.0))
                .bg(t.muted)
                .child("原訊息已離開佇列")
                .child(input.clone())
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(4.0))
                        .child(button(
                            format!("discard-{id}"),
                            "捨棄修改",
                            None,
                            BtnVariant::Text,
                            true,
                            false,
                            false,
                            t,
                            cx.listener(move |this, _, _, cx| {
                                this.queue.edits.remove(&discard);
                                cx.notify();
                            }),
                        ))
                        .child(button(
                            format!("recover-{id}"),
                            "移到輸入框",
                            None,
                            BtnVariant::Tonal,
                            true,
                            false,
                            false,
                            t,
                            cx.listener(move |this, _, window, cx| {
                                if let Some((_, input)) = this.queue.edits.remove(&key) {
                                    let text = input.read(cx).text().to_owned();
                                    let composer = this.composer_input_for(Some(&key), cx);
                                    composer.update(cx, |i, cx| {
                                        let draft = if i.text().is_empty() {
                                            text
                                        } else {
                                            format!("{text}\n\n{}", i.text())
                                        };
                                        i.set_text(draft, cx);
                                    });
                                    window.focus(&composer.focus_handle(cx), cx);
                                    cx.notify();
                                }
                            }),
                        )),
                )
                .into_any_element(),
        );
    }
    let total = items.len();
    if total == 0 {
        return None;
    }
    let expanded = app.queue.expanded.contains(tid);
    let busy = app.queue.busy.contains(tid);
    let edit = app
        .queue
        .edits
        .get(tid)
        .filter(|(id, _)| items.iter().any(|e| e.id == id));
    let collapsed = total > 3 && !expanded && edit.is_none();
    let shown = if collapsed { 2 } else { total };
    let size = if app.phone.active() { 36.0 } else { 28.0 };
    let mut panel = div()
        .id(SharedString::from(format!("queue-{tid}")))
        .max_h(px((app.usable_height * 0.31).clamp(108.0, 270.0)))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .mb(px(6.0));
    for (idx, event) in items.iter().take(shown).enumerate() {
        let id = event.id;
        let act = |action: &'static str, cx: &mut Context<TavcodeApp>| {
            let (tid, id) = (tid.clone(), id.clone());
            let view = cx.entity().downgrade();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |this, cx| this.change_queue(&tid, &id, action, cx));
            }
        };
        let mut row = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(10.0))
            .py(px(5.0))
            .smooth_bordered(t.card_radius(), t.muted, t.border)
            .text_size(t.font(13.0))
            .text_color(t.text);
        if let Some((_, input)) = edit.filter(|(edited, _)| edited == id) {
            let cancel = tid.clone();
            row = row.child(input.clone()).child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.0))
                    .child(button(
                        format!("cancel-{id}"),
                        "取消",
                        None,
                        BtnVariant::Text,
                        true,
                        busy,
                        false,
                        t,
                        cx.listener(move |this, _, _, cx| {
                            this.queue.edits.remove(&cancel);
                            cx.notify();
                        }),
                    ))
                    .child(button(
                        format!("save-{id}"),
                        "儲存",
                        None,
                        BtnVariant::Tonal,
                        true,
                        busy,
                        false,
                        t,
                        act("edit", cx),
                    )),
            );
        } else {
            let text = event.text.to_owned();
            let files = event.files;
            let mut preview = text.replace('\n', " ");
            if files > 0 {
                preview.push_str(&format!("  ·  {files} 個附件"));
            }
            let mut tools = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(2.0))
                .text_size(t.font(12.0))
                .text_color(t.text_muted)
                .child(if event.steer {
                    "Steer".into()
                } else {
                    format!("第 {} 則待送", idx + 1)
                })
                .child(div().flex_1());
            if !event.steer {
                if idx > 0 && !items[idx - 1].steer && items[idx - 1].scheduled == event.scheduled {
                    tools = tools.child(icon_button(
                        SharedString::from(format!("up-{id}")),
                        "chevron-up",
                        "往前移",
                        size,
                        false,
                        t,
                        act("up", cx),
                    ));
                }
                if idx + 1 < total && !items[idx + 1].steer && items[idx + 1].scheduled == event.scheduled {
                    tools = tools.child(icon_button(
                        SharedString::from(format!("down-{id}")),
                        "chevron-down",
                        "往後移",
                        size,
                        false,
                        t,
                        act("down", cx),
                    ));
                }
            }
            if !event.steer && !event.scheduled {
                tools = tools.child(button(
                    format!("promote-{id}"),
                    if text.trim_start().starts_with('/') {
                        "優先執行"
                    } else {
                        "立即送出"
                    },
                    Some("arrow-up"),
                    BtnVariant::Text,
                    true,
                    busy,
                    false,
                    t,
                    act("send", cx),
                ));
            }
            if edit.is_none() && !busy {
                let (tid, key) = (tid.clone(), id.clone());
                tools = tools.child(icon_button(
                    SharedString::from(format!("edit-{id}")),
                    "pencil",
                    "編輯",
                    size,
                    false,
                    t,
                    cx.listener(move |this, _, window, cx| {
                        this.edit_queue(tid.clone(), key.clone(), text.clone(), window, cx)
                    }),
                ));
            }
            tools = tools.child(icon_button(
                SharedString::from(format!("remove-{id}")),
                "x",
                "移除",
                size,
                false,
                t,
                act("remove", cx),
            ));
            row = row
                .child(
                    div()
                        .id(SharedString::from(format!("preview-{id}")))
                        .truncate()
                        .tip(preview.clone(), t)
                        .child(preview),
                )
                .child(tools);
        }
        panel = panel.child(row);
    }
    if total > 3 && edit.is_none() {
        let tid = tid.clone();
        panel = panel.child(button(
            format!("expand-{tid}"),
            if expanded {
                "收合".to_owned()
            } else {
                format!("還有 {} 則", total - shown)
            },
            None,
            BtnVariant::Text,
            true,
            false,
            false,
            t,
            cx.listener(move |this, _, _, cx| {
                if !this.queue.expanded.remove(&tid) {
                    this.queue.expanded.insert(tid.clone());
                }
                cx.notify();
            }),
        ));
    }
    Some(panel.into_any_element())
}

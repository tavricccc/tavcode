//! Pending turns stay outside the transcript until the agent starts them.
use super::controls::{BtnVariant, button};
use super::parts::{Tactile, TooltipExt, dropdown, hover_icon_button, icon, icon_button, popup_row};
use super::phone::sheet::SheetHandle;
use super::shapes::Smooth;
use super::{TavcodeApp, UiSignal};
use crate::protocol::{Thread, ThreadEvent};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::ThemeTokens;
use crate::timeline::event_text_ref;
use gpui::{AnyElement, Context, Entity, Focusable, FontWeight, SharedString, Window, div, prelude::*, px};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct QueueState {
    pub(super) expanded: HashSet<String>,
    busy: HashSet<String>,
    pub(super) edits: HashMap<String, (String, Entity<TextInput>)>,
    /// The message under the pointer, which shows what can be done with it.
    hovered: Option<String>,
    pub(super) menu: Option<TrayMenu>,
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

/// The menu of a waiting message, or of the schedule when no message is named.
#[derive(Clone, PartialEq)]
pub(super) struct TrayMenu {
    thread_id: String,
    item: Option<String>,
}

pub(super) fn close_menu(app: &mut TavcodeApp) {
    app.queue.menu = None;
}

struct Item<'a> {
    id: &'a String,
    text: &'a str,
    files: usize,
    steer: bool,
    scheduled: bool,
    /// The computer does not have it yet, so nothing can be done with it.
    sending: bool,
}

impl Item<'_> {
    /// A command cannot be read in the middle of work, so it is never more than next in line.
    fn guides(&self) -> bool {
        self.steer && !self.is_command()
    }

    fn is_command(&self) -> bool {
        self.text.trim_start().starts_with('/')
    }

    fn swaps_with(&self, other: &Item) -> bool {
        !self.sending && !other.sending && !self.steer && !other.steer && self.scheduled == other.scheduled
    }
}

/// A message of the conversation.
fn queued(event: &ThreadEvent, sending: bool) -> Item<'_> {
    Item {
        id: &event.id,
        text: event_text_ref(event),
        files: event.payload.get("attachments").and_then(|v| v.as_array()).map_or(0, Vec::len),
        steer: event.payload.get("mode").and_then(|v| v.as_str()) == Some("steer"),
        scheduled: false,
        sending,
    }
}

fn items<'a>(app: &'a TavcodeApp, thread: &'a Thread) -> Vec<Item<'a>> {
    let mut items = Vec::new();
    let outgoing = app.outgoing(&thread.id).filter(|message| waiting(&message.event));
    if let Some(events) = app.events_by_thread.get(&thread.id) {
        items.extend(
            events
                .iter()
                .rev()
                .take_while(|e| e.kind == "user_message")
                .filter(|e| waiting(e))
                .map(|e| queued(e, false)),
        );
        items.reverse();
    }
    items.extend(outgoing.filter(|message| !message.scheduled).map(|message| queued(&message.event, true)));
    items.sort_by_key(|item| !item.steer);
    if let Some(ar) = &thread.auto_resume {
        items.extend(ar.items.iter().filter(|m| m.attempted != Some(true)).map(|m| Item {
            id: &m.id,
            text: &m.content,
            files: m.attachments.as_ref().map_or(0, Vec::len),
            steer: false,
            scheduled: true,
            sending: false,
        }));
    }
    // The schedule can have it before the answer to the request is here.
    if let Some(message) = outgoing.filter(|message| message.scheduled)
        && !items.iter().any(|item| item.scheduled && item.text == message.content())
    {
        items.push(Item { scheduled: true, ..queued(&message.event, true) });
    }
    items
}

/// How far the tray reaches under the reply box, past the round corners of both.
const TUCKED: f32 = 28.0;

/// What waits to be sent, in a tray that comes out from behind the reply box.
pub(super) fn render(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    let head = super::resume::render_head(app, thread, t, cx);
    let list = thread.and_then(|thread| render_list(app, thread, t, cx));
    if head.is_none() && list.is_none() {
        return None;
    }
    let menu = thread.and_then(|thread| render_menu(app, thread, t, cx));
    let divided = head.is_some() && list.is_some();
    Some(
        div()
            .relative()
            .mx(px(if app.phone.active() { 10.0 } else { 14.0 }))
            .mb(px(-TUCKED))
            .smooth_bordered(t.card_radius(), t.muted, t.border)
            .px(px(5.0))
            .pt(px(5.0))
            .pb(px(TUCKED + 6.0))
            .flex()
            .flex_col()
            .text_size(t.font(if app.phone.active() { 15.0 } else { 14.0 }))
            .text_color(t.text)
            .children(head)
            .when(divided, |el| el.child(div().flex_none().h(px(8.0))))
            .children(list)
            .children(menu)
            .into_any_element(),
    )
}

fn row_height(app: &TavcodeApp) -> f32 {
    if app.phone.active() { 44.0 } else { 36.0 }
}

/// Text being changed, with its two ways out below.
fn editor(input: Entity<TextInput>, note: Option<&'static str>, t: &ThemeTokens, ways_out: [AnyElement; 2]) -> gpui::Div {
    div()
        .my(px(3.0))
        .p(px(10.0))
        .smooth_bordered(t.nested_radius(t.card_radius(), 5.0), t.canvas, t.input)
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children(note.map(|note| div().text_size(t.font(13.0)).text_color(t.text_muted).child(note)))
        .child(input)
        .child(div().flex().justify_end().gap(px(4.0)).children(ways_out))
}

fn render_list(app: &TavcodeApp, thread: &Thread, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
    let tid = &thread.id;
    let items = items(app, thread);
    let busy = app.queue.busy.contains(tid);
    let edit = app.queue.edits.get(tid);
    // A turn can start on another device while this editor still has unsaved text.
    let lost = edit.filter(|(id, _)| !busy && !items.iter().any(|e| e.id == id));
    let total = items.len();
    if total == 0 && lost.is_none() {
        return None;
    }
    let edit = edit.filter(|(id, _)| items.iter().any(|e| e.id == id));
    let expanded = app.queue.expanded.contains(tid);
    let shown = if total > 3 && !expanded && edit.is_none() { 2 } else { total };
    let phone = app.phone.active();
    // A finger does not hover, so there every message has a menu.
    let touch = phone || crate::platform::platform().has_photo_picker();
    let next = items.iter().position(|item| !item.guides());
    let resumes = thread.auto_resume.as_ref().is_some_and(|ar| ar.reason == "limit_reached");

    let mut list = div()
        .id(SharedString::from(format!("queue-{tid}")))
        .max_h(px((app.usable_height * 0.31).clamp(108.0, 270.0)))
        .overflow_y_scroll()
        .flex()
        .flex_col();
    if let Some((id, input)) = lost {
        list = list.child(render_lost(tid, id, input.clone(), t, cx));
    }
    for (idx, item) in items.iter().take(shown).enumerate() {
        let id = item.id;
        if let Some((_, input)) = edit.filter(|(edited, _)| edited == id) {
            list = list.child(render_editor(tid, id, input.clone(), busy, t, cx));
            continue;
        }
        let hovered = !touch && !item.sending && app.queue.hovered.as_ref() == Some(id);
        let mut preview = item.text.replace('\n', " ");
        if item.files > 0 {
            preview.push_str(&format!("  ·  {} 個附件", item.files));
        }
        let guides = item.guides();
        let label = if guides {
            Some("即時引導")
        } else if next == Some(idx) {
            Some(if item.scheduled && resumes { "接著送出" } else { "下一則" })
        } else {
            None
        };
        let over = id.clone();
        list = list.child(
            div()
                .id(SharedString::from(format!("waiting-{id}")))
                .flex_none()
                .h(px(row_height(app)))
                .pl(px(11.0))
                .pr(px(if touch { 2.0 } else { 5.0 }))
                .rounded(px(t.nested_radius(t.card_radius(), 5.0)))
                .flex()
                .items_center()
                .gap(px(10.0))
                .when(!touch, |row| {
                    row.on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                        if *inside {
                            this.queue.hovered = Some(over.clone());
                        } else if this.queue.hovered.as_ref() == Some(&over) {
                            this.queue.hovered = None;
                        }
                        cx.notify();
                    }))
                })
                .when(hovered, |row| row.bg(t.hover_overlay()))
                .child(icon(
                    if guides { "corner-up-right" } else { "list-plus" },
                    16.0,
                    if guides { t.accent } else { t.text_muted },
                ))
                .child(
                    div()
                        .id(SharedString::from(format!("preview-{id}")))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .tip(preview.clone(), t)
                        .child(preview),
                )
                .when_some(label.filter(|_| !hovered), |row, label| {
                    row.child(
                        div()
                            .flex_none()
                            .when(!touch, |s| s.pr(px(7.0)))
                            .text_size(t.font(12.0))
                            .text_color(if guides { t.accent } else { t.text_muted })
                            .when(guides, |s| s.font_weight(FontWeight::MEDIUM))
                            .child(label),
                    )
                })
                .when(hovered, |row| row.child(render_tools(tid, &items, idx, edit.is_none() && !busy, busy, t, cx)))
                .when(touch && !item.sending, |row| row.child(menu_button(tid, Some(id), if phone { 40.0 } else { 36.0 }, t, cx))),
        );
    }
    if total > 3 && edit.is_none() {
        let tid = tid.clone();
        list = list.child(
            div()
                .id(SharedString::from(format!("expand-{tid}")))
                .flex_none()
                .h(px(row_height(app)))
                .px(px(11.0))
                .rounded(px(t.nested_radius(t.card_radius(), 5.0)))
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_color(t.text_muted)
                .hover(|s| s.bg(t.hover_overlay()))
                .on_tap(cx.listener(move |this, _, _, cx| {
                    if !this.queue.expanded.remove(&tid) {
                        this.queue.expanded.insert(tid.clone());
                    }
                    cx.notify();
                }))
                .child(icon(if expanded { "chevron-up" } else { "chevron-down" }, 16.0, t.text_muted))
                .child(if expanded { "收合".to_owned() } else { format!("還有 {} 則", total - shown) }),
        );
    }
    Some(list.into_any_element())
}

/// What the pointer can do with a waiting message.
fn render_tools(
    tid: &str,
    items: &[Item],
    idx: usize,
    editable: bool,
    busy: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> gpui::Div {
    let item = &items[idx];
    let id = item.id;
    let act = |action: &'static str, cx: &mut Context<TavcodeApp>| {
        let (tid, id) = (tid.to_owned(), id.clone());
        let view = cx.entity().downgrade();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
            let _ = view.update(cx, |this, cx| this.change_queue(&tid, &id, action, cx));
        }
    };
    let tool = |name: &str, symbol: &str, tip: &'static str, t: &ThemeTokens, on_click| {
        hover_icon_button(SharedString::from(format!("{name}-{id}")), symbol, tip, 28.0, t, on_click)
    };
    let mut tools = div().flex_none().flex().items_center();
    if can_guide(item) {
        tools = tools.child(button(
            format!("promote-{id}"),
            "改為即時引導",
            Some("icons/corner-up-right.svg"),
            BtnVariant::Text,
            true,
            busy,
            false,
            t,
            act("send", cx),
        ));
    }
    if idx > 0 && item.swaps_with(&items[idx - 1]) {
        tools = tools.child(tool("up", "chevron-up", "往前移", t, act("up", cx)));
    }
    if items.get(idx + 1).is_some_and(|below| item.swaps_with(below)) {
        tools = tools.child(tool("down", "chevron-down", "往後移", t, act("down", cx)));
    }
    if editable {
        let (tid, id, text) = (tid.to_owned(), id.clone(), item.text.to_owned());
        tools = tools.child(hover_icon_button(
            SharedString::from(format!("edit-{id}")),
            "pencil",
            "編輯",
            28.0,
            t,
            cx.listener(move |this, _, window, cx| this.edit_queue(tid.clone(), id.clone(), text.clone(), window, cx)),
        ));
    }
    tools.child(tool("remove", "x", "移除", t, act("remove", cx)))
}

fn can_guide(item: &Item) -> bool {
    !item.sending && !item.steer && !item.scheduled && !item.is_command()
}

fn render_editor(
    tid: &str,
    id: &str,
    input: Entity<TextInput>,
    busy: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> gpui::Div {
    let cancelled = tid.to_owned();
    let cancel = button(format!("cancel-{id}"), "取消", None, BtnVariant::Text, true, busy, false, t,
        cx.listener(move |this, _, _, cx| {
            this.queue.edits.remove(&cancelled);
            cx.notify();
        }));
    let (tid, key) = (tid.to_owned(), id.to_owned());
    let save = button(format!("save-{id}"), "儲存", None, BtnVariant::Tonal, true, busy, false, t,
        cx.listener(move |this, _, _, cx| this.change_queue(&tid, &key, "edit", cx)));
    editor(input, None, t, [cancel.into_any_element(), save.into_any_element()])
}

fn render_lost(tid: &str, id: &str, input: Entity<TextInput>, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> gpui::Div {
    let (discarded, moved) = (tid.to_owned(), tid.to_owned());
    let discard = button(format!("discard-{id}"), "捨棄修改", None, BtnVariant::Text, true, false, false, t,
        cx.listener(move |this, _, _, cx| {
            this.queue.edits.remove(&discarded);
            cx.notify();
        }));
    let recover = button(format!("recover-{id}"), "移到輸入框", None, BtnVariant::Tonal, true, false, false, t,
        cx.listener(move |this, _, window, cx| {
            let Some((_, input)) = this.queue.edits.remove(&moved) else { return };
            let text = input.read(cx).text().to_owned();
            let composer = this.composer_input_for(Some(&moved), cx);
            composer.update(cx, |i, cx| {
                let draft = if i.text().is_empty() { text } else { format!("{text}\n\n{}", i.text()) };
                i.set_text(draft, cx);
            });
            window.focus(&composer.focus_handle(cx), cx);
            cx.notify();
        }));
    editor(input, Some("原訊息已離開佇列，這次修改沒有送出"), t, [discard.into_any_element(), recover.into_any_element()])
}

/// Opens the menu of a waiting message, or that of the schedule.
pub(super) fn menu_button(
    tid: &str,
    item: Option<&String>,
    size: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement + use<> {
    let menu = TrayMenu { thread_id: tid.to_owned(), item: item.cloned() };
    let name = item.map_or(tid, String::as_str);
    icon_button(SharedString::from(format!("more-{name}")), "ellipsis", "更多", size, false, t,
        cx.listener(move |this, _, window, cx| {
            window.blur(cx);
            this.queue.menu = (this.queue.menu.as_ref() != Some(&menu) && this.may_open_dropdown()).then(|| menu.clone());
            cx.notify();
        }))
}

type Pick = Box<dyn Fn(&mut TavcodeApp, &mut Window, &mut Context<TavcodeApp>)>;

fn render_menu(app: &TavcodeApp, thread: &Thread, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
    let menu = app.queue.menu.as_ref().filter(|menu| menu.thread_id == thread.id)?;
    let mut choices: Vec<(&'static str, &'static str, Pick)> = Vec::new();
    let title = if let Some(id) = &menu.item {
        let items = items(app, thread);
        let idx = items.iter().position(|item| item.id == id)?;
        let item = &items[idx];
        let act = |action: &'static str| -> Pick {
            let (tid, id) = (thread.id.clone(), id.clone());
            Box::new(move |this, _, cx| this.change_queue(&tid, &id, action, cx))
        };
        if can_guide(item) {
            choices.push(("corner-up-right", "改為即時引導", act("send")));
        }
        if idx > 0 && item.swaps_with(&items[idx - 1]) {
            choices.push(("chevron-up", "往前移", act("up")));
        }
        if items.get(idx + 1).is_some_and(|below| item.swaps_with(below)) {
            choices.push(("chevron-down", "往後移", act("down")));
        }
        if !app.queue.edits.contains_key(&thread.id) {
            let (tid, id, text) = (thread.id.clone(), id.clone(), item.text.to_owned());
            choices.push(("pencil", "編輯", Box::new(move |this, window, cx| {
                this.edit_queue(tid.clone(), id.clone(), text.clone(), window, cx)
            })));
        }
        choices.push(("x", "移除", act("remove")));
        item.text.replace('\n', " ")
    } else {
        for (symbol, label, action) in super::resume::menu_actions(app, thread) {
            let tid = thread.id.clone();
            choices.push((symbol, label, Box::new(move |this, _, cx| this.act_on_resume(&tid, action, cx))));
        }
        "用量上限".to_owned()
    };
    let sheet = SheetHandle::default();
    let rows = choices.into_iter().enumerate().map(|(i, (symbol, label, pick))| {
        let sheet = sheet.clone();
        popup_row(("tray-choice", i), false, t, cx.listener(move |this, _, window, cx| {
            this.dismiss(&sheet, close_menu, window);
            pick(this, window, cx);
            cx.notify();
        }))
        .child(icon(symbol, 16.0, t.text_muted))
        .child(label)
        .into_any_element()
    }).collect();
    Some(dropdown(
        app,
        "tray-menu",
        title,
        sheet,
        close_menu,
        |menu| menu.absolute().bottom(gpui::relative(1.0)).right(px(5.0)).mb(px(4.0)).w(px(200.0)),
        rows,
        t,
        cx,
    ))
}

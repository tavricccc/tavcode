//! Shared message composer, model picker,
//! and slash/`@` autocomplete.
//!
//! Explicitly targets `Option<&Thread>` (`Some(thread)` or `None` for new chat),
//! so split panes and subagent drawers share one implementation without ever misrouting sends.

mod commands;
mod model_picker;
#[cfg(test)]
mod command_tests;

use commands::*;
use model_picker::*;

use crate::ui::shapes::Smooth;
use crate::ui::parts::{Tactile, FACE_GROUP, face};
use crate::platform::{Haptic, feel};
use crate::platform::{Feature, supports};
use crate::protocol::{DriverKind, ProviderInstance, ProviderModelInfo, RuntimeMode, ThinkingLevel, Thread, ThreadStatus};
use crate::text_input::MenuKey;
use crate::protocol::ThreadEvent;
use serde_json::Value;
use crate::theme::ThemeTokens;
use crate::ui::bounce::bouncy_area;
use crate::ui::controls::{BtnVariant, button};
use crate::ui::modals::settings::{SelectLook, SelectOption, render_select};
use crate::ui::phone::sheet::{Sheet, SheetHandle, SheetHeight};
use crate::ui::parts::{TooltipExt, activity_animation, alpha, dropdown, fade_in, icon, icon_button, loader, popup, popup_row, tap_while_gliding};
use crate::ui::{SettingsSection, SurfaceTab, TavcodeApp, composer_key};
use gpui::{
    AnimationExt, AnyElement, Context, ExternalPaths, Focusable, FontWeight, Rgba,
    SharedString, Transformation, deferred, div, percentage, prelude::*, px,
};
use std::time::Duration;
use tavcode_design::ComposerItem;

/// Space beside the text of a reply box that is one row.
const ONE_ROW_PADDING: f32 = 6.0;

const THINKING_SELECT: &str = "model-thinking";
const ACCESS_SELECT: &str = "model-access";
const RUNTIME_MODES: [RuntimeMode; 4] =
    [RuntimeMode::FullAccess, RuntimeMode::Auto, RuntimeMode::AutoAcceptEdits, RuntimeMode::ApprovalRequired];

/// Width of the button that retries a failed transcription.
const RETRY_WIDTH: f32 = 66.0;

impl TavcodeApp {
    pub(crate) fn handle_composer_menu_key(
        &mut self,
        target_thread_id: Option<&str>,
        key: MenuKey,
        cx: &mut Context<Self>,
    ) {
        let target_thread = target_thread_id
            .and_then(|tid| self.threads.iter().find(|t| t.id == tid))
            .cloned();
        let inp = self.composer_input_for(target_thread_id, cx);
        let (text, cursor) = {
            let r = inp.read(cx);
            (r.text().to_string(), r.cursor())
        };
        let Some(kind) = detect_autocomplete(self, target_thread.as_ref(), &text, cursor) else {
            return;
        };
        let len = match &kind {
            AutocompleteKind::Slash(v) => v.len(),
            AutocompleteKind::Mention { matches, .. } => matches.len(),
        };
        if len == 0 {
            return;
        }
        match key {
            MenuKey::Up => {
                self.autocomplete_index = (self.autocomplete_index + len - 1) % len;
                self.autocomplete_scroll.scroll_to_item(self.autocomplete_index);
                cx.notify();
            }
            MenuKey::Down => {
                self.autocomplete_index = (self.autocomplete_index + 1) % len;
                self.autocomplete_scroll.scroll_to_item(self.autocomplete_index);
                cx.notify();
            }
            MenuKey::Accept => {
                let idx = self.autocomplete_index.min(len - 1);
                match kind {
                    AutocompleteKind::Slash(v) => {
                        self.run_slash_command(target_thread_id, &v[idx], cx);
                    }
                    AutocompleteKind::Mention { start, end, matches } => {
                        let tid = matches[idx].id.clone();
                        let replacement = format!("@{tid} ");
                        inp.update(cx, |i, cx| i.replace(start..end, &replacement, cx));
                        self.autocomplete_index = 0;
                        cx.notify();
                    }
                }
            }
        }
    }

    // Sending via the button or after Escape should resolve the same local shortcuts as Enter.
    pub(super) fn try_local_command(&mut self, target: Option<&str>, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(name) = text.trim().strip_prefix('/') else { return false };
        if !SLASH_COMMANDS.iter().any(|(n, _, _)| *n == name) { return false; }
        let thread = target.and_then(|id| self.threads.iter().find(|t| t.id == id));
        let commands = matching_commands(command_source(self, thread), thread.is_some(), name);
        let Some(cmd) = commands.first().filter(|c| c.local && c.name == name) else { return false };
        self.run_slash_command(target, cmd, cx);
        true
    }

    fn run_slash_command(
        &mut self,
        target_thread_id: Option<&str>,
        cmd: &SlashCommand,
        cx: &mut Context<Self>,
    ) {
        let inp = self.composer_input_for(target_thread_id, cx);
        if !cmd.local {
            inp.update(cx, |i, cx| i.set_text(format!("/{} ", cmd.name), cx));
            cx.notify();
            return;
        }
        inp.update(cx, |i, cx| i.clear(cx));
        match cmd.name.as_str() {
            "attach" => self.attach_files_for_target(target_thread_id.map(str::to_string), cx),
            "new" => self.start_new_chat(cx),
            "tasks" => self.open_surface(SurfaceTab::Tasks, cx),
            "agents" => self.open_surface(SurfaceTab::Subagents, cx),
            "diff" => self.open_surface(SurfaceTab::Diff, cx),
            "files" => self.open_surface(SurfaceTab::Files, cx),
            _ => {}
        }
        cx.notify();
    }
}

/// Shared composer zone used at the bottom of a conversation pane.
pub fn render_composer_zone(
    app: &mut TavcodeApp,
    thread: Option<&Thread>,
    pane_width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let snap = tavcode_design::design();
    let style = snap.components.composer.get(app.size_class);
    let pad_x = if pane_width < style.narrow_below { style.outer_padding_x_narrow } else { style.outer_padding_x };
    div()
        .flex_none()
        .w_full()
        .px(px(pad_x))
        .pt(px(style.outer_padding_top))
        .pb(px(style.outer_padding_bottom))
        .child(
            div()
                .w_full()
                .max_w(px(style.max_width))
                .mx_auto()
                .relative()
                .child(render_composer_with_menus(app, thread, pane_width, t, cx)),
        )
}

/// Shared reply composer for subagent views/drawers targeting an explicit thread.
pub fn render_reply_composer(
    app: &mut TavcodeApp,
    thread: &Thread,
    pane_width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    render_composer_zone(app, Some(thread), pane_width, t, cx)
}

/// The agent the next message goes to.
fn composer_driver(app: &TavcodeApp, thread: Option<&Thread>) -> DriverKind {
    let env_id = thread.map(|thr| thr.environment_id.as_str()).or_else(|| app.draft_env());
    let account = match thread {
        Some(thr) => Some(&thr.provider_instance_id),
        None => app.selected_provider_instance_id.as_ref(),
    };
    account
        .and_then(|id| app.instances_for(env_id).iter().find(|i| i.id == *id))
        .map(|i| i.driver)
        .or_else(|| thread.map(|thr| thr.provider_driver))
        .unwrap_or(DriverKind::Claude)
}

/// Composer card with its menus and the card about resuming.
pub fn render_composer_with_menus(
    app: &mut TavcodeApp,
    thread: Option<&Thread>,
    pane_width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let is_running = thread.is_some_and(|thr| {
        matches!(
            thr.status,
            ThreadStatus::Running | ThreadStatus::NeedsApproval | ThreadStatus::WaitingSubagent
        )
    });
    let key = composer_key(thread.map(|thr| thr.id.as_str()));
    let picker_open = app.model_picker_target.as_deref() == Some(key.as_str());

    let input = app.composer_input_for(thread.map(|thr| thr.id.as_str()), cx);
    let (text, cursor) = {
        let r = input.read(cx);
        (r.text().to_string(), r.cursor())
    };
    let ac = detect_autocomplete(app, thread, &text, cursor);
    let menu_open = ac.is_some();
    let hint = format!("問問 {}", composer_driver(app, thread).label());
    input.update(cx, |i, _| {
        i.set_menu_open(menu_open);
        i.set_placeholder(hint);
    });
    let attach_open = app.attach_menu.as_deref() == Some(key.as_str());

    div()
        .w_full()
        .relative()
        .children(super::queue::render(app, thread, t, cx))
        .child(render_composer_box(app, thread, &key, input, &text, is_running, pane_width, t, cx))
        .child(app.pet.composer_marker(key.clone()))
        .when_some(ac, |el, kind| {
            el.child(
                deferred(render_composer_autocomplete(
                    app,
                    thread.map(|thr| thr.id.as_str()),
                    kind,
                    t,
                    cx,
                ))
                .with_priority(3),
            )
        })
        .when(attach_open, |el| el.child(render_attach_menu(app, thread.map(|thr| thr.id.clone()), t, cx)))
        .when(picker_open, |el| {
            el.child(
                deferred(render_model_picker_popover(
                    app,
                    thread,
                    pane_width,
                    t,
                    cx,
                ))
                .with_priority(4),
            )
        })
}

/// Room for the longer of the two ways to send, with its icon.
const MODE_CHIP_WIDTH: f32 = 100.0;

fn close_attach_menu(app: &mut TavcodeApp) {
    app.attach_menu = None;
}

/// Where to take an attachment from, on systems that keep photos apart from files.
fn render_attach_menu(app: &TavcodeApp, target: Option<String>, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let sheet = SheetHandle::default();
    let rows = [("image", "照片圖庫", true), ("folder", "選擇檔案", false)].into_iter().map(|(symbol, label, photos)| {
        let (target, sheet) = (target.clone(), sheet.clone());
        popup_row(("attach-from", usize::from(photos)), false, t, cx.listener(move |this, _, window, cx| {
            this.dismiss(&sheet, close_attach_menu, window);
            this.pick_attachments(target.clone(), photos, cx);
        }))
        .child(icon(symbol, 16.0, t.text_muted))
        .child(label)
        .into_any_element()
    }).collect();
    let title = tavcode_design::design().text.composer.attach.to_string();
    dropdown(app, "attach-menu", title, sheet, close_attach_menu, |menu| menu.absolute().bottom(px(54.0)).left(px(8.0)).w(px(200.0)), rows, t, cx)
}

fn render_composer_box(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    key: &str,
    input: gpui::Entity<crate::text_input::TextInput>,
    text: &str,
    is_running: bool,
    pane_width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let snap = tavcode_design::design();
    let style = snap.components.composer.get(app.size_class);
    let phone = app.phone.active();
    let layout = snap.layouts.composer.get(app.size_class);
    let labels = &snap.text.composer;
    let uploading = app.attachments_for(key).iter().any(|(id, file)| {
        file.path.is_none() && file.data_url.is_none() && text.contains(&super::attachment_marker(*id))
    });
    let can_send = !text.trim().is_empty() && !app.sending.contains_key(key) && !uploading;
    let target_id_opt = thread.map(|thr| thr.id.clone());

    let (inst_id, model_id, thinking_lvl) = if let Some(thr) = thread {
        (
            Some(thr.provider_instance_id.clone()),
            thr.model.clone(),
            thr.thinking_level,
        )
    } else {
        (
            app.selected_provider_instance_id.clone(),
            app.selected_model.clone(),
            app.selected_thinking,
        )
    };
    let env_id = thread.map(|thr| thr.environment_id.as_str()).or_else(|| app.draft_env());
    let current_inst = inst_id
        .as_deref()
        .and_then(|id| app.instances_for(env_id).iter().find(|i| i.id == id));
    let driver = composer_driver(app, thread);
    let badge = current_inst
        .map(|i| i.badge.as_str())
        .or_else(|| thread.map(|thr| thr.provider_badge.as_str()))
        .unwrap_or("");
    let selected_model_info = current_inst
        .and_then(|i| i.models.as_ref())
        .and_then(|ms| ms.iter().find(|m| m.id == model_id));
    let mut model_label = selected_model_info
        .map(|m| m.label.clone())
        .unwrap_or_else(|| {
            if !model_id.is_empty() && model_id != "default" {
                model_id.clone()
            } else {
                current_inst
                    .map(|i| i.display_name.clone())
                    .unwrap_or_else(|| labels.choose_model.to_string())
            }
        });
    if selected_model_info
        .and_then(|m| m.thinking_levels.as_ref())
        .is_some_and(|lvls| !lvls.is_empty())
    {
        model_label.push(' ');
        model_label.push_str(thinking_lvl.label());
    }

    let voice_for_here = app.voice_target_key.as_deref() == Some(key)
        || (app.voice_target_key.is_none() && app.active_thread_id == target_id_opt);
    let recording = voice_for_here && matches!(app.voice_state, crate::voice::VoiceState::Recording);
    let voice_active = voice_for_here && !matches!(app.voice_state, crate::voice::VoiceState::Idle);

    let failed = voice_for_here && matches!(app.voice_state, crate::voice::VoiceState::Failed(_));
    let transcribing = voice_for_here && matches!(app.voice_state, crate::voice::VoiceState::Transcribing);
    // A command always waits for the end of the work.
    let choosing_mode = is_running && can_send && !text.trim_start().starts_with('/');

    // A reply on a phone is one row until the text needs a second line (`.mobile-entry[data-reply]`).
    let one_row = phone && thread.is_some() && {
        let button = style.voice_button_size;
        let mut taken = style.attachment_button_size + button;
        if choosing_mode {
            taken += MODE_CHIP_WIDTH;
        }
        if supports(Feature::Recording) {
            taken += if failed { RETRY_WIDTH } else { button };
        }
        if recording || failed {
            taken += style.cancel_recording_button_size.min(button);
        }
        if is_running && !recording {
            taken += style.send_button_size;
        }
        if !is_running || can_send {
            taken += style.send_button_size;
        }
        let pad_x = if pane_width < style.narrow_below { style.outer_padding_x_narrow } else { style.outer_padding_x };
        // Seven gaps at most, and two letters to spare: the width is measured a frame late, and
        // text should not run up to the buttons.
        let room = pane_width - pad_x * 2.0 - style.controls_padding * 2.0 - taken - style.controls_gap * 7.0
            - ONE_ROW_PADDING * 2.0
            - style.editor_font_size * 2.0;
        room >= 36.0 && f32::from(input.read(cx).line_width()) <= room
    };

    let drop_target = target_id_opt.clone();
    // Each part owns its state and behaviour. The bundle only decides where it goes.
    let part = |item: ComposerItem| -> Option<AnyElement> {
        Some(match item {
            ComposerItem::VoiceStatus => {
                if !voice_active {
                    return None;
                }
                div()
                    .px(px(16.0))
                    .pt(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .text_size(px(style.voice_status_font_size))
                    .child(match &app.voice_state {
                        crate::voice::VoiceState::Recording => div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_color(t.error)
                            .child(labels.voice_recording.to_string())
                            .into_any_element(),
                        crate::voice::VoiceState::Transcribing => div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_color(t.accent)
                            .child(loader("voice-transcribing", 13.0, t.accent, t))
                            .child(labels.voice_transcribing.to_string())
                            .into_any_element(),
                        crate::voice::VoiceState::Failed(err) => div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(t.error)
                            .child(SharedString::from(format!("轉寫失敗：{err}")))
                            .into_any_element(),
                        crate::voice::VoiceState::Idle => div().into_any_element(),
                    })
                    .when(matches!(app.voice_state, crate::voice::VoiceState::Failed(_)), |bar| {
                        bar.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when(app.last_voice_wav.is_some(), |b| {
                                    b.child(
                                        button("btn-voice-retry", labels.voice_retry.to_string(), None, BtnVariant::Tonal, true, false, false, t,
                                            cx.listener(|this, _, _, cx| this.retry_voice_transcription(cx))),
                                    )
                                })
                                .child(
                                    button("btn-voice-clear", labels.voice_clear.to_string(), None, BtnVariant::Secondary, true, false, false, t,
                                        cx.listener(|this, _, _, cx| this.clear_voice_error(cx))),
                                ),
                        )
                    })
                .into_any_element()
            }
            ComposerItem::DraftEditor => {
                let focus = input.focus_handle(cx);
                div()
                    .id(SharedString::from(format!("draft-editor-{key}")))
                    .cursor(gpui::CursorStyle::IBeam)
                    .on_click(move |_, window, cx| {
                        if !focus.is_focused(window) {
                            window.focus(&focus, cx);
                            window.request_virtual_keyboard();
                        }
                    })
                    .map(|el| {
                        if one_row {
                            return el.flex_1().min_w_0().px(px(ONE_ROW_PADDING));
                        }
                        el.w_full()
                            .px(px(style.editor_padding_x))
                            .pt(px(style.editor_padding_top))
                            .pb(px(style.editor_padding_bottom))
                            .min_h(px(style.editor_min_height))
                    })
                    .text_size(px(style.editor_font_size))
                    .line_height(px(style.editor_line_height))
                    .child(input.clone())
                .into_any_element()
            }
            ComposerItem::AttachmentButton => {
                let attach_target = target_id_opt.clone();
                let menu_key = key.to_string();
                icon_button(
                    SharedString::from(format!("attach-{key}")),
                    "paperclip",
                    labels.attach.to_string(),
                    style.attachment_button_size,
                    false,
                    t,
                    cx.listener(move |this, _, window, cx| {
                        if crate::platform::platform().has_photo_picker() {
                            window.blur(cx);
                            this.attach_menu = Some(menu_key.clone());
                            cx.notify();
                        } else {
                            this.attach_files_for_target(attach_target.clone(), cx);
                        }
                    }),
                )
                .into_any_element()
            }
            ComposerItem::SendModeToggle => {
                if !choosing_mode {
                    return None;
                }
                let is_steer = app.send_mode_for(key) != "queue";
                if phone {
                    let key = key.to_string();
                    let (symbol, label) = if is_steer { ("corner-up-right", &labels.steer) } else { ("list-plus", &labels.queue) };
                    let chip = div()
                        .id(SharedString::from(format!("mode-{key}")))
                        .flex_none()
                        .w(px(MODE_CHIP_WIDTH))
                        .h(px(32.0))
                        .rounded_full()
                        .bg(t.canvas)
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(5.0))
                        .text_size(t.font(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .on_pick(cx.listener({
                            let key = key.clone();
                            move |this, _, _, cx| {
                                this.set_send_mode_for(&key, if is_steer { "queue" } else { "steer" });
                                cx.notify();
                            }
                        }))
                        .child(icon(symbol, 16.0, t.accent))
                        .child(label.to_string());
                    return Some(fade_in(chip, SharedString::from(format!("mode-in-{key}"))));
                }
                let choice = |mode: &'static str, picked: bool, label: String, hint: String| {
                    let key = key.to_string();
                    div()
                        .id(SharedString::from(format!("mode-{mode}-{key}")))
                        .tip(hint, t)
                        .rounded_full()
                        .px(px(10.0))
                        .py(px(4.0))
                        .font_weight(FontWeight::MEDIUM)
                        .map(|s| {
                            if picked {
                                s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                            } else {
                                s.text_color(t.text_muted).hover(|h| h.bg(t.hover_overlay()))
                            }
                        })
                        .on_pick(cx.listener(move |this, _, _, cx| {
                            this.set_send_mode_for(&key, mode);
                            cx.notify();
                        }))
                        .child(label)
                };
                let toggle = div()
                    .flex_none()
                    .p(px(2.0))
                    .rounded_full()
                    .bg(t.canvas)
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .text_size(px(style.send_mode_font_size))
                    .child(choice("steer", is_steer, labels.steer.to_string(), labels.steer_hint.to_string()))
                    .child(choice("queue", !is_steer, labels.queue.to_string(), labels.queue.to_string()));
                fade_in(toggle, SharedString::from(format!("mode-in-{key}")))
            }
            ComposerItem::ModelPicker => {
                let picker_key = key.to_string();
                let picker_inst = inst_id.clone();
                let model_label = model_label.clone();
                div()
                    .id(SharedString::from(format!("model-picker-{key}")))
                    .min_w_0()
                    .h(px(style.model_picker_height))
                    .px(px(style.model_picker_padding_x))
                    .group(FACE_GROUP)
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(if phone { 3.0 } else { 6.0 }))
                    .when(phone, |s| s.flex_none().justify_center().min_w(px(style.voice_button_size)))
                    .child(face(style.model_picker_height, None, style.model_picker_height, None, t))
                    .tip(labels.choose_model.to_string(), t)
                    .on_tap(cx.listener(move |this, _, _, cx| {
                        if this.model_picker_target.as_deref() == Some(picker_key.as_str()) {
                            this.model_picker_target = None;
                            this.model_picker_open = false;
                        } else {
                            this.model_picker_target = Some(picker_key.clone());
                            this.model_picker_open = true;
                            this.model_search_input.update(cx, |i, cx| i.clear(cx));
                            let has_fav = !this.favorite_models.is_empty();
                            this.model_picker_rail = if has_fav {
                                None
                            } else {
                                picker_inst.clone().or_else(|| this.instances.first().map(|i| i.id.clone()))
                            };
                        }
                        cx.notify();
                    }))
                    .child(app.provider_mark(env_id, driver, badge, 15.0))
                    // A phone shows the name in the sheet this opens.
                    .when(!phone, |s| {
                        s.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(style.model_picker_font_size))
                                .text_color(t.secondary_foreground)
                                .child(SharedString::from(model_label)),
                        )
                    })
                    .when(phone && !(one_row && choosing_mode), |s| s.child(icon("chevron-down", 14.0, t.text_muted)))
                .into_any_element()
            }
            ComposerItem::CancelRecordingButton => {
                if !recording && !failed {
                    return None;
                }
                let size = if phone { style.voice_button_size } else { style.cancel_recording_button_size };
                let cancel = icon_button(
                    SharedString::from(format!("cancel-recording-{key}")),
                    "x",
                    if failed { labels.voice_clear.to_string() } else { labels.voice_cancel.to_string() },
                    size,
                    false,
                    t,
                    cx.listener(move |this, _, _, cx| if failed { this.clear_voice_error(cx) } else { this.cancel_recording(cx) }),
                );
                fade_in(cancel, SharedString::from(format!("cancel-recording-in-{key}")))
            }
            ComposerItem::StopButton => {
                if !is_running || recording {
                    return None;
                }
                let stop_id = target_id_opt.clone();
                let compact_stop = can_send;
                let bg: Rgba = if compact_stop { t.text_muted } else { t.accent };
                let fg: Rgba = if compact_stop { t.canvas } else { t.accent_foreground };
                div()
                    .id(SharedString::from(format!("stop-{key}")))
                    .size(px(style.send_button_size))
                    .flex_none()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.opacity(0.92))
                    .active(|s| s.opacity(0.75))
                    .tip(labels.stop.to_string(), t)
                    .on_felt(Haptic::Medium, cx.listener(move |this, _, _, _| {
                        if let Some(tid) = stop_id.as_deref() {
                            this.stop_thread(tid);
                        }
                    }))
                    .child(if compact_stop || t.style.plain_shapes {
                        div().absolute().inset_0().rounded_full().bg(bg).into_any_element()
                    } else {
                        icon("send-scallop", style.send_button_size, bg)
                            .with_animation(
                                SharedString::from(format!("stop-spin-{key}")),
                                activity_animation(Duration::from_millis(t.motion().loops.stop_button_spin.into())),
                                |el, delta| {
                                    el.with_transformation(Transformation::rotate(
                                        percentage(delta),
                                    ))
                                },
                            )
                            .into_any_element()
                    })
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("stop", style.stop_icon_size, fg)),
                    )
                .into_any_element()
            }
            ComposerItem::VoiceButton => {
                if !supports(Feature::Recording) {
                    return None;
                }
                let size = style.voice_button_size;
                if failed {
                    let retry = div()
                        .id(SharedString::from(format!("voice-retry-{key}")))
                        .flex_none()
                        .h(px(size))
                        .w(px(RETRY_WIDTH))
                        .rounded_full()
                        .bg(t.accent_surface)
                        .text_color(t.accent_surface_foreground)
                        .text_size(t.font(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(5.0))
                        .active(|s| s.opacity(0.72))
                        .on_tap(cx.listener(|this, _, _, cx| this.retry_voice_transcription(cx)))
                        .child(icon("rotate-cw", 14.0, t.accent_surface_foreground))
                        .child(labels.voice_retry.to_string());
                    return Some(fade_in(retry, SharedString::from(format!("voice-retry-in-{key}"))));
                }
                if transcribing {
                    return Some(
                        div()
                            .size(px(size))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(loader(SharedString::from(format!("voice-busy-{key}")), 14.0, t.accent, t))
                            .into_any_element(),
                    );
                }
                let mic_target = target_id_opt.clone();
                let toggle = cx.listener(move |this: &mut TavcodeApp, _: &gpui::ClickEvent, _, cx| {
                    this.handle_mic_click_for_target(mic_target.clone(), cx);
                });
                if recording {
                    let seconds = app.voice_started.map_or(0, |at| at.elapsed().as_secs());
                    let stop = div()
                        .id(SharedString::from(format!("mic-{key}")))
                        .flex_none()
                        .h(px(size))
                        .min_w(px(size))
                        .when(!phone, |s| s.px(px(10.0)))
                        .rounded_full()
                        .bg(alpha(t.error, 0.14))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(5.0))
                        .active(|s| s.opacity(0.72))
                        .tip(labels.voice_stop.to_string(), t)
                        .on_felt(Haptic::Medium, toggle)
                        .child(div().size(px(17.0)).flex().items_center().justify_center().child(
                            div().rounded_full().flex_none().with_animation(
                                SharedString::from(format!("voice-dot-{key}")),
                                activity_animation(Duration::from_millis(1300)),
                                {
                                    let color = t.error;
                                    move |el, phase| {
                                        // A dot with a ring that spreads and fades (`ar-breathe`).
                                        let wave = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
                                        el.p(px(5.0 * wave)).bg(alpha(color, 0.4 * (1.0 - wave))).child(
                                            div().size(px(7.0)).rounded_full().bg(alpha(color, 0.85 + 0.15 * wave)),
                                        )
                                    }
                                },
                            ),
                        ))
                        .when(!phone, |s| {
                            s.child(
                                div()
                                    .text_size(t.font(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.error)
                                    .child(format!("{}:{:02}", seconds / 60, seconds % 60)),
                            )
                        });
                    return Some(fade_in(stop, SharedString::from(format!("voice-stop-in-{key}"))));
                }
                icon_button(
                    SharedString::from(format!("mic-{key}")),
                    "mic",
                    labels.voice_start.to_string(),
                    size,
                    false,
                    t,
                    toggle,
                )
                .into_any_element()
            }
            ComposerItem::SendButton => {
                if is_running && !can_send {
                    return None;
                }
                let send_target = target_id_opt.clone();
                let env_opt = thread
                    .map(|thr| thr.environment_id.as_str())
                    .or_else(|| app.draft_env());
                let scheduled_send = app.will_schedule_send(thread, inst_id.as_deref(), env_opt);
                let bg: gpui::Hsla = if can_send {
                    t.accent.into()
                } else {
                    alpha(t.text, 0.14)
                };
                let fg = if can_send {
                    t.accent_foreground
                } else {
                    t.text_muted
                };
                let inp_send = input.clone();
                div()
                    .id(SharedString::from(format!("send-{key}")))
                    .size(px(style.send_button_size))
                    .flex_none()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(can_send, |s| {
                        s.hover(|h| h.opacity(0.92)).active(|h| h.opacity(0.75))
                    })
                    .tip(if scheduled_send { labels.send_scheduled.to_string() } else { labels.send.to_string() }, t)
                    .on_tap(cx.listener(move |this, _, window, cx| {
                        if !can_send || inp_send.read(cx).submit_blocked_by_ime() {
                            return;
                        }
                        let txt = inp_send.read(cx).text().trim().to_string();
                        feel(Haptic::Medium);
                        this.send_message_for_thread(send_target.clone(), txt, cx);
                        if this.phone.active() {
                            window.blur(cx);
                        }
                    }))
                    .child(if t.style.plain_shapes {
                        div().absolute().inset_0().rounded_full().bg(bg).into_any_element()
                    } else {
                        icon("send-scallop", style.send_button_size, bg).into_any_element()
                    })
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(if scheduled_send { "clock-3" } else { "arrow-up" }, style.send_icon_size, fg)),
                    )
                .into_any_element()
            }
        })
    };
    let parts = |items: &[ComposerItem]| -> Vec<AnyElement> { items.iter().filter_map(|item| part(*item)).collect() };
    let status = parts(&layout.status);
    let content = parts(&layout.content);
    let mut leading = parts(&layout.leading);
    let trailing = parts(&layout.trailing);

    let form = div()
        .id(SharedString::from(format!("composer-drop-{key}")))
        .w_full()
        .map(|el| {
            let radius = t.radius(style.radius);
            if t.style.outlined_composer {
                el.smooth_bordered(radius, t.canvas, t.border)
            } else {
                el.smooth(radius, t.message_surface)
            }
        })
        .on_drop::<ExternalPaths>(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
            this.upload_local_paths_for_target(drop_target.clone(), paths.paths().to_vec(), cx);
        }))
        // Its buttons act on what is being typed, so a tap on them leaves the keyboard up.
        .when(phone, |el| el.on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default()))
        .flex();
    if one_row {
        // The attachment button stays in front of the text; everything else follows it.
        let rest = leading.split_off(leading.len().min(1));
        return form
            .items_center()
            .gap(px(style.controls_gap))
            .px(px(style.controls_padding))
            .py(px(style.controls_padding))
            .children(leading)
            .children(content)
            .children(rest)
            .children(trailing)
            .child(tap_while_gliding());
    }
    form
        .min_h(px(style.min_height))
        .flex_col()
        .justify_between()
        .children(status)
        .children(content)
        .child(
            div()
                .px(px(style.controls_padding))
                .pb(px(style.controls_padding))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(style.controls_gap))
                .child(div().min_w_0().flex().items_center().gap(px(style.leading_gap)).children(leading))
                .child(div().min_w_0().flex().items_center().gap(px(style.trailing_gap)).children(trailing)),
        )
        .child(tap_while_gliding())
}

/// Space around the accounts beside the models.
const RAIL_PADDING: f32 = 5.0;

impl TavcodeApp {
    /// Closes the menu of an option in the model picker. `false` when none is open.
    pub(super) fn close_model_select(&mut self) -> bool {
        let open = self.modal_state.open_select.is_some_and(|id| id == THINKING_SELECT || id == ACCESS_SELECT);
        if open {
            self.modal_state.open_select = None;
        }
        open
    }
}


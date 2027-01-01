//! Shared message composer, model picker,
//! and slash/`@` autocomplete.
//!
//! Explicitly targets `Option<&Thread>` (`Some(thread)` or `None` for new chat),
//! so split panes and subagent drawers share one implementation without ever misrouting sends.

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
use tavcode_ui_bundle::ComposerItem;

/// Space beside the text of a reply box that is one row.
const ONE_ROW_PADDING: f32 = 6.0;
const SLASH_COMMANDS: &[(&str, &str, bool)] = &[
    ("attach", "加入附件", false),
    ("new", "開新對話", true),
    ("tasks", "背景作業", true),
    ("agents", "子代理", true),
    ("diff", "檢視變更", true),
    ("files", "瀏覽檔案", true),
];

#[derive(Clone, Debug)]
struct SlashCommand {
    name: String,
    description: String,
    local: bool,
}

const THINKING_SELECT: &str = "model-thinking";
const ACCESS_SELECT: &str = "model-access";
const RUNTIME_MODES: [RuntimeMode; 4] =
    [RuntimeMode::FullAccess, RuntimeMode::Auto, RuntimeMode::AutoAcceptEdits, RuntimeMode::ApprovalRequired];

/// Width of the button that retries a failed transcription.
const RETRY_WIDTH: f32 = 66.0;

fn announcement<'a>(events: &'a [ThreadEvent], thread: &Thread) -> Option<&'a [Value]> {
    let event = events.iter().rev().find(|e| {
        e.kind == "status_change" && e.payload.get("status").and_then(Value::as_str) == Some("commands")
    })?;
    match event.payload.get("providerInstanceId") {
        Some(id) if id != &thread.provider_instance_id => return None,
        // Older native daemons omitted the account. Switching accounts clears the session.
        None if thread.acp_session_id.is_none() => return None,
        _ => {}
    }
    Some(event.payload.get("commands")?.as_array()?)
}

fn command_source<'a>(app: &'a TavcodeApp, target: Option<&Thread>) -> &'a [Value] {
    let menu = |thr: &Thread| announcement(app.events_by_thread.get(&thr.id)?, thr);
    if let Some(thr) = target {
        return menu(thr).unwrap_or_default();
    }
    let env = app.draft_env();
    let provider = app.selected_provider_instance_id.as_ref();
    app.threads.iter()
        .filter(|thr| thr.cwd == app.new_thread_cwd && thr.worktree_path.is_none()
            && Some(thr.environment_id.as_str()) == env && Some(&thr.provider_instance_id) == provider)
        .filter_map(|thr| menu(thr).map(|items| (&thr.updated_at, items)))
        .max_by_key(|(time, _)| *time)
        .map(|(_, items)| items)
        .unwrap_or_default()
}

fn matching_commands(source: &[Value], in_thread: bool, query: &str) -> Vec<SlashCommand> {
    let query = query.to_lowercase();
    let mut seen = std::collections::HashSet::new();
    let mut names = Vec::new();
    let mut descriptions = Vec::new();
    let mut add = |name: &str, description: String, local: bool| {
        let key = name.to_lowercase();
        if !seen.insert(key.clone()) { return; }
        let cmd = SlashCommand { name: name.to_owned(), description, local };
        if key == query {
            names.insert(0, cmd);
        } else if key.starts_with(&query) {
            names.push(cmd);
        } else if cmd.description.to_lowercase().contains(&query) {
            descriptions.push(cmd);
        }
    };
    for item in source {
        let Some(name) = item["name"].as_str() else { continue };
        if name.is_empty() || name.contains('/') || name.contains(char::is_whitespace) { continue; }
        let desc = [item["description"].as_str(), item["input"]["hint"].as_str()]
            .into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        add(name, desc, false);
    }
    for &(name, description, thread_only) in SLASH_COMMANDS {
        if in_thread || !thread_only {
            add(name, description.to_owned(), true);
        }
    }
    if names.is_empty() { descriptions } else { names }
}

#[derive(Clone)]
enum AutocompleteKind {
    Slash(Vec<SlashCommand>),
    Mention {
        start: usize,
        end: usize,
        matches: Vec<Thread>,
    },
}

fn detect_autocomplete(
    app: &TavcodeApp,
    target_thread: Option<&Thread>,
    text: &str,
    cursor: usize,
) -> Option<AutocompleteKind> {
    if app.autocomplete_dismissed {
        return None;
    }
    // 1. Slash command when whole text is `/token`
    if let Some(rest) = text.strip_prefix('/') {
        if !rest.contains(char::is_whitespace) && !rest.contains('/') {
            let items = matching_commands(command_source(app, target_thread), target_thread.is_some(), rest);
            if !items.is_empty() {
                return Some(AutocompleteKind::Slash(items));
            }
        }
    }

    // 2. `@` thread mention before cursor
    let safe_cursor = cursor.min(text.len());
    let before = text.get(..safe_cursor)?;
    if let Some(at_pos) = before.rfind('@') {
        let boundary_ok = at_pos == 0 || before[..at_pos].ends_with(char::is_whitespace);
        let query = &before[at_pos + 1..];
        if boundary_ok && !query.contains(char::is_whitespace) {
            let q = query.to_ascii_lowercase();
            let matches: Vec<Thread> = app
                .threads
                .iter()
                .filter(|thr| {
                    q.is_empty()
                        || thr.id.to_ascii_lowercase().contains(&q)
                        || thr.title.to_ascii_lowercase().contains(&q)
                        || thr
                            .project_name
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(&q)
                        || thr
                            .branch
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(&q)
                })
                .take(8)
                .cloned()
                .collect();
            if !matches.is_empty() {
                return Some(AutocompleteKind::Mention {
                    start: at_pos,
                    end: safe_cursor,
                    matches,
                });
            }
        }
    }
    None
}

impl TavcodeApp {
    pub fn handle_composer_menu_key(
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
    let snap = app.dynamic_ui.snapshot();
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
        .when_some(app.sending.get(&key).filter(|m| !m.echoed && thread.is_some()), |el, message| {
            let bubble = div().w_full().flex().justify_end().pb(px(10.0)).child(
                div().max_w(gpui::relative(0.87)).min_w_0()
                    .smooth(t.card_radius(), t.message_surface)
                    .p(px(t.ui.tokens.spacing.lg)).text_color(t.message_foreground)
                    .text_size(t.font(15.0)).line_height(px(22.0))
                    .child(div().max_h(px(110.0)).overflow_hidden().child(message.preview.clone()))
            ).into_any_element();
            el.child(if cx.reduce_motion() {
                bubble
            } else {
                super::messages::message_in(message.started, 0, bubble)
            })
        })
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
    let title = app.dynamic_ui.snapshot().text.composer.attach.to_string();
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
    let snap = app.dynamic_ui.snapshot();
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
                        .rounded(px(t.pill_radius(32.0)))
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
                let mode_radius = t.pill_radius(style.send_mode_font_size * 1.6 + 12.0);
                let choice = |mode: &'static str, picked: bool, label: String, hint: String| {
                    let key = key.to_string();
                    div()
                        .id(SharedString::from(format!("mode-{mode}-{key}")))
                        .tip(hint, t)
                        .rounded(px(t.nested_radius(mode_radius, 2.0)))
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
                    .rounded(px(mode_radius))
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
                    .child(face(style.model_picker_height, None, t.pill_radius(style.model_picker_height), None, t))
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
                        .rounded(px(t.pill_radius(size)))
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
                        .rounded(px(t.pill_radius(size)))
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

fn render_model_picker_popover(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    pane_width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let target_tid = thread.map(|thr| thr.id.clone());
    let (cur_inst_id, cur_model, cur_thinking, cur_mode) = if let Some(thr) = thread {
        (
            thr.provider_instance_id.clone(),
            thr.model.clone(),
            thr.thinking_level,
            thr.runtime_mode,
        )
    } else {
        (
            app.selected_provider_instance_id.clone().unwrap_or_default(),
            app.selected_model.clone(),
            app.selected_thinking,
            app.selected_runtime_mode,
        )
    };

    let env_id = thread
        .map(|thr| thr.environment_id.clone())
        .or_else(|| app.draft_env().map(str::to_string));
    let providers: Vec<ProviderInstance> = app
        .instances_for(env_id.as_deref())
        .iter()
        .filter(|i| i.enabled)
        .cloned()
        .collect();
    let rail = app.model_picker_rail.clone();
    let query = app.model_search_input.read(cx).text().trim().to_lowercase();

    let rows: Vec<(ProviderInstance, ProviderModelInfo, String)> = providers
        .iter()
        .flat_map(|inst| {
            inst.models
                .clone()
                .unwrap_or_default()
                .into_iter()
                .map(|m| {
                    let key = format!("{}:{}", inst.id, m.id);
                    (inst.clone(), m, key)
                })
        })
        .filter(|(inst, m, key)| {
            let rail_ok = match &rail {
                Some(r) => inst.id == *r,
                None => app.favorite_models.contains(key),
            };
            let q_ok = query.is_empty()
                || m.label.to_lowercase().contains(&query)
                || m.id.to_lowercase().contains(&query);
            rail_ok && q_ok
        })
        .collect();

    let selected_info = providers
        .iter()
        .find(|i| i.id == cur_inst_id)
        .and_then(|i| i.models.as_ref())
        .and_then(|ms| ms.iter().find(|m| m.id == cur_model))
        .cloned();
    let thinking_levels = selected_info
        .as_ref()
        .and_then(|m| m.thinking_levels.clone())
        .unwrap_or_else(|| {
            vec![
                ThinkingLevel::Low,
                ThinkingLevel::Medium,
                ThinkingLevel::High,
                ThinkingLevel::Xhigh,
            ]
        });

    let manage_env = env_id.clone();
    let style = t.ui.components.model_picker.get(app.size_class);
    let composer = t.ui.components.composer.get(app.size_class);
    let phone = app.phone.active();
    let gap = if pane_width < composer.narrow_below { composer.outer_padding_x_narrow } else { composer.outer_padding_x };
    let room = pane_width - gap * 2.0;
    let narrow = room < style.width + 44.0;
    let width = if narrow { room.max(280.0) } else { style.width };
    let font = px(style.font_size);
    let mark_size = if phone { 20.0 } else { 17.0 };

    let account = rail.as_ref().and_then(|id| providers.iter().find(|i| i.id == *id));
    let title = account.map_or_else(|| t.ui.text.phone.favorites.to_string(), |i| i.display_name.clone());
    let sheet = SheetHandle::default();
    let manage_sheet = sheet.clone();
    let rail_button = |id: gpui::ElementId, picked: bool, name: String| {
        div()
            .id(id)
            .w_full()
            .h(px(style.rail_row_height))
            .flex_none()
            .rounded(px(t.nested_radius(t.radius(style.radius), RAIL_PADDING)))
            .flex()
            .items_center()
            .justify_center()
            .map(|s| if picked { s.bg(t.accent_surface) } else { s.hover(|h| h.bg(t.hover_overlay())) })
            .active(|s| s.opacity(0.72))
            .tip(name, t)
    };
    let rail_color = |picked: bool| if picked { t.accent_surface_foreground } else { t.text_muted };

    let option_row = |label: &'static str, select: AnyElement| {
        div()
            .h(px(style.rail_row_height))
            .pl(px(12.0))
            .pr(px(4.0))
            .flex()
            .items_center()
            .justify_between()
            .text_size(font)
            .child(label)
            .child(select)
    };
    let level_target = target_tid.clone();
    let mode_target = target_tid.clone();
    let level_choices = thinking_levels.clone();
    let options = div()
        .flex_none()
        .mt(px(6.0))
        .rounded(px(t.radius(style.row_radius)))
        .bg(if phone { t.muted } else { t.canvas })
        .when(!thinking_levels.is_empty(), |el| {
            let select = render_select(
                app,
                THINKING_SELECT,
                thinking_levels.iter().map(|level| SelectOption::new(level.label(), level.label())).collect(),
                cur_thinking.label(),
                SelectLook::Row,
                t,
                cx,
                move |this, picked, cx| {
                    if let Some(level) = level_choices.iter().find(|level| level.label() == picked) {
                        this.update_thread_model(level_target.as_deref(), None, None, Some(*level), None, cx);
                    }
                },
            );
            el.child(option_row("思考程度", select.into_any_element()))
                .child(div().h(px(1.0)).ml(px(12.0)).bg(t.border))
        })
        .child({
            let select = render_select(
                app,
                ACCESS_SELECT,
                RUNTIME_MODES.iter().map(|mode| SelectOption::new(mode.label(), mode.label())).collect(),
                cur_mode.label(),
                SelectLook::Row,
                t,
                cx,
                move |this, picked, cx| {
                    if let Some(mode) = RUNTIME_MODES.iter().find(|mode| mode.label() == picked) {
                        this.update_thread_model(mode_target.as_deref(), None, None, None, Some(*mode), cx);
                    }
                },
            );
            option_row("存取權限", select.into_any_element())
        });

    let content = div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                // Favorites, accounts and the way to their settings, as icons.
                .child(
                    div()
                        .w(px(style.rail_width))
                        .flex_none()
                        .p(px(RAIL_PADDING))
                        .border_r_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            crate::ui::bounce::bouncy_box("mp-rail-bounce", div()
                                .id("mp-rail-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(3.0)))
                                .child(
                                    rail_button("mp-rail-fav".into(), rail.is_none(), t.ui.text.phone.favorites.to_string())
                                        .on_pick(cx.listener(|this, _, _, cx| {
                                            this.model_picker_rail = None;
                                            cx.notify();
                                        }))
                                        .child(icon("star-filled", mark_size, rail_color(rail.is_none()))),
                                )
                                .children(providers.iter().enumerate().map(|(i, inst)| {
                                    let id = inst.id.clone();
                                    rail_button(("mp-inst", i).into(), rail.as_deref() == Some(inst.id.as_str()), inst.display_name.clone())
                                        .on_pick(cx.listener(move |this, _, _, cx| {
                                            this.model_picker_rail = Some(id.clone());
                                            cx.notify();
                                        }))
                                        .child(app.provider_mark(env_id.as_deref(), inst.driver, &inst.badge, mark_size))
                                })),
                        )
                        .child(
                            rail_button("mp-manage".into(), false, "管理供應商".into())
                                .on_tap(cx.listener(move |this, _, window, cx| {
                                    this.dismiss(&manage_sheet, close_model_picker, window);
                                    this.open_settings(SettingsSection::Providers, cx);
                                    if let Some(id) = &manage_env {
                                        crate::ui::modals::settings::providers::select_provider_device(this, id.clone(), cx);
                                    }
                                    cx.notify();
                                }))
                                .child(icon("settings", mark_size, t.text_muted)),
                        ),
                )
                // Models of the picked account, and how they run.
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(8.0))
                        .pb(px(6.0))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(px(34.0))
                                .flex_none()
                                .pl(px(6.0))
                                .flex()
                                .items_center()
                                .text_size(px(t.ui.tokens.typography.styles.label.size))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_muted)
                                .child(div().flex_1().min_w_0().truncate().child(title))
                                .when_some(rail.clone(), |el, id| {
                                    let busy = app.discovering_models.is_some();
                                    let refresh_env = env_id.clone();
                                    el.child(
                                        icon_button(
                                            "mp-refresh",
                                            "rotate-cw",
                                            "重新整理模型",
                                            if phone { 34.0 } else { 26.0 },
                                            false,
                                            t,
                                            cx.listener(move |this, _, _, cx| {
                                                this.refresh_models(id.clone(), refresh_env.as_deref(), cx);
                                            }),
                                        )
                                        .when(busy, |s| s.opacity(0.5)),
                                    )
                                }),
                        )
                        .child(bouncy_area(
                            "mp-model-bounce",
                            div()
                                .id("mp-model-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .when(rows.is_empty(), |el| {
                                    let empty_msg = if providers.is_empty() {
                                        "請先到「管理」新增或啟用供應商"
                                    } else if !query.is_empty() {
                                        "查無模型"
                                    } else if app.discovering_models.is_some() {
                                        "讀取模型中…"
                                    } else if rail.is_some() {
                                        "尚未取得模型"
                                    } else {
                                        "尚未收藏模型"
                                    };
                                    el.child(
                                        div()
                                            .py(px(24.0))
                                            .flex()
                                            .justify_center()
                                            .text_size(font)
                                            .text_color(t.text_muted)
                                            .child(empty_msg),
                                    )
                                })
                                .children(rows.into_iter().enumerate().map(|(i, (inst, m, key))| {
                                    let is_cur = inst.id == cur_inst_id && m.id == cur_model;
                                    let is_fav = app.favorite_models.contains(&key);
                                    let iid = inst.id.clone();
                                    let mid = m.id.clone();
                                    let tid = target_tid.clone();
                                    let fav_key = key.clone();
                                    let row_sheet = sheet.clone();
                                    let has_levels = m.thinking_levels.as_ref().is_some_and(|l| !l.is_empty());
                                    let next_think = m.default_thinking_level;
                                    div()
                                        .w_full()
                                        .h(px(style.row_height))
                                        .px(px(6.0))
                                        .rounded(px(t.radius(style.row_radius)))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .text_size(font)
                                        .map(|s| {
                                            if is_cur {
                                                s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                            } else {
                                                s.hover(|h| h.bg(t.hover_overlay()))
                                            }
                                        })
                                        .child(
                                            div()
                                                .id(("mp-model", i))
                                                .flex_1()
                                                .min_w_0()
                                                .h_full()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .on_pick(cx.listener(move |this, _, window, cx| {
                                                    this.update_thread_model(
                                                        tid.as_deref(),
                                                        Some(iid.clone()),
                                                        Some(mid.clone()),
                                                        next_think,
                                                        None,
                                                        cx,
                                                    );
                                                    if !has_levels {
                                                        this.dismiss(&row_sheet, close_model_picker, window);
                                                    }
                                                }))
                                                .when(rail.is_none(), |s| {
                                                    s.child(
                                                        // One width, so names line up with and without a badge.
                                                        div().w(px(36.0)).flex_none().flex().child(
                                                            app.provider_mark(env_id.as_deref(), inst.driver, &inst.badge, 16.0),
                                                        ),
                                                    )
                                                })
                                                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(m.label)))
                                                .when(is_cur, |s| s.child(icon("check", 14.0, t.accent_surface_foreground))),
                                        )
                                        .child(
                                            div()
                                                .id(("mp-fav", i))
                                                .group(FACE_GROUP)
                                                .relative()
                                                .size(px((style.row_height - 6.0).max(22.0)))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(face(style.row_height - 6.0, Some(style.row_height - 6.0), style.row_height, None, t))
                                                .on_tap(cx.listener(move |this, _, _, cx| {
                                                    if !this.favorite_models.remove(&fav_key) {
                                                        this.favorite_models.insert(fav_key.clone());
                                                    }
                                                    this.save_ui_state_soon(cx);
                                                    cx.notify();
                                                }))
                                                .child(icon(
                                                    if is_fav { "star-filled" } else { "star" },
                                                    if phone { 15.0 } else { 13.0 },
                                                    if is_fav {
                                                        gpui::Hsla::from(t.accent)
                                                    } else {
                                                        alpha(t.text_muted, 0.55)
                                                    },
                                                )),
                                        )
                                })),
                        ))
                        .child(options),
                ),
        )
        .child(
            div()
                .flex_none()
                .p(px(8.0))
                .border_t_1()
                .border_color(t.border)
                .child(
                    div()
                        .h(px(style.search_height))
                        .px(px(14.0))
                        .rounded(px(t.control_radius()))
                        .bg(if phone { t.muted } else { t.canvas })
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(style.font_size.max(13.0)))
                        .child(icon("search", 16.0, t.text_muted))
                        .child(div().flex_1().min_w_0().child(app.model_search_input.clone())),
                ),
        );

    if phone {
        let look = &t.ui.components.phone;
        // With the keyboard up a share of what is left would be too little for the list.
        let height = (app.usable_height * look.model_sheet_share).max(480.0).min(look.model_sheet_max_height);
        let close = cx.listener(|this: &mut TavcodeApp, _: &(), _, cx| {
            close_model_picker(this);
            cx.notify();
        });
        return Sheet::new("model-sheet", sheet.clone(), t, move |window, cx| close(&(), window, cx))
            .height(SheetHeight::Fixed(height))
            .child(content)
            .into_any_element();
    }
    let picker = popup("model-picker-popover", t)
        .p_0()
        .gap_0()
        .absolute()
        .bottom(px(54.0))
        .right(px(if narrow { 0.0 } else { 44.0 }))
        .w(px(width))
        .h(px(style.height))
        .max_h(px((app.usable_height - 180.0).max(200.0)))
        .rounded(px(t.radius(style.radius)))
        .bg(t.color(style.background))
        .border_1()
        .border_color(t.border)
        .overflow_hidden()
        .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
            if this.close_model_select() {
                cx.notify();
            }
        }))
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            close_model_picker(this);
            cx.notify();
        }))
        .child(content);
    fade_in(picker, "model-picker-in")
}

fn close_model_picker(app: &mut TavcodeApp) {
    app.model_picker_open = false;
    app.model_picker_target = None;
    app.close_model_select();
}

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

fn render_composer_autocomplete(
    app: &TavcodeApp,
    target_thread_id: Option<&str>,
    kind: AutocompleteKind,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let tid_owned = target_thread_id.map(str::to_string);
    let menu = match kind {
        AutocompleteKind::Slash(commands) => {
            let selected = app.autocomplete_index.min(commands.len().saturating_sub(1));
            crate::ui::bounce::bouncy_box("slash-bounce", popup("slash-autocomplete", t)
                .absolute()
                .bottom(gpui::relative(1.0))
                .mb(px(8.0))
                .left(px(8.0))
                .right(px(8.0))
                .max_h(px(244.0))
                .overflow_y_scroll()
                .border_1()
                .border_color(t.border)).track(&app.autocomplete_scroll)
                .children(commands.into_iter().enumerate().map(|(i, command)| {
                    let tid_c = tid_owned.clone();
                    let name = format!("/{}", command.name);
                    let desc = command.description.clone();
                    popup_row(("slash-cmd", i), i == selected, t, cx.listener(move |this, _, window, cx| {
                        this.run_slash_command(tid_c.as_deref(), &command, cx);
                        if !command.local {
                            window.focus(&this.composer_input_for(tid_c.as_deref(), cx).focus_handle(cx), cx);
                        }
                    }))
                    .flex_none()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(t.font(13.0))
                            .max_w(gpui::relative(0.6)).truncate().child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.font(13.0))
                            .text_color(t.text_muted)
                            .child(desc),
                    )
                }))
        }
        AutocompleteKind::Mention { start, end, matches } => {
            let selected = app.autocomplete_index.min(matches.len().saturating_sub(1));
            crate::ui::bounce::bouncy_box("mention-bounce", popup("mention-autocomplete", t)
                .absolute()
                .bottom(gpui::relative(1.0))
                .mb(px(8.0))
                .left(px(8.0))
                .right(px(8.0))
                .border_1()
                .border_color(t.border))
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(4.0))
                        .text_size(t.font(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_muted)
                        .child("引用對話（Enter 插入）"),
                )
                .children(matches.into_iter().enumerate().map(|(i, thr)| {
                    let tid_c = tid_owned.clone();
                    let mention_id = thr.id.clone();
                    popup_row(("mention-thr", i), i == selected, t, cx.listener(move |this, _, _, cx| {
                        let inp = this.composer_input_for(tid_c.as_deref(), cx);
                        let rep = format!("@{mention_id} ");
                        inp.update(cx, |inp, cx| inp.replace(start..end, &rep, cx));
                        this.autocomplete_index = 0;
                        cx.notify();
                    }))
                    .text_size(t.font(13.0))
                    .child(app.provider_mark(Some(&thr.environment_id), thr.provider_driver, &thr.provider_badge, 13.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(SharedString::from(if thr.title.is_empty() { thr.id.clone() } else { thr.title })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(t.font(11.0))
                            .text_color(t.text_muted)
                            .child(SharedString::from(thr.id)),
                    )
                }))
        }
    };
    fade_in(menu, "autocomplete-in")
}

#[cfg(test)]
mod command_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn provider_commands_win_and_names_outrank_description_matches() {
        let source = [
            json!({"name":"compact","description":"summarize","input":{"hint":"topic"}}),
            json!({"name":"com"}), json!({"name":"COM"}), json!({"name":"tasks"}),
            json!({"name":"bad cmd"}), json!({"name":"path/to"}), json!({"name":"x","description":"commands"}),
        ];
        let commands = matching_commands(&source, true, "COM");
        assert_eq!(commands.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["com", "compact"]);
        assert_eq!(matching_commands(&source, true, "topic")[0].name, "compact");
        let all = matching_commands(&source, true, "");
        assert_eq!(all.len(), 9);
        assert!(!all.iter().find(|c| c.name == "tasks").unwrap().local);
        assert_eq!(matching_commands(&[], false, "").len(), 1);
    }

    #[test]
    fn history_preserves_out_of_page_commands_and_rejects_stale_accounts() {
        let mut thread: Thread = serde_json::from_value(json!({
            "id":"one","title":"test","providerInstanceId":"a","providerDriver":"claude","environmentId":"local",
        })).unwrap();
        let page: crate::protocol::HistoryPageResponse = serde_json::from_value(json!({
            "events":[], "commands":{"id":"menu","threadId":"one","kind":"status_change",
                "payload":{"status":"commands","commands":[{"name":"goal"}]}}
        })).unwrap();
        let mut events = vec![page.commands.unwrap()];
        assert!(announcement(&events, &thread).is_none());
        thread.acp_session_id = Some("session".into());
        assert_eq!(announcement(&events, &thread).unwrap()[0]["name"], "goal");
        events[0].payload.insert("providerInstanceId".into(), json!("b"));
        assert!(announcement(&events, &thread).is_none());
    }
}

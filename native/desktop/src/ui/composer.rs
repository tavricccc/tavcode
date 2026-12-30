//! Shared message composer, Mochi pet mascot, 3-column model picker,
//! slash/`@` autocomplete, and auto-resume card.
//!
//! Explicitly targets `Option<&Thread>` (`Some(thread)` or `None` for new chat),
//! so split panes and subagent drawers share one implementation without ever misrouting sends.

use crate::protocol::{DriverKind, ProviderInstance, ProviderModelInfo, RuntimeMode, ThinkingLevel, Thread, ThreadStatus};
use crate::text_input::MenuKey;
use crate::protocol::ThreadEvent;
use serde_json::Value;
use crate::theme::ThemeTokens;
use crate::ui::parts::{TooltipExt, activity_animation, alpha, icon, icon_button, loader, mix, popup, popup_row};
use crate::ui::{ActiveModal, SettingsSection, SurfaceTab, TavcodeApp, composer_key};
use gpui::{
    Animation, AnimationExt, AnyElement, Context, ExternalPaths, Focusable, FontWeight, PathBuilder, Rgba,
    SharedString, Transformation, canvas, deferred, div, percentage, point, prelude::*, px, rgb,
};
use std::time::Duration;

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
    let pad_x = if pane_width < 610.0 { 13.0 } else { 27.0 };
    div()
        .flex_none()
        .w_full()
        .px(px(pad_x))
        .pt(px(4.0))
        .pb(px(20.0))
        .child(
            div()
                .w_full()
                .max_w(px(720.0))
                .mx_auto()
                .relative()
                .child(render_composer_box_with_pet(app, thread, pane_width, t, cx)),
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

/// Composer card plus the theme-reactive Mochi pet sitting on its top-right rim.
pub fn render_composer_box_with_pet(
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
    input.update(cx, |i, _| i.set_menu_open(menu_open));

    div()
        .w_full()
        .relative()
        .child(render_mochi_pet(SharedString::from(format!("mochi-{key}")), is_running, app))
        .child(render_auto_resume_card(app, thread, t, cx))
        .child(render_composer_box(app, thread, &key, input, &text, is_running, t, cx))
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

/// Pure vector Mochi pet matching `apps/web/src/workspace.css` `[data-chat-composer-form]::before/::after`.
fn render_mochi_pet(id: SharedString, running: bool, app: &TavcodeApp) -> impl IntoElement + use<> {
    let t = app.custom_themes.iter().find(|(id, _)| id == &app.theme_id)
        .map(|(id, theme)| ThemeTokens::from_theme_json(id, theme, false))
        .unwrap_or_else(|| ThemeTokens::builtin(&app.theme_id, false));
    let body_mid = t.accent_surface;
    let body_hi = mix(body_mid, rgb(0xFFFFFF), 0.78);
    let body_edge = mix(body_mid, t.accent, 0.66);
    let eye_color = t.accent_surface_foreground;
    let shadow_color = alpha(rgb(0x432064), 0.12);
    // A single idle greeting avoids redrawing the whole workspace at display refresh rate.
    let motion = if running {
        activity_animation(Duration::from_millis(1600))
    } else {
        Animation::new(Duration::from_millis(1100)).with_max_fps(24.0)
    };

    div()
        .absolute()
        .top(px(-31.0))
        .right(px(38.0))
        .w(px(46.0))
        .h(px(32.0))
        .with_animation(id, motion, move |el, delta| {
            let phase = (delta * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            let (dy, sx, sy) = if running {
                let hop = if delta < 0.36 {
                    ((delta / 0.36) * std::f32::consts::PI).sin()
                } else {
                    0.0
                };
                (-3.5 * hop, 1.0 - 0.04 * hop, 1.0 + 0.08 * hop)
            } else {
                (-1.0 * phase, 1.0 - 0.03 * phase, 1.0 + 0.06 * phase)
            };
            // Brief natural blink near the end of the cycle
            let eye_scale_y = if !running && delta > 0.84 && delta < 0.89 {
                0.15
            } else {
                1.0
            };

            el.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let w = f32::from(bounds.size.width);
                        let h = f32::from(bounds.size.height);
                        let ox = f32::from(bounds.origin.x);
                        let oy = f32::from(bounds.origin.y) + dy;

                        // Helper to build the asymmetric mochi dome:
                        // CSS border-radius: 50% 50% 32% 32% / 73% 73% 27% 27%
                        let build_dome = |inset_x: f32, inset_y: f32, shift_x: f32, shift_y: f32| {
                            let cx = ox + w * 0.5 + shift_x;
                            let cy = oy + h * 0.59 + shift_y;
                            let rw = (w * 0.5 - inset_x).max(1.0) * sx;
                            let rh_top = (h * 0.66 - inset_y).max(1.0) * sy;
                            let rh_bot = (h * 0.34 - inset_y * 0.6).max(1.0) * sy;
                            let mut path = PathBuilder::fill();
                            let steps = 56;
                            for i in 0..steps {
                                let a = std::f32::consts::TAU * i as f32 / steps as f32;
                                let (sa, ca) = a.sin_cos();
                                // Slightly wider/flatter bottom cheeks like a mochi sitting on the composer
                                let (px_x, px_y) = if sa < 0.0 {
                                    // Top half dome
                                    (cx + ca * rw, cy + sa * rh_top)
                                } else {
                                    // Bottom cushion (squircle-like)
                                    let sq = ca.abs().powf(0.82).copysign(ca);
                                    let sy_b = sa.powf(0.75);
                                    (cx + sq * rw * 0.99, cy + sy_b * rh_bot)
                                };
                                let pt = point(px(px_x), px(px_y));
                                if i == 0 {
                                    path.move_to(pt);
                                } else {
                                    path.line_to(pt);
                                }
                            }
                            path.close();
                            path.build().ok()
                        };

                        // Soft drop shadow
                        if let Some(p) = build_dome(1.2, 0.8, 0.0, 2.2) {
                            window.paint_path(p, shadow_color);
                        }
                        // Smooth 8-stop radial gradient matching CSS:
                        // radial-gradient(ellipse at 44% 20%, mix(accent_surface, white, 0.78), accent_surface 62%, mix(accent_surface, accent, 0.66))
                        let grad_steps = 8;
                        for step in 0..grad_steps {
                            let frac = step as f32 / (grad_steps - 1) as f32; // 0 = outer edge, 1 = inner highlight
                            let col = if frac < 0.55 {
                                mix(body_mid, body_edge, frac / 0.55)
                            } else {
                                mix(body_hi, body_mid, (frac - 0.55) / 0.45)
                            };
                            let inset_x = frac * (w * 0.28);
                            let inset_y = frac * (h * 0.24);
                            let shift_x = -frac * (w * 0.06);
                            let shift_y = -frac * (h * 0.20);
                            if let Some(p) = build_dome(inset_x, inset_y, shift_x, shift_y) {
                                window.paint_path(p, col);
                            }
                        }

                        // Cute eyes at 36% and 64% x, 59% y
                        for ex_frac in [0.36_f32, 0.64_f32] {
                            let ex = ox + w * ex_frac;
                            let ey = oy + h * 0.59;
                            let rx = 2.15_f32;
                            let ry = (2.65_f32 * eye_scale_y).max(0.5);
                            let mut eye = PathBuilder::fill();
                            let steps = 16;
                            for i in 0..steps {
                                let a = std::f32::consts::TAU * i as f32 / steps as f32;
                                let pt = point(px(ex + a.cos() * rx), px(ey + a.sin() * ry));
                                if i == 0 {
                                    eye.move_to(pt);
                                } else {
                                    eye.line_to(pt);
                                }
                            }
                            eye.close();
                            if let Ok(built) = eye.build() {
                                window.paint_path(built, eye_color);
                            }
                        }
                    },
                )
                .size_full(),
            )
        })
}

fn render_composer_box(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    key: &str,
    input: gpui::Entity<crate::text_input::TextInput>,
    text: &str,
    is_running: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let attachments: Vec<_> = app.attachments_for(key).iter()
        .filter(|(id, file)| !file.mime_type.starts_with("image/") || text.contains(&super::image_marker(*id)))
        .map(|(id, file)| (*id, file.name.clone(), file.path.is_none() && file.data_url.is_none(), file.mime_type.starts_with("image/")))
        .collect();
    let has_text = !text.trim().is_empty();
    let can_send = (has_text || !attachments.is_empty()) && !app.sending.contains(key)
        && !attachments.iter().any(|a| a.2);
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
    let driver = current_inst
        .map(|i| i.driver)
        .or_else(|| thread.map(|thr| thr.provider_driver))
        .unwrap_or(DriverKind::Claude);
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
                    .unwrap_or_else(|| "選擇模型".to_string())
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

    let key_owned = key.to_string();
    let drop_target = target_id_opt.clone();
    let attach_target = target_id_opt.clone();
    let mic_target = target_id_opt.clone();
    let send_target = target_id_opt.clone();
    let stop_tid = target_id_opt.clone();
    let picker_key = key_owned.clone();
    let picker_inst = inst_id.clone();

    div()
        .id(SharedString::from(format!("composer-drop-{key}")))
        .w_full()
        .min_h(px(117.0))
        .rounded(px(t.radius(31.0)))
        .bg(t.message_surface)
        .on_drop::<ExternalPaths>(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
            this.upload_local_paths_for_target(drop_target.clone(), paths.paths().to_vec(), cx);
        }))
        .flex()
        .flex_col()
        .justify_between()
        // Voice status bar
        .when(voice_active, |el| {
            el.child(
                div()
                    .px(px(16.0))
                    .pt(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .text_size(px(12.5))
                    .child(match &app.voice_state {
                        crate::voice::VoiceState::Recording => div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_color(t.error)
                            .child("● 錄音中… 再次點擊麥克風結束並轉寫")
                            .into_any_element(),
                        crate::voice::VoiceState::Transcribing => div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_color(t.accent)
                            .child(loader("voice-transcribing", 13.0, t.accent))
                            .child("語音轉寫中…")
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
                                        div()
                                            .id("btn-voice-retry")
                                            .px(px(10.0))
                                            .py(px(3.0))
                                            .rounded_full()
                                            .bg(t.accent)
                                            .text_color(t.accent_foreground)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.retry_voice_transcription(cx);
                                            }))
                                            .child("重試轉寫"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("btn-voice-clear")
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .bg(t.secondary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_voice_error(cx);
                                        }))
                                        .child("清除"),
                                ),
                        )
                    }),
            )
        })
        // Pending attachment chips
        .when(!attachments.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .px(px(14.0))
                    .pt(px(12.0))
                    .children(attachments.into_iter().enumerate().map(|(i, (aid, name, uploading, image))| {
                        let k = key_owned.clone();
                        let preview_key = k.clone();
                        let label = if image { format!("圖片 {aid}") } else { name };
                        let label = if uploading { format!("{label} · 上傳中") } else { label };
                        div()
                            .h(px(28.0))
                            .pl(px(8.0))
                            .pr(px(6.0))
                            .rounded(px(t.radius(9.0)))
                            .bg(alpha(t.accent, 0.1))
                            .border_1()
                            .border_color(alpha(t.accent, 0.18))
                            .text_color(t.text)
                            .text_size(px(12.5))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(icon(
                                if image { "file-image" } else { crate::icons::file_icon(&label) },
                                13.0,
                                t.accent,
                            ))
                            .child(div().id(("preview-attachment", aid as usize)).max_w(px(180.0)).truncate()
                                .when(image && !uploading, |el| el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                    this.preview_attachment(&preview_key, aid, cx);
                                })))
                                .child(SharedString::from(label)))
                            .child(
                                div()
                                    .id(SharedString::from(format!("att-rm-{k}-{i}")))
                                    .size(px(18.0))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.hover_overlay()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_attachment(&k, aid, cx);
                                    }))
                                    .child(icon("x", 11.0, t.text_muted)),
                            )
                    })),
            )
        })
        // Multiline text editor
        .child(
            div()
                .w_full()
                .px(px(16.0))
                .pt(px(14.0))
                .pb(px(6.0))
                .min_h(px(58.0))
                .text_size(px(14.0))
                .line_height(px(21.7))
                .child(input.clone()),
        )
        // Controls bar (`.controls`)
        .child(
            div()
                .px(px(9.0))
                .pb(px(9.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.0))
                // Left: paperclip + steer/queue toggle while running
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(icon_button(
                            SharedString::from(format!("attach-{key}")),
                            "paperclip",
                            "附加檔案或圖片",
                            28.0,
                            false,
                            t,
                            cx.listener(move |this, _, _, cx| {
                                this.attach_files_for_target(attach_target.clone(), cx);
                            }),
                        ))
                        .when(is_running && can_send, |el| {
                            let is_steer = app.send_mode_for(key) != "queue";
                            let key_steer = key_owned.clone();
                            let key_queue = key_owned.clone();
                            el.child(
                                div()
                                    .p(px(2.0))
                                    .rounded_full()
                                    .bg(t.canvas)
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .text_size(px(11.5))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("mode-steer-{key}")))
                                            .tip("交給代理即時處理，不支援時優先排到下一回合", t)
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded_full()
                                            .cursor_pointer()
                                            .map(|s| {
                                                if is_steer {
                                                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                                } else {
                                                    s.text_color(t.text_muted).hover(|h| h.bg(t.hover_overlay()))
                                                }
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_send_mode_for(&key_steer, "steer");
                                                cx.notify();
                                            }))
                                            .child("即時引導"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("mode-queue-{key}")))
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded_full()
                                            .cursor_pointer()
                                            .map(|s| {
                                                if !is_steer {
                                                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                                } else {
                                                    s.text_color(t.text_muted).hover(|h| h.bg(t.hover_overlay()))
                                                }
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_send_mode_for(&key_queue, "queue");
                                                cx.notify();
                                            }))
                                            .child("排隊"),
                                    ),
                            )
                        }),
                )
                // Right: Model selector + Stop (if running) + Mic + Send
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("model-picker-{key}")))
                                .min_w_0()
                                .h(px(35.0))
                                .px(px(9.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .active(|s| s.opacity(0.72))
                                .tip("選擇模型", t)
                                .on_click(cx.listener(move |this, _, _, cx| {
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
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.5))
                                        .text_color(t.secondary_foreground)
                                        .child(SharedString::from(model_label)),
                                ),
                        )
                        .when(recording, |el| el.child(icon_button(
                            SharedString::from(format!("cancel-recording-{key}")),
                            "x", "取消錄音", 36.0, false, t,
                            cx.listener(|this, _, _, cx| this.cancel_recording(cx)),
                        )))
                        .when(is_running && !recording, |el| {
                            let stop_id = stop_tid.clone();
                            let compact_stop = can_send;
                            let bg: Rgba = if compact_stop { t.text_muted } else { t.accent };
                            let fg: Rgba = if compact_stop { t.canvas } else { t.accent_foreground };
                            el.child(
                                div()
                                    .id(SharedString::from(format!("stop-{key}")))
                                    .size(px(39.0))
                                    .flex_none()
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.92))
                                    .active(|s| s.opacity(0.75))
                                    .tip("停止執行", t)
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        if let Some(tid) = stop_id.as_deref() {
                                            this.stop_thread(tid);
                                        }
                                    }))
                                    .child(if compact_stop {
                                        div().absolute().inset_0().rounded_full().bg(bg).into_any_element()
                                    } else {
                                        icon("send-scallop", 39.0, bg)
                                            .with_animation(
                                                SharedString::from(format!("stop-spin-{key}")),
                                                activity_animation(Duration::from_millis(5500)),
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
                                            .child(icon("stop", 19.0, fg)),
                                    ),
                            )
                        })
                        // Microphone button
                        .child(icon_button(
                            SharedString::from(format!("mic-{key}")),
                            "mic",
                            if voice_active { "結束錄音並轉寫" } else { "語音輸入（Gemini）" },
                            32.0,
                            recording,
                            t,
                            cx.listener(move |this, _, _, cx| {
                                this.handle_mic_click_for_target(mic_target.clone(), cx);
                            }),
                        ))
                        // Send button (shown when idle, OR when running with draft text to steer/queue)
                        .when(!is_running || can_send, |el| {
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
                            el.child(
                                div()
                                    .id(SharedString::from(format!("send-{key}")))
                                    .size(px(39.0))
                                    .flex_none()
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(can_send, |s| {
                                        s.cursor_pointer().hover(|h| h.opacity(0.92)).active(|h| h.opacity(0.75))
                                    })
                                    .tip(if scheduled_send { "排定於額度重置後送出" } else { "送出訊息" }, t)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !can_send {
                                            return;
                                        }
                                        let txt = inp_send.read(cx).text().trim().to_string();
                                        this.send_message_for_thread(send_target.clone(), txt, cx);
                                    }))
                                    .child(icon("send-scallop", 39.0, bg))
                                    .child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(if scheduled_send { "clock-3" } else { "arrow-up" }, 16.5, fg)),
                                    ),
                            )
                        }),
                ),
        )
}

fn render_model_picker_popover(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    pane_width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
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
    let narrow = pane_width < 640.0;
    let width = if narrow { (pane_width - 36.0).max(360.0) } else { 590.0 };

    popup("model-picker-popover", t)
        .p_0()
        .gap_0()
        .absolute()
        .bottom(px(54.0))
        .right(px(if narrow { 0.0 } else { 44.0 }))
        .w(px(width))
        .h(px(368.0))
        .rounded(px(t.radius(19.0)))
        .bg(t.muted)
        .border_1()
        .border_color(t.border)
        .overflow_hidden()
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.model_picker_open = false;
            this.model_picker_target = None;
            cx.notify();
        }))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                // Column 1: Provider rail (Favorites + Accounts + Manage)
                .child(
                    div()
                        .w(px(136.0))
                        .flex_none()
                        .p(px(5.0))
                        .border_r_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            popup_row("mp-rail-fav", rail.is_none(), t, cx.listener(|this, _, _, cx| {
                                this.model_picker_rail = None;
                                cx.notify();
                            }))
                            .h(px(36.0))
                            .text_size(px(12.5))
                            .child(icon("star", 14.0, if rail.is_none() { t.accent_surface_foreground } else { t.text_muted }))
                            .child("收藏"),
                        )
                        .children(providers.iter().enumerate().map(|(i, inst)| {
                            let is_sel = rail.as_deref() == Some(inst.id.as_str());
                            let id = inst.id.clone();
                            popup_row(("mp-inst", i), is_sel, t, cx.listener(move |this, _, _, cx| {
                                this.model_picker_rail = Some(id.clone());
                                cx.notify();
                            }))
                            .h(px(36.0))
                            .text_size(px(12.5))
                            .child(app.provider_mark(env_id.as_deref(), inst.driver, &inst.badge, 16.0))
                            .child(div().min_w_0().truncate().child(SharedString::from(inst.display_name.clone())))
                        }))
                        .child(div().flex_1())
                        .child(
                            popup_row("mp-manage", false, t, cx.listener(move |this, _, _, cx| {
                                this.model_picker_open = false;
                                this.model_picker_target = None;
                                this.active_modal = ActiveModal::Settings(SettingsSection::Providers);
                                if let Some(id) = &manage_env {
                                    crate::ui::modals::settings::providers::select_provider_device(this, id.clone(), cx);
                                }
                                cx.notify();
                            }))
                            .h(px(36.0))
                            .text_size(px(12.5))
                            .child(icon("settings", 14.0, t.text_muted))
                            .child("管理"),
                        ),
                )
                // Column 2: Search + Models
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(10.0))
                        .border_r_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(px(42.0))
                                .flex_none()
                                .border_b_1()
                                .border_color(t.border)
                                .mb(px(6.0))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(13.0))
                                .child(icon("search", 14.0, t.text_muted))
                                .child(div().flex_1().min_w_0().child(app.model_search_input.clone()))
                                .when_some(rail.clone(), |el, id| {
                                    let busy = app.discovering_models.is_some();
                                    let refresh_env = env_id.clone();
                                    el.child(
                                        icon_button(
                                            "mp-refresh",
                                            "refresh-cw",
                                            "重新整理模型",
                                            26.0,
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
                        .child(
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
                                            .text_size(px(12.5))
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
                                    let has_levels = m.thinking_levels.as_ref().is_some_and(|l| !l.is_empty());
                                    let next_think = m.default_thinking_level;
                                    div()
                                        .w_full()
                                        .h(px(33.0))
                                        .px(px(6.0))
                                        .rounded(px(t.radius(12.0)))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .text_size(px(12.5))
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
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.update_thread_model(
                                                        tid.as_deref(),
                                                        Some(iid.clone()),
                                                        Some(mid.clone()),
                                                        next_think,
                                                        None,
                                                        cx,
                                                    );
                                                    if !has_levels {
                                                        this.model_picker_open = false;
                                                        this.model_picker_target = None;
                                                    }
                                                }))
                                                .when(rail.is_none(), |s| {
                                                    s.child(app.provider_mark(env_id.as_deref(), inst.driver, &inst.badge, 14.0))
                                                })
                                                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(m.label)))
                                                .when(is_cur, |s| s.child(icon("check", 13.0, t.accent_surface_foreground))),
                                        )
                                        .child(
                                            div()
                                                .id(("mp-fav", i))
                                                .size(px(22.0))
                                                .flex_none()
                                                .rounded_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(t.hover_overlay()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if !this.favorite_models.remove(&fav_key) {
                                                        this.favorite_models.insert(fav_key.clone());
                                                    }
                                                    this.save_ui_state_soon(cx);
                                                    cx.notify();
                                                }))
                                                .child(icon(
                                                    "star",
                                                    12.0,
                                                    if is_fav {
                                                        gpui::Hsla::from(t.accent)
                                                    } else {
                                                        alpha(t.text_muted, 0.55)
                                                    },
                                                )),
                                        )
                                })),
                        ),
                )
                // Column 3: Thinking levels (hidden when narrow)
                .when(!narrow, |el| {
                    el.child(
                        div()
                            .w(px(148.0))
                            .flex_none()
                            .px(px(10.0))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .h(px(42.0))
                                    .flex_none()
                                    .border_b_1()
                                    .border_color(t.border)
                                    .mb(px(6.0))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.5))
                                    .text_color(t.text_muted)
                                    .child("思考程度"),
                            )
                            .children(thinking_levels.into_iter().enumerate().map(|(i, lvl)| {
                                let is_sel = cur_thinking == lvl;
                                let tid_c = target_tid.clone();
                                popup_row(("mp-think", i), is_sel, t, cx.listener(move |this, _, _, cx| {
                                    this.update_thread_model(tid_c.as_deref(), None, None, Some(lvl), None, cx);
                                    this.model_picker_open = false;
                                    this.model_picker_target = None;
                                }))
                                .h(px(33.0))
                                .text_size(px(12.5))
                                .child(div().flex_1().child(lvl.label()))
                                .when(is_sel, |s| s.child(icon("check", 13.0, t.accent_surface_foreground)))
                            })),
                    )
                }),
        )
        // Footer: Runtime modes
        .child(
            div()
                .h(px(44.0))
                .flex_none()
                .px(px(12.0))
                .border_t_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .child(icon("shield", 14.0, t.text_muted))
                .children(
                    [
                        RuntimeMode::FullAccess,
                        RuntimeMode::Auto,
                        RuntimeMode::AutoAcceptEdits,
                        RuntimeMode::ApprovalRequired,
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, mode)| {
                        let is_sel = cur_mode == mode;
                        let tid_c = target_tid.clone();
                        div()
                            .id(("mp-mode", i))
                            .h(px(28.0))
                            .px(px(9.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .map(|s| {
                                if is_sel {
                                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                } else {
                                    s.text_color(t.text_muted).hover(|h| h.bg(t.hover_overlay()))
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_thread_model(tid_c.as_deref(), None, None, None, Some(mode), cx);
                            }))
                            .child(mode.label())
                    }),
                ),
        )
}

fn render_composer_autocomplete(
    app: &TavcodeApp,
    target_thread_id: Option<&str>,
    kind: AutocompleteKind,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let tid_owned = target_thread_id.map(str::to_string);
    match kind {
        AutocompleteKind::Slash(commands) => {
            let selected = app.autocomplete_index.min(commands.len().saturating_sub(1));
            popup("slash-autocomplete", t)
                .absolute()
                .bottom(gpui::relative(1.0))
                .mb(px(8.0))
                .left(px(8.0))
                .right(px(8.0))
                .max_h(px(244.0))
                .overflow_y_scroll()
                .track_scroll(&app.autocomplete_scroll)
                .border_1()
                .border_color(t.border)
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
                            .text_size(px(13.0))
                            .max_w(gpui::relative(0.6)).truncate().child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(t.text_muted)
                            .child(desc),
                    )
                }))
                .into_any_element()
        }
        AutocompleteKind::Mention { start, end, matches } => {
            let selected = app.autocomplete_index.min(matches.len().saturating_sub(1));
            popup("mention-autocomplete", t)
                .absolute()
                .bottom(gpui::relative(1.0))
                .mb(px(8.0))
                .left(px(8.0))
                .right(px(8.0))
                .border_1()
                .border_color(t.border)
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(4.0))
                        .text_size(px(11.0))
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
                    .text_size(px(12.5))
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
                            .text_size(px(11.0))
                            .text_color(t.text_muted)
                            .child(SharedString::from(thr.id)),
                    )
                }))
                .into_any_element()
        }
    }
}

pub fn render_auto_resume_card(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let provider_id = thread
        .map(|thr| thr.provider_instance_id.as_str())
        .or(app.selected_provider_instance_id.as_deref());
    let env_id = thread
        .map(|thr| thr.environment_id.as_str())
        .or_else(|| app.draft_env());

    if let Some(thr) = thread {
        if let Some(ar) = &thr.auto_resume {
            let tid = thr.id.clone();
            let tid_send = tid.clone();
            let tid_cancel = tid.clone();
            let switched_provider = ar.provider_instance_id != thr.provider_instance_id;
            let is_continue = ar.reason == "limit_reached";
            let paused = switched_provider
                || (ar.reason != "manual" && !app.auto_resume_for(env_id));
            let heading = if switched_provider {
                "已切換供應商 · 排程已暫停"
            } else if paused {
                "已關閉自動繼續 · 排程已暫停"
            } else if ar.reason == "manual" {
                "已排定傳送"
            } else if is_continue {
                "已達額度上限 · 重置後自動繼續"
            } else {
                "已排定 · 額度重置後自動送出"
            };
            let reset_clock = crate::timeline::format_clock_time(&ar.resume_at);
            let countdown = crate::format::format_short_countdown(&ar.resume_at, !is_continue);
            let detail = ar
                .detail
                .clone()
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| {
                    if ar.reason == "manual" {
                        format!("預計 {reset_clock} 送出（{countdown}）")
                    } else if reset_clock.is_empty() {
                        format!("預計恢復時間：{countdown}")
                    } else {
                        format!("預計 {reset_clock} 重置（{countdown}）")
                    }
                });
            let primary_label = if is_continue { "立即繼續" } else { "現在送出" };
            let cancel_label = if is_continue { "停止自動繼續" } else { "取消排定" };
            let items = ar.items.clone();

            return div()
                .mb(px(8.0))
                .p(px(12.0))
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .border_1()
                .border_color(t.border)
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon("clock-3", 15.0, if paused { t.text_muted } else { t.accent }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_size(px(13.0))
                                                .text_color(t.text)
                                                .child(heading),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(t.text_muted)
                                                .truncate()
                                                .child(SharedString::from(detail)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when(!switched_provider, |el| {
                                    el.child(
                                        div()
                                            .id(SharedString::from(format!("ar-send-now-{tid_send}")))
                                            .h(px(28.0))
                                            .px(px(11.0))
                                            .rounded_full()
                                            .bg(t.accent)
                                            .text_color(t.accent_foreground)
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.9))
                                            .on_click(cx.listener(move |this, _, _, _| {
                                                this.trigger_auto_resume_now(&tid_send);
                                            }))
                                            .child(primary_label),
                                    )
                                })
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ar-cancel-{tid_cancel}")))
                                        .h(px(28.0))
                                        .px(px(11.0))
                                        .rounded_full()
                                        .bg(t.secondary)
                                        .text_color(t.text)
                                        .text_size(px(12.0))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(t.hover_overlay()))
                                        .on_click(cx.listener(move |this, _, _, _| {
                                            this.cancel_auto_resume(&tid_cancel);
                                        }))
                                        .child(cancel_label),
                                ),
                        ),
                )
                .when(!items.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .id(SharedString::from(format!("schedule-items-{tid}")))
                            .max_h(px(120.0))
                            .overflow_y_scroll()
                            .children(items.into_iter().enumerate().map(|(idx, item)| {
                                let item_id = item.id.clone();
                                let tid_rm = tid.clone();
                                let tid_edit = tid.clone();
                                let edit_id = item.id.clone();
                                div().flex_none()
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(10.0))
                                    .bg(t.canvas)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .text_size(px(12.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(t.text)
                                            .child(SharedString::from(item.content)),
                                    )
                                    .child(
                                        div().id(SharedString::from(format!("ar-edit-{tid_edit}-{idx}")))
                                            .px(px(6.0)).py(px(2.0)).rounded_full()
                                            .text_color(t.accent).cursor_pointer()
                                            .hover(|s| s.bg(t.hover_overlay()))
                                            .on_click(cx.listener(move |this, _, _, _| {
                                                this.remove_auto_resume_item(&tid_edit, edit_id.clone(), true);
                                            }))
                                            .child("撤回編輯"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("ar-rm-{tid_rm}-{idx}")))
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded_full()
                                            .text_color(t.text_muted)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.hover_overlay()))
                                            .on_click(cx.listener(move |this, _, _, _| {
                                                this.remove_auto_resume_item(&tid_rm, item_id.clone(), false);
                                            }))
                                            .child("×"),
                                    )
                            })),
                    )
                })
                .into_any_element();
        }
    }

    // Standby banner when the selected provider's quota is exhausted and auto-resume is enabled
    if app.auto_resume_for(env_id) {
        if let Some(reset_at) = app.quota_exhausted_reset_at(provider_id, env_id) {
            let clock = crate::timeline::format_clock_time(&reset_at);
            let hint = if clock.is_empty() {
                "額度已耗盡 · 送出將自動進入排定，重置後自動送出".to_string()
            } else {
                format!("額度已耗盡 · 預計 {clock} 重置，送出將自動進入排定")
            };
            return div()
                .mb(px(8.0))
                .px(px(13.0))
                .py(px(9.0))
                .rounded(px(t.radius(16.0)))
                .bg(t.muted)
                .border_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(12.5))
                .text_color(t.text_muted)
                .child(icon("clock-3", 14.0, t.accent))
                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(hint)))
                .into_any_element();
        }
    }

    div().into_any_element()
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

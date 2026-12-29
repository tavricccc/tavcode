//! Message composer, model picker, autocomplete and auto-resume card.

use crate::icons::{composer_mascot_image, driver_icon_color, driver_icon_path};
use crate::protocol::{DriverKind, RuntimeMode, ThinkingLevel, Thread, ThreadStatus};
use crate::theme::ThemeTokens;
use crate::ui::{SurfaceTab, TavcodeApp};
use gpui::{
    AnyElement, Context, ExternalPaths, FontWeight, ObjectFit,
    SharedString, div, img, prelude::*, px, svg,
};

pub(super) fn render_composer_zone(
    app: &mut TavcodeApp,
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    div()
        .flex_none()
        .w_full()
        .px(px(28.0))
        .pt(px(14.0))
        .pb(px(20.0))
        .child(
            div()
                .w_full()
                .max_w(px(720.0))
                .mx_auto()
                .relative()
                // Cute composer mascot peeking above top-right (matching docs/screenshots/desktop-workspace.png)
                .child(
                    div()
                        .absolute()
                        .top(px(-24.0))
                        .right(px(28.0))
                        .w(px(50.0))
                        .h(px(25.0))
                        .child(
                            img(composer_mascot_image(app.dark_mode))
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        ),
                )
                .child(render_auto_resume_card(thread, t, cx))
                .child(render_composer_box(app, thread, t, cx))
                .when_some(render_composer_autocomplete(app, thread, t, cx), |el, pop| {
                    el.child(pop)
                })
                .when(app.model_picker_open, |el| {
                    el.child(render_model_picker_popover(app, t, cx))
                }),
        )
}

pub(super) fn render_composer_box(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let is_running = thread
        .map(|thr| thr.status == ThreadStatus::Running)
        .unwrap_or(false);
    let has_text = !app.composer_input.read(cx).text().trim().is_empty();
    let driver = app
        .selected_provider_instance_id
        .as_deref()
        .and_then(|id| app.instances.iter().find(|i| i.id == id))
        .map(|i| i.driver)
        .or_else(|| thread.map(|thr| thr.provider_driver))
        .unwrap_or(DriverKind::Claude);
    let model_label = if app.selected_model.is_empty() {
        "選擇模型".to_string()
    } else {
        app.selected_model.clone()
    };

    div()
        .id("composer-drop-zone")
        .w_full()
        .min_h(px(112.0))
        .rounded(px(t.radius(31.0)))
        .bg(t.message_surface)
        .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.upload_local_paths_as_attachments(paths.paths().to_vec(), cx);
        }))
        .flex()
        .flex_col()
        .justify_between()
        .px(px(18.0))
        .pt(px(14.0))
        .pb(px(9.0))
        // Voice recording / transcribing / retry status bar
        .when(!matches!(app.voice_state, crate::voice::VoiceState::Idle), |el| {
            el.child(
                div()
                    .pb(px(8.0))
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
                            .text_color(t.accent)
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
                                            .rounded(px(999.0))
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
                                        .rounded(px(999.0))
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
        .when(!app.pending_attachments.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .pb(px(8.0))
                    .children(app.pending_attachments.iter().enumerate().map(|(i, (_aid, att))| {
                        div()
                            .h(px(26.0))
                            .px(px(10.0))
                            .rounded(px(9.0))
                            .bg(t.accent_surface)
                            .text_color(t.accent_surface_foreground)
                            .text_size(px(12.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(SharedString::from(att.name.clone()))
                            .child(
                                div()
                                    .id(SharedString::from(format!("att-rm-{i}")))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if i < this.pending_attachments.len() {
                                            this.pending_attachments.remove(i);
                                            cx.notify();
                                        }
                                    }))
                                    .child("×"),
                            )
                    })),
            )
        })
        // Input row
        .child(
            div()
                .min_h(px(44.0))
                .w_full()
                .child(app.composer_input.clone()),
        )
        // Controls row
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                // Left: attach button (real file picker + upload!)
                .child(
                    div()
                        .id("btn-composer-attach")
                        .w(px(32.0))
                        .h(px(32.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.attach_files_from_dialog(cx);
                        }))
                        .child(
                            svg()
                                .path("icons/paperclip.svg")
                                .size(px(16.0))
                                .text_color(t.text_muted),
                        ),
                )
                // Right: Send mode (steer/queue while running) + Model selector + Mic + Send/Stop button
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .when(is_running && (has_text || !app.pending_attachments.is_empty()), |el| {
                            let is_steer = app.send_mode != "queue";
                            el.child(
                                div()
                                    .p(px(2.0))
                                    .rounded(px(999.0))
                                    .bg(t.canvas)
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .text_size(px(11.5))
                                    .child(
                                        div()
                                            .id("btn-mode-steer")
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(999.0))
                                            .cursor_pointer()
                                            .when(is_steer, |s| {
                                                s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.send_mode = "steer".to_string();
                                                cx.notify();
                                            }))
                                            .child("即時引導"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-mode-queue")
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(999.0))
                                            .cursor_pointer()
                                            .when(!is_steer, |s| {
                                                s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.send_mode = "queue".to_string();
                                                cx.notify();
                                            }))
                                            .child("排隊"),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id("btn-model-picker")
                                .h(px(34.0))
                                .px(px(10.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.model_picker_open = !this.model_picker_open;
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .path(driver_icon_path(driver))
                                        .size(px(15.0))
                                        .text_color(driver_icon_color(driver, app.dark_mode)),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.secondary_foreground)
                                        .child(SharedString::from(model_label)),
                                ),
                        )
                        .child(
                            div()
                                .id("btn-composer-mic")
                                .w(px(32.0))
                                .h(px(32.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.handle_mic_click(cx);
                                }))
                                .child(svg().path("icons/mic.svg").size(px(16.0)).text_color(t.text_muted)),
                        )
                        .child(
                            div()
                                .id("btn-composer-send")
                                .w(px(39.0))
                                .h(px(39.0))
                                .relative()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if is_running {
                                        this.stop_active_thread();
                                    } else {
                                        let txt = this.composer_input.read(cx).text().trim().to_string();
                                        if !txt.is_empty() {
                                            this.send_composer_message(txt, cx);
                                        }
                                    }
                                }))
                                .child(
                                    svg()
                                        .path("icons/send-scallop.svg")
                                        .size(px(39.0))
                                        .absolute()
                                        .inset_0()
                                        .text_color(if is_running || has_text {
                                            t.accent
                                        } else {
                                            t.input
                                        }),
                                )
                                .child(
                                    svg()
                                        .path(if is_running {
                                            "icons/stop.svg"
                                        } else {
                                            "icons/arrow-up.svg"
                                        })
                                        .size(px(if is_running { 12.0 } else { 17.0 }))
                                        .relative()
                                        .text_color(if is_running || has_text {
                                            t.accent_foreground
                                        } else {
                                            t.text_muted
                                        }),
                                ),
                        ),
                ),
        )
}

pub(super) fn render_model_picker_popover(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let selected_inst_id = app.selected_provider_instance_id.clone();
    let active_inst = selected_inst_id
        .as_deref()
        .and_then(|id| app.instances.iter().find(|i| i.id == id))
        .or_else(|| app.instances.first());
    let models = active_inst
        .and_then(|i| i.models.clone())
        .unwrap_or_default();

    div()
        .id("model-picker-popover")
        .absolute()
        .bottom(px(124.0))
        .right(px(0.0))
        .w(px(560.0))
        .h(px(340.0))
        .rounded(px(t.radius(19.0)))
        .bg(t.muted)
        .border_1()
        .border_color(t.border)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                // Column 1: Provider Instances
                .child(
                    div()
                        .w(px(140.0))
                        .p(px(6.0))
                        .border_r_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .children(app.instances.iter().enumerate().map(|(i, inst)| {
                            let is_sel = selected_inst_id.as_deref() == Some(inst.id.as_str());
                            let id = inst.id.clone();
                            let def_m = inst.default_model.clone().unwrap_or_default();
                            div()
                                .id(SharedString::from(format!("mp-inst-{i}")))
                                .h(px(34.0))
                                .px(px(8.0))
                                .rounded(px(t.radius(10.0)))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .when(is_sel, |s| {
                                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                })
                                .when(!is_sel, |s| s.hover(|h| h.bg(t.hover_overlay())))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_provider_instance_id = Some(id.clone());
                                    if !def_m.is_empty() {
                                        this.selected_model = def_m.clone();
                                    }
                                    cx.notify();
                                }))
                                .child(svg().path(driver_icon_path(inst.driver)).size(px(14.0)))
                                .child(div().truncate().child(SharedString::from(inst.display_name.clone())))
                        })),
                )
                // Column 2: Models
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p(px(8.0))
                        .border_r_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(t.text_muted)
                                .pb(px(4.0))
                                .child("模型"),
                        )
                        .children(models.into_iter().enumerate().map(|(i, m)| {
                            let is_sel = app.selected_model == m.id;
                            let mid = m.id.clone();
                            div()
                                .id(SharedString::from(format!("mp-model-{i}")))
                                .h(px(32.0))
                                .px(px(8.0))
                                .rounded(px(t.radius(10.0)))
                                .flex()
                                .items_center()
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .when(is_sel, |s| {
                                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                })
                                .when(!is_sel, |s| s.hover(|h| h.bg(t.hover_overlay())))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_model = mid.clone();
                                    this.model_picker_open = false;
                                    cx.notify();
                                }))
                                .child(div().truncate().child(SharedString::from(m.label)))
                        })),
                )
                // Column 3: Thinking levels
                .child(
                    div()
                        .w(px(130.0))
                        .p(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(t.text_muted)
                                .pb(px(4.0))
                                .child("思考深度"),
                        )
                        .children(
                            [
                                ThinkingLevel::Low,
                                ThinkingLevel::Medium,
                                ThinkingLevel::High,
                                ThinkingLevel::Xhigh,
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, lvl)| {
                                let is_sel = app.selected_thinking == lvl;
                                div()
                                    .id(SharedString::from(format!("mp-think-{i}")))
                                    .h(px(30.0))
                                    .px(px(8.0))
                                    .rounded(px(t.radius(10.0)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.5))
                                    .cursor_pointer()
                                    .when(is_sel, |s| {
                                        s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                    })
                                    .when(!is_sel, |s| s.hover(|h| h.bg(t.hover_overlay())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_thinking = lvl;
                                        cx.notify();
                                    }))
                                    .child(lvl.label())
                            }),
                        ),
                ),
        )
        // Footer: Runtime mode selector
        .child(
            div()
                .h(px(42.0))
                .px(px(12.0))
                .border_t_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .child(div().text_color(t.text_muted).child("權限模式："))
                .children(
                    [
                        RuntimeMode::ApprovalRequired,
                        RuntimeMode::AutoAcceptEdits,
                        RuntimeMode::Auto,
                        RuntimeMode::FullAccess,
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, mode)| {
                        let is_sel = app.selected_runtime_mode == mode;
                        div()
                            .id(SharedString::from(format!("mp-mode-{i}")))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(999.0))
                            .cursor_pointer()
                            .when(is_sel, |s| {
                                s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                            })
                            .when(!is_sel, |s| s.hover(|h| h.bg(t.hover_overlay())))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_runtime_mode = mode;
                                cx.notify();
                            }))
                            .child(mode.label())
                    }),
                ),
        )
}

pub(super) fn render_composer_autocomplete(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    let text = app.composer_input.read(cx).text().to_string();
    let trimmed = text.trim_start();

    // 1. Slash command popup when input starts with `/` (single token)
    if let Some(rest) = trimmed.strip_prefix('/') {
        if !rest.contains(char::is_whitespace) {
            let q = rest.to_ascii_lowercase();
            let in_thread = thread.is_some();
            let commands: Vec<(&'static str, &'static str)> = [
                ("attach", "加入附件"),
                ("new", "開新對話"),
                ("tasks", "背景作業"),
                ("agents", "子代理"),
                ("diff", "檢視變更"),
                ("files", "瀏覽檔案"),
            ]
            .into_iter()
            .filter(|(name, desc)| {
                (in_thread || *name == "attach")
                    && (q.is_empty()
                        || name.starts_with(&q)
                        || desc.to_ascii_lowercase().contains(&q))
            })
            .collect();

            if !commands.is_empty() {
                return Some(
                    div()
                        .id("slash-autocomplete")
                        .absolute()
                        .bottom(px(124.0))
                        .left(px(0.0))
                        .w(px(300.0))
                        .p(px(6.0))
                        .rounded(px(t.radius(18.0)))
                        .bg(t.surface_overlay)
                        .border_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(commands.into_iter().enumerate().map(|(i, (name, desc))| {
                            div()
                                .id(SharedString::from(format!("slash-cmd-{i}")))
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(t.radius(12.0)))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.composer_input.update(cx, |inp, cx| inp.clear(cx));
                                    match name {
                                        "attach" => this.attach_files_from_dialog(cx),
                                        "new" => {
                                            this.active_thread_id = None;
                                            this.quick_look = None;
                                        }
                                        "tasks" => {
                                            this.active_modal = crate::ui::ActiveModal::Settings(
                                                crate::ui::SettingsSection::Processes,
                                            );
                                        }
                                        "agents" => this.open_surface(SurfaceTab::Subagents, cx),
                                        "diff" => this.open_surface(SurfaceTab::Diff, cx),
                                        "files" => this.open_surface(SurfaceTab::Files, cx),
                                        _ => {}
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_size(px(13.0))
                                        .text_color(t.accent)
                                        .child(SharedString::from(format!("/{name}"))),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(t.text_muted)
                                        .child(desc),
                                )
                        }))
                        .into_any_element(),
                );
            }
        }
    }

    // 2. `@` thread mention autocomplete when trailing token starts with `@`
    if let Some(at_pos) = text.rfind('@') {
        let before_ok = at_pos == 0 || text[..at_pos].ends_with(char::is_whitespace);
        let query = &text[at_pos + 1..];
        if before_ok && !query.contains(char::is_whitespace) {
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
                })
                .take(6)
                .cloned()
                .collect();

            if !matches.is_empty() {
                let prefix = text[..at_pos].to_string();
                return Some(
                    div()
                        .id("mention-autocomplete")
                        .absolute()
                        .bottom(px(124.0))
                        .left(px(0.0))
                        .w(px(380.0))
                        .p(px(6.0))
                        .rounded(px(t.radius(18.0)))
                        .bg(t.surface_overlay)
                        .border_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(matches.into_iter().enumerate().map(|(i, thr)| {
                            let pref = prefix.clone();
                            let tid = thr.id.clone();
                            div()
                                .id(SharedString::from(format!("mention-thr-{i}")))
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(t.radius(12.0)))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let next = format!("{pref}{tid} ");
                                    this.composer_input.update(cx, |inp, cx| inp.set_text(next, cx));
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .path(driver_icon_path(thr.provider_driver))
                                        .size(px(14.0))
                                        .text_color(driver_icon_color(
                                            thr.provider_driver,
                                            app.dark_mode,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.0))
                                        .text_color(t.text)
                                        .child(SharedString::from(thr.title)),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(t.text_muted)
                                        .child(SharedString::from(thr.id)),
                                )
                        }))
                        .into_any_element(),
                );
            }
        }
    }

    None
}

pub(super) fn render_auto_resume_card(
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let Some(thr) = thread else {
        return div().into_any_element();
    };
    let Some(ar) = &thr.auto_resume else {
        return div().into_any_element();
    };
    let heading = match ar.reason.as_str() {
        "limit_reached" => "已達額度上限 · 重置後自動繼續",
        "manual" => "已排程 · 重置後自動送出",
        _ => "額度已耗盡 · 重置後自動送出",
    };
    let detail = ar.detail.clone().unwrap_or_else(|| format!("預計恢復時間：{}", ar.resume_at));
    let items = ar.items.clone();

    div()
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
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("ar-send-now")
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded(px(999.0))
                                .bg(t.accent)
                                .text_color(t.accent_foreground)
                                .text_size(px(12.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.trigger_auto_resume_now_active();
                                }))
                                .child("立即送出"),
                        )
                        .child(
                            div()
                                .id("ar-cancel")
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded(px(999.0))
                                .bg(t.secondary)
                                .text_color(t.text)
                                .text_size(px(12.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.cancel_auto_resume_active();
                                }))
                                .child("取消排程"),
                        ),
                ),
        )
        .when(!items.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .children(items.into_iter().enumerate().map(|(idx, item)| {
                        let item_id = item.id.clone();
                        div()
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
                                div()
                                    .id(SharedString::from(format!("ar-rm-{idx}")))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(999.0))
                                    .text_color(t.text_muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.hover_overlay()))
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        this.remove_auto_resume_item_active(item_id.clone());
                                    }))
                                    .child("×"),
                            )
                    })),
            )
        })
        .into_any_element()
}

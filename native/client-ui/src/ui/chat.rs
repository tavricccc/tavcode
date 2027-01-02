//! Conversation pane: 40px header, in-thread find bar, scrollable timeline,
//! responsive floating ContextCard, shared Composer, and New Chat view.

use crate::ui::parts::{Tactile, rounded_icon_button};
use crate::protocol::Thread;
use crate::ui::projects::collect_project_choices;
use crate::theme::ThemeTokens;
use crate::ui::composer::{render_composer_with_menus, render_composer_zone};
use crate::ui::header::render_chat_header;
use crate::ui::messages::{first_message, render_thread_timeline};
use crate::ui::panes::PaneId;
use crate::ui::parts::{CARD_GAP, TooltipExt, alpha, content_card, dropdown, icon, loader, popup_row};
use crate::ui::phone::sheet::{Sheet, SheetHandle};
use crate::ui::{TavcodeApp, context_card};
use gpui::{Animation, AnimationExt, AnyElement, Context, FontWeight, SharedString, Window, canvas, div, prelude::*, px};
use chrono::Timelike;
use std::time::{Duration, Instant};

/// Between the side card and the right edge of its pane.
const CARD_MARGIN: f32 = 15.0;
/// The turn marks with the space around them.
const TURN_MARKS: f32 = 30.0;

/// Per-pane geometry and focus metadata passed from `panes::render_workspace`.
#[derive(Debug, Clone)]
pub struct PaneInfo {
    pub id: PaneId,
    pub width: f32,
    pub focused: bool,
    pub last: bool,
    pub split: bool,
    pub hidden: usize,
}

impl PaneInfo {
    /// Mirrors `ChatPane.tsx`: panes >= 1030px show the docked ContextCard by default.
    pub fn has_room(&self) -> bool {
        self.width >= 1030.0
    }
}

pub fn render_chat_pane(
    app: &mut TavcodeApp,
    pane: PaneInfo,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let t = app.theme.clone();
    let thread: Option<Thread> = pane
        .id
        .as_deref()
        .and_then(|id| app.threads.iter().find(|thr| thr.id == id))
        .cloned();
    let room = pane.has_room();
    let phone = app.phone.active();
    let card_visible = thread.is_some()
        && if room {
            app.context_card_open
        } else {
            app.floating_card.as_deref() == pane.id.as_deref()
        };

    let first = app.first_message(pane.id.as_deref()).map(|message| (message.started, message.event.clone()));
    let composer_style = t.ui.components.composer.get(app.size_class);
    let narrow = pane.width < composer_style.narrow_below;
    let resting = f32::from(window.viewport_size().height - window.insets().effective().bottom) - composer_style.outer_padding_bottom - CARD_GAP;
    let lift = app.composer_lift(pane.id.as_deref(), resting, cx);
    // The side card comes with the conversation. Its room is there from the first message on.
    let card_room = card_visible || (thread.is_none() && first.is_some() && app.context_card_open);

    // Reserve a right margin so that the card covers neither the messages nor the turn marks beside them.
    let card_reach = t.ui.components.workspace.get(app.size_class).context_card_width + CARD_MARGIN;
    let reserve_right = if card_room && room && pane.width < 1350.0 {
        let side = card_reach + TURN_MARKS;
        (composer_style.max_width + 2.0 * side - pane.width).min(side - composer_style.outer_padding_x).max(150.0)
    } else {
        0.0
    };

    // The turn marks stand beside the card, which can reach further in than the reserved room.
    let rail_inset = if card_visible && room { (card_reach - reserve_right).max(0.0) } else { 0.0 };

    // Before the messages, which leave room for it.
    let pet = if pane.focused {
        app.render_pet(pane.id.as_deref(), cx)
    } else {
        None
    };

    let find_active = thread
        .as_ref()
        .zip(app.find.as_ref())
        .filter(|(thr, f)| f.thread_id == thr.id)
        .map(|(_, f)| f.clone());

    let header = render_chat_header(app, &pane, thread.as_ref(), card_visible, window, &t, cx).into_any_element();
    // A phone has the whole page for the conversation.
    let content = if phone {
        div().flex_1().min_h_0().min_w_0().flex().flex_col().relative()
    } else {
        content_card(pane.split && pane.focused, &t)
    };
    let content = content
        // Daemon error banner if disconnected
        .when_some(app.daemon_error.clone(), |el, err| {
            el.child(
                div()
                    .mx(px(16.0))
                    .mt(px(4.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(t.card_radius()))
                    .bg(alpha(t.error, 0.07))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon("circle-alert", 16.0, t.error))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(t.font(13.0))
                            .text_color(t.text)
                            .child(SharedString::from(format!("無法連上背景服務：{err}"))),
                    ),
            )
        })
        // Main content area: Active Thread Timeline or New Chat
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .relative()
                .map(|container| {
                    if let (None, Some((started, event))) = (&thread, first.clone()) {
                        // Already laid out like the conversation it becomes, so nothing jumps when it is there.
                        container.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .h_full()
                                .pr(px(reserve_right))
                                .flex()
                                .flex_col()
                                .child(first_message(app, narrow, started, &event, &t, cx))
                                .child(lifted(lift, render_composer_zone(app, None, pane.width, &t, cx))),
                        )
                    } else if let Some(thr) = thread.clone() {
                        container
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .h_full()
                                    .pr(px(reserve_right))
                                    .flex()
                                    .flex_col()
                                    .child(match first {
                                        Some((started, event)) => first_message(app, narrow, started, &event, &t, cx),
                                        None if app.opening(&thr.id) => opening_mark(app, &thr, &t),
                                        None => {
                                            let arrived = app.history_arrived.as_ref().filter(|(id, _)| *id == thr.id).map(|(_, at)| *at).filter(|_| !cx.reduce_motion());
                                            let timeline = render_thread_timeline(app, &thr, narrow, rail_inset, &t, cx);
                                            appearing(arrived, timeline)
                                        }
                                    })
                                    .child(lifted(lift, render_composer_zone(app, Some(&thr), pane.width, &t, cx))),
                            )
                            // In-thread find overlay (Ctrl+F)
                            .when_some(find_active.clone(), |el, f| {
                                el.child(render_find_bar(app, &f, pane.width, &t, cx))
                            })
                            // Narrow-pane backdrop to dismiss floating ContextCard
                            .when(card_visible && !room && !phone, |el| {
                                el.child(
                                    div()
                                        .id("floating-card-backdrop")
                                        .occlude()
                                        .absolute()
                                        .inset_0()
                                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                        .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                        .on_mouse_down(gpui::MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                                        .on_scroll(|_, _, cx| cx.stop_propagation())
                                        .on_tap(cx.listener(|this, _, _, cx| {
                                            this.floating_card = None;
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(card_visible && phone, |el| {
                                let close = cx.listener(|this: &mut TavcodeApp, _: &(), _, cx| {
                                    this.floating_card = None;
                                    cx.notify();
                                });
                                el.child(
                                    Sheet::new("details-sheet", SheetHandle::default(), &t, move |window, cx| close(&(), window, cx))
                                        .title(t.ui.text.phone.details.to_string())
                                        .child(context_card::render_context_card(app, &thr, false, window, cx)),
                                )
                            })
                            // Floating top-right ContextCard
                            .when(card_visible && !phone, |el| {
                                let card = div().absolute().top(px(11.0)).right(px(CARD_MARGIN)).child(
                                    context_card::render_context_card(app, &thr, !room, window, cx),
                                );
                                let id = SharedString::from(format!("ctx-card-enter-{}", thr.id));
                                el.child(crate::ui::parts::enter(card, id, &t.motion().context_card))
                            })
                    } else {
                        container.child(render_new_chat_view(app, pane.width, &t, cx))
                    }
                }),
        );

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .relative()
        // Top 40px Header Bar (also window drag titlebar)
        .child(header)
        .when(phone, |el| el.children(app.render_offline_bar(cx)))
        .child(content)
        .children(pet)
}

/// Shown in place of the messages until they arrive, unless that is almost at once.
pub(super) fn opening_mark(app: &TavcodeApp, thread: &Thread, t: &ThemeTokens) -> AnyElement {
    const DELAY: f32 = 0.4;
    let id = SharedString::from(format!("opening-{}", thread.id));
    let area = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .items_center()
        .justify_center();
    if app.out_of_reach(&thread.environment_id) {
        let device = if thread.environment_name.is_empty() { "電腦" } else { &thread.environment_name };
        return area
            .flex_col()
            .gap(px(8.0))
            .px(px(24.0))
            .text_size(t.font(13.0))
            .text_color(t.text_muted)
            .child(icon("wifi-off", 20.0, t.text_muted))
            .child(div().max_w_full().text_center().child(format!("等待 {device} 連線")))
            .into_any_element();
    }
    area
        .child(
            div()
                .child(loader(SharedString::from(format!("{id}-loader")), 28.0, t.accent, t))
                .with_animation(id, Animation::new(Duration::from_millis(300)), |el, progress| {
                    el.opacity(((progress - DELAY) / (1.0 - DELAY)).max(0.0))
                }),
        )
        .into_any_element()
}

/// Fades the messages in when they just arrived.
fn appearing(arrived: Option<Instant>, timeline: impl IntoElement) -> AnyElement {
    let shown = arrived.map_or(1.0, |at| (at.elapsed().as_secs_f32() / 0.2).min(1.0));
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .opacity(shown)
        .child(timeline)
        .when(shown < 1.0, |el| {
            el.child(canvas(|_, _, _| (), |_, _, window, _| window.request_animation_frame()).absolute().size_0())
        })
        .into_any_element()
}

/// Draws the reply box above its place while it moves down.
fn lifted(lift: f32, composer: impl IntoElement) -> impl IntoElement {
    div().flex_none().w_full().relative().top(px(-lift)).child(composer).when(lift > 0.0, |el| {
        el.child(canvas(|_, _, _| (), |_, _, window, _| window.request_animation_frame()).absolute().size_0())
    })
}

fn render_find_bar(
    app: &TavcodeApp,
    find: &crate::ui::FindState,
    pane_width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let total = app.find_match_count(&find.thread_id, &find.query);
    let label = if find.query.trim().is_empty() {
        String::new()
    } else if total == 0 {
        "0 / 0".to_string()
    } else {
        format!("{} / {total}", (find.match_index % total) + 1)
    };

    let style = t.ui.components.workspace.get(t.size);
    let phone = app.phone.active();
    let margin = if phone { 12.0 } else { 16.0 };
    let available = (pane_width - 2.0 * margin).max(0.0);
    let width = if t.is_compact() { available } else { style.find_bar_width.min(available) };
    let button = if phone { 38.0 } else { 24.0 };
    let inner = t.nested_radius(t.control_radius(), 4.0);
    let bar = div()
        .id("in-thread-find")
        .occlude()
        .absolute()
        .top(px(8.0))
        .right(px(margin))
        .w(px(width))
        .h(px(style.find_bar_height))
        .pl(px(10.0))
        .pr(px(4.0))
        .rounded(px(t.control_radius()))
        .bg(t.surface_raised)
        .border_1()
        .border_color(t.border)
        .flex()
        .items_center()
        .gap(px(if phone { 2.0 } else { 6.0 }))
        .shadow(t.shadow(tavcode_ui_bundle::ShadowToken::FindBar))
        .child(div().mr(px(4.0)).child(icon("search", 14.0, t.text_muted)))
        .child(div().flex_1().min_w_0().text_size(t.font(13.0)).child(app.find_input.clone()))
        .when(!label.is_empty(), |el| {
            el.child(
                div()
                    .flex_none()
                    .text_size(t.font(12.0))
                    .text_color(t.text_muted)
                    .child(SharedString::from(label)),
            )
        })
        .child(rounded_icon_button(
            "find-prev",
            "chevron-up",
            "上一筆",
            button,
            inner,
            false,
            t,
            cx.listener(|this, _, _, cx| {
                this.step_find_match(-1);
                cx.notify();
            }),
        ))
        .child(rounded_icon_button(
            "find-next",
            "chevron-down",
            "下一筆",
            button,
            inner,
            false,
            t,
            cx.listener(|this, _, _, cx| {
                this.step_find_match(1);
                cx.notify();
            }),
        ))
        .child(rounded_icon_button(
            "find-close",
            "x",
            "關閉搜尋",
            button,
            inner,
            false,
            t,
            cx.listener(|this, _, _, cx| {
                this.find = None;
                cx.notify();
            }),
        ));
    crate::ui::parts::enter(bar, "find-in", &t.motion().stream_notice)
}

fn close_device_menu(app: &mut TavcodeApp) {
    app.device_menu_open = false;
}

fn render_device_menu(
    app: &TavcodeApp,
    devices: &[(String, String)],
    current: &str,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let online = app.online_devices();
    let sheet = SheetHandle::default();
    let rows = devices.iter().enumerate().map(|(i, (id, name))| {
        let here = app.is_this_machine(id);
        let reachable = online.contains(id);
        let note = if !reachable { "（離線）" } else if here { "（本機）" } else { "" };
        let (id, selected, sheet) = (id.clone(), id == current, sheet.clone());
        popup_row(("draft-device", i), selected, t, cx.listener(move |this, _, window, cx| {
            if reachable {
                this.dismiss(&sheet, close_device_menu, window);
                this.switch_draft_device(&id, cx);
            }
        }))
        .when(!reachable, |s| s.opacity(0.45))
        .child(icon("server", 14.0, t.text_muted))
        .child(div().min_w_0().truncate().child(SharedString::from(format!("{name}{note}"))))
        .into_any_element()
    }).collect();
    dropdown(
        app,
        "device-menu",
        t.ui.text.phone.choose_device.to_string(),
        sheet,
        close_device_menu,
        |menu| menu.absolute().top(px(36.0)).left_0().w(px(240.0)).max_h(px(280.0)).overflow_y_scroll(),
        rows,
        t,
        cx,
    )
}

fn render_new_chat_view(
    app: &mut TavcodeApp,
    pane_width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let cwd_display = app.new_thread_cwd.clone();
    let worktree = app.new_thread_worktree;
    let envs = app.environments();
    let effective_env_id = app.draft_env().unwrap_or_default().to_string();
    let is_local_draft = app.is_this_machine(&effective_env_id);
    let base_env_name = envs
        .iter()
        .find(|(id, _)| *id == effective_env_id)
        .map(|(_, name)| name.clone())
        .or_else(|| app.primary_environment.as_ref().map(|e| e.name.clone()))
        .unwrap_or_else(|| "Workstation".to_string());
    let offline = app.base_url_for_env(&effective_env_id).is_err();
    let env_name = if offline && !effective_env_id.is_empty() {
        format!("{base_env_name}（離線）")
    } else if is_local_draft {
        format!("{base_env_name}（本機）")
    } else {
        base_env_name
    };

    let project_choices = collect_project_choices(&app.projects, &app.threads);
    let folder_label = match project_choices.iter().find(|c| c.is_at(&effective_env_id, &cwd_display)) {
        Some(choice) => choice.name.clone(),
        None if cwd_display.is_empty() => "選擇專案或資料夾".to_string(),
        None => crate::ui::peers::folder_name(&cwd_display),
    };

    let has_projects = !project_choices.is_empty();
    let devices = app.devices();
    let can_switch = devices.len() > 1;
    let composer = t.ui.components.composer.get(app.size_class);
    let pad_x = if pane_width < composer.narrow_below { composer.outer_padding_x_narrow } else { composer.outer_padding_x };

    let phone = app.phone.active();
    // Where the conversation will work: three equal, quiet buttons.
    let chip = |id: &'static str| {
        div()
            .id(id)
            .h(px(if phone { t.controls().small_button_height } else { 32.0 }))
            .max_w_full()
            .px(px(10.0))
            .rounded(px(t.control_radius()))
            .flex()
            .items_center()
            .gap(px(6.0))
    };
    let target = div()
        .relative()
        .mb(px(8.0))
        .flex()
        .items_center()
        .map(|el| {
            if app.pet_on_draft() && pane_width < composer.narrow_below {
                el.justify_start().pr(px(app.pet_width()))
            } else {
                el.justify_center()
            }
        })
        .flex_wrap()
        .gap(px(4.0))
        .text_size(t.font(13.0))
        .text_color(t.text_muted)
        // Project / folder selector trigger
        .child(
            chip("btn-pick-cwd")
                .hover(|s| s.bg(t.hover_overlay()))
                .active(|s| s.bg(t.press_overlay()))
                .tip(if cwd_display.is_empty() { "選擇專案或資料夾".to_string() } else { cwd_display.clone() }, t)
                .on_tap(cx.listener(move |this, _, _, cx| {
                    this.pick_new_thread_folder(has_projects, cx);
                }))
                .child(icon("folder-open", 16.0, t.text_muted))
                .child(div().min_w_0().truncate().child(SharedString::from(folder_label)))
                .child(icon("chevron-down", 14.0, alpha(t.text_muted, 0.7))),
        )
        // Execution device indicator / switcher
        .when(!phone || can_switch, |el| el.child(div().relative().child(
            chip("btn-draft-env")
                .when(can_switch, |el| {
                    el
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .tip("執行裝置", t)
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.device_menu_open = !this.device_menu_open && this.may_open_dropdown();
                            cx.notify();
                        }))
                })
                .child(icon("server", 14.0, t.text_muted))
                .child(div().max_w(px(if phone { 90.0 } else { 180.0 })).truncate().child(SharedString::from(env_name)))
                .when(can_switch, |el| {
                    el.child(icon("chevron-down", 14.0, alpha(t.text_muted, 0.7)))
                }),
            )
            .when(app.device_menu_open, |el| {
                el.child(render_device_menu(app, &devices, &effective_env_id, t, cx))
            }),
        ))
        // Git Worktree toggle
        .child(
            chip("btn-toggle-worktree")
                .map(|s| {
                    if worktree {
                        s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                    } else {
                        s.hover(|h| h.bg(t.hover_overlay()))
                    }
                })
                .tip("自動建立獨立的 Git Worktree", t)
                .on_tap(cx.listener(|this, _, _, cx| {
                    this.new_thread_worktree = !this.new_thread_worktree;
                    cx.notify();
                }))
                .child(icon(
                    "git-branch",
                    14.0,
                    if worktree {
                        t.accent_surface_foreground
                    } else {
                        t.text_muted
                    },
                ))
                .child("新 Worktree"),
        );

    let heading = div()
        .text_size(px(22.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text)
        .text_center()
        .child(greeting(chrono::Local::now().hour()));
    // The reply box of a phone stays above the keyboard, and the greeting takes the room that is left.
    div()
        .flex_1()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .px(px(pad_x))
        .pb(px(if phone { composer.outer_padding_bottom } else { 56.0 }))
        .child(if phone {
            heading.flex_1().min_h_0().flex().items_center().justify_center()
        } else {
            heading.mb(px(28.0))
        })
        .child(
            div()
                .w_full()
                .max_w(px(composer.max_width))
                .flex()
                .flex_col()
                .child(target)
                .child(div().relative().child(render_composer_with_menus(app, None, pane_width, t, cx)).child({
                    let bottom = app.draft_composer_bottom.clone();
                    canvas(move |bounds, _, _| bottom.set(bounds.bottom().into()), |_, _, _, _| ()).absolute().inset_0()
                })),
        )
}

/// Above a new conversation, by the hour.
fn greeting(hour: u32) -> &'static str {
    match hour {
        5..=10 => "早安，今天先動哪一塊？",
        11..=13 => "吃飽沒？剩下的交給我",
        14..=17 => "下午了，來做點厲害的",
        18..=22 => "晚上好，還有什麼想完成的？",
        _ => "夜深了，你去睡，我來做",
    }
}

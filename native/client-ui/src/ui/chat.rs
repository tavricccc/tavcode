//! Conversation pane: 40px header, in-thread find bar, scrollable timeline,
//! responsive floating ContextCard, shared Composer, and New Chat view.

use crate::ui::shapes::Smooth;
use crate::ui::parts::{Tactile, rounded_icon_button};
use crate::protocol::Thread;
use crate::ui::projects::{ProjectChoice, collect_project_choices};
use crate::theme::ThemeTokens;
use crate::ui::composer::{render_composer_with_menus, render_composer_zone};
use crate::ui::header::render_chat_header;
use crate::ui::messages::render_thread_timeline;
use crate::ui::panes::PaneId;
use crate::ui::parts::{TooltipExt, alpha, dropdown, icon, popup_row};
use crate::ui::phone::sheet::{Sheet, SheetHandle};
use crate::ui::{TavcodeApp, context_card};
use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};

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

    // Mirrors workspace.css `@container (1030px <= width < 1350px)`:
    // reserve right margin so the floating 274px ContextCard never covers messages.
    let reserve_right = if card_visible && room && pane.width < 1350.0 {
        (945.0 - 0.66 * pane.width).clamp(150.0, 270.0)
    } else {
        0.0
    };

    let find_active = thread
        .as_ref()
        .zip(app.find.as_ref())
        .filter(|(thr, f)| f.thread_id == thr.id)
        .map(|(_, f)| f.clone());

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .relative()
        // Top 40px Header Bar (also window drag titlebar)
        .child(render_chat_header(
            app,
            &pane,
            thread.as_ref(),
            card_visible,
            window,
            &t,
            cx,
        ))
        .when(phone, |el| el.children(app.render_offline_bar(cx)))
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
                    .child(icon("circle-alert", 15.0, t.error))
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
                    if let Some(thr) = thread.clone() {
                        let narrow = pane.width < app.dynamic_ui.snapshot().components.composer.get(app.size_class).narrow_below;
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
                                    .child(render_thread_timeline(app, &thr, narrow, &t, cx))
                                    .child(render_composer_zone(app, Some(&thr), pane.width, &t, cx)),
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
                                let card = div().absolute().top(px(11.0)).right(px(15.0)).child(
                                    context_card::render_context_card(app, &thr, !room, window, cx),
                                );
                                let id = SharedString::from(format!("ctx-card-enter-{}", thr.id));
                                el.child(crate::ui::parts::enter(card, id, &t.motion().context_card))
                            })
                    } else {
                        container.child(render_new_chat_view(app, pane.width, &t, cx))
                    }
                }),
        )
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

fn close_project_menu(app: &mut TavcodeApp) {
    app.project_menu_open = false;
    app.folder_browse = None;
}

fn close_device_menu(app: &mut TavcodeApp) {
    app.device_menu_open = false;
}

/// Folders of the chosen device, for when the system dialog of this computer cannot help.
fn folder_rows(app: &TavcodeApp, sheet: &SheetHandle, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Vec<AnyElement> {
    let browse = app.folder_browse.as_ref();
    let env_id = browse.map(|b| b.env_id.clone()).unwrap_or_default();
    let listing = browse.and_then(|b| b.listing.clone());
    let error = browse.and_then(|b| b.error.clone());
    let folder_row = |id: gpui::ElementId, dir: String, cx: &mut Context<TavcodeApp>| {
        let env_id = env_id.clone();
        popup_row(id, false, t, cx.listener(move |this, _, _, cx| {
            this.browse_folder(env_id.clone(), dir.clone(), cx);
        }))
    };
    let mut list = Vec::new();
    // The path can be typed, and home and the drives are one click away from any folder.
    let roots = listing.as_ref().map(|l| l.roots.clone()).unwrap_or_default();
    let current = listing.as_ref().map(|l| l.dir.clone()).unwrap_or_default();
    list.push(
        div()
            .mb(px(4.0))
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(t.control_radius()))
            .bg(t.muted)
            .child(app.folder_path_input.clone())
            .into_any_element(),
    );
    list.push(div().flex().flex_wrap().gap(px(4.0)).mb(px(4.0)).children(
        roots.into_iter().enumerate().map(|(i, root)| {
            let env_id = env_id.clone();
            let selected = root == current;
            let label = if i == 0 { "家目錄".to_owned() } else { root.trim_end_matches('\\').to_owned() };
            div()
                .id(("folder-root", i))
                .h(px(26.0))
                .px(px(10.0))
                .rounded_full()
                .flex()
                .items_center()
                .gap(px(5.0))
                .text_size(t.font(12.0))
                .map(|s| if selected {
                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                } else {
                    s.bg(t.muted).text_color(t.text).hover(|h| h.bg(t.hover_overlay()))
                })
                .on_tap(cx.listener(move |this, _, _, cx| {
                    this.browse_folder(env_id.clone(), root.clone(), cx);
                }))
                .when(i == 0, |s| s.child(icon("house", 12.0, t.text_muted)))
                .child(if label.is_empty() { "/".to_owned() } else { label })
        }),
    ).into_any_element());
    if let Some(listing) = listing {
        let (choose_env, choose_dir) = (env_id.clone(), listing.dir.clone());
        let sheet = sheet.clone();
        list.push(
            popup_row("folder-choose", true, t, cx.listener(move |this, _, window, cx| {
                this.dismiss(&sheet, close_project_menu, window);
                this.set_draft_target(choose_env.clone(), choose_dir.clone(), cx);
            }))
            .child(icon("check", 14.0, t.accent_surface_foreground))
            .child(div().min_w_0().truncate().child(SharedString::from(format!(
                "使用「{}」", crate::ui::peers::folder_name(&listing.dir)
            ))))
            .into_any_element(),
        );
        if let Some(parent) = listing.parent {
            list.push(
                folder_row("folder-up".into(), parent, cx)
                    .child(icon("arrow-up", 14.0, t.text_muted))
                    .child("上一層")
                    .into_any_element(),
            );
        }
        for (i, entry) in listing.entries.into_iter().enumerate() {
            list.push(
                folder_row(("folder-entry", i).into(), entry.path, cx)
                    .child(icon("folder", 14.0, t.text_muted))
                    .child(div().min_w_0().truncate().child(SharedString::from(entry.name)))
                    .into_any_element(),
            );
        }
    } else if error.is_none() {
        list.push(div().p(px(10.0)).text_color(t.text_muted).child("讀取資料夾中…").into_any_element());
    }
    if let Some(error) = error {
        list.push(div().p(px(10.0)).text_color(t.error).child(SharedString::from(error)).into_any_element());
    }
    list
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

/// Projects of all devices, or the folders of one.
fn render_project_menu(app: &TavcodeApp, choices: &[ProjectChoice], env_id: &str, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let sheet = SheetHandle::default();
    let labels = &t.ui.text.phone;
    let browsing = app.folder_browse.is_some();
    let rows = if browsing {
        folder_rows(app, &sheet, t, cx)
    } else {
        let (envs, online) = (app.environments(), app.online_devices());
        let mut rows = Vec::new();
        if !app.phone.active() {
            rows.push(div().px(px(10.0)).py(px(4.0)).text_size(t.font(11.0)).text_color(t.text_muted).child("專案清單").into_any_element());
        }
        rows.extend(choices.iter().enumerate().map(|(i, choice)| {
            let selected = choice.is_at(env_id, &app.new_thread_cwd);
            let target = choice.locate(env_id, &online).cloned();
            let sheet = sheet.clone();
            popup_row(("proj-choice", i), selected, t, cx.listener(move |this, _, window, cx| {
                this.dismiss(&sheet, close_project_menu, window);
                if let Some((env, path)) = target.clone() {
                    this.set_draft_target(env, path, cx);
                }
            }))
            .child(icon("folder", 14.0, t.text_muted))
            .child(div().min_w_0().truncate().child(SharedString::from(choice.name.clone())))
            .child(
                div()
                    .ml_auto()
                    .max_w(px(150.0))
                    .truncate()
                    .text_size(t.font(12.0))
                    .text_color(t.text_muted)
                    .child(SharedString::from(choice.place(&envs))),
            )
            .into_any_element()
        }));
        rows.push(div().h(px(1.0)).mx(px(8.0)).my(px(4.0)).bg(t.border).into_any_element());
        rows.push(
            popup_row("proj-browse", false, t, cx.listener(|this, _, _, cx| this.pick_new_thread_folder(cx)))
                .text_color(t.accent)
                .child(icon("folder-open", 14.0, t.accent))
                .child("瀏覽其他資料夾…")
                .into_any_element(),
        );
        rows
    };
    let (width, height) = if browsing { (400.0, 340.0) } else { (360.0, 280.0) };
    dropdown(
        app,
        "project-menu",
        if browsing { &labels.choose_folder } else { &labels.choose_project }.to_string(),
        sheet,
        close_project_menu,
        |menu| menu.absolute().top(px(44.0)).left_0().w(px(width)).max_h(px(height)).overflow_y_scroll(),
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
    let chip = if phone { t.controls().small_button_height } else { 28.0 };
    // Working directory, device and worktree (`.cwd`)
    let target = div()
        .relative()
        .map(|s| if phone { s.mb(px(8.0)) } else { s.mt(px(12.0)).px(px(8.0)).py(px(6.0)).smooth(t.card_radius(), t.muted) })
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .text_size(t.font(13.0))
        // Project / folder selector trigger
        .child(
            div()
                .id("btn-pick-cwd")
                .map(|s| if phone { s.flex_1().min_w(px(155.0)).bg(t.muted) } else { s.max_w(px(320.0)) })
                .h(px(chip))
                .px(px(10.0))
                .rounded(px(t.control_radius()))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_color(t.text)
                .hover(|s| s.bg(t.hover_overlay()))
                .active(|s| s.bg(t.press_overlay()))
                .tip(if cwd_display.is_empty() { "選擇專案或資料夾".to_string() } else { cwd_display.clone() }, t)
                .on_tap(cx.listener(move |this, _, _, cx| {
                    if has_projects || this.project_menu_open {
                        this.project_menu_open = !this.project_menu_open;
                        this.folder_browse = None;
                        cx.notify();
                    } else {
                        this.pick_new_thread_folder(cx);
                    }
                }))
                .child(icon("folder-open", 15.0, t.text_muted))
                .child(div().min_w_0().truncate().child(SharedString::from(folder_label)))
                .child(icon("chevron-down", 13.0, alpha(t.text_muted, 0.7))),
        )
        // Execution device indicator / switcher
        .when(!phone || can_switch, |el| el.child(div().relative().child(
            div()
                .id("btn-draft-env")
                .h(px(chip))
                .px(px(8.0))
                .rounded(px(t.control_radius()))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_color(t.text_muted)
                .when(phone, |s| s.bg(t.muted))
                .when(can_switch, |el| {
                    el
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .tip("執行裝置", t)
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.device_menu_open = !this.device_menu_open;
                            cx.notify();
                        }))
                })
                .child(icon("server", 14.0, t.text_muted))
                .child(div().max_w(px(if phone { 90.0 } else { 180.0 })).truncate().child(SharedString::from(env_name)))
                .when(can_switch, |el| {
                    el.child(icon("chevron-down", 13.0, alpha(t.text_muted, 0.7)))
                }),
            )
            .when(app.device_menu_open, |el| {
                el.child(render_device_menu(app, &devices, &effective_env_id, t, cx))
            }),
        ))
        // Git Worktree toggle
        .child(
            div()
                .id("btn-toggle-worktree")
                .h(px(chip))
                .px(px(10.0))
                .rounded(px(t.control_radius()))
                .flex()
                .items_center()
                .gap(px(6.0))
                .map(|s| {
                    if worktree {
                        s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                    } else {
                        s.text_color(t.text_muted).when(phone, |s| s.bg(t.muted)).hover(|h| h.bg(t.hover_overlay()))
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
                .child(if phone { "Worktree" } else { "新 Worktree" }),
        )
        .when(app.project_menu_open, |el| {
            el.child(render_project_menu(app, &project_choices, &effective_env_id, t, cx))
        });

    if phone {
        return div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .px(px(composer.outer_padding_x))
            .pb(px(composer.outer_padding_bottom))
            .child(
                div()
                    .w_full()
                    .max_w(px(composer.max_width))
                    .child(target)
                    .child(render_composer_with_menus(app, None, pane_width, t, cx)),
            );
    }
    div()
        .flex_1()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .px(px(pad_x))
        .pb(px(56.0))
        .child(
            div()
                .w_full()
                .max_w(px(composer.max_width))
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text)
                        .flex()
                        .justify_center()
                        .mb(px(36.0))
                        .child("新對話"),
                )
                .child(render_composer_with_menus(app, None, pane_width, t, cx))
                .child(target),
        )
}

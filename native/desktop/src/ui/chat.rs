//! Conversation pane: 40px header, in-thread find bar, scrollable timeline,
//! responsive floating ContextCard, shared Composer, and New Chat view.

use crate::protocol::Thread;
use crate::project_paths::is_managed_worktree;
use crate::theme::ThemeTokens;
use crate::ui::composer::{render_composer_box_with_pet, render_composer_zone};
use crate::ui::header::render_chat_header;
use crate::ui::messages::render_thread_timeline;
use crate::ui::panes::PaneId;
use crate::ui::parts::{TooltipExt, alpha, icon, icon_button, popup, popup_row};
use crate::ui::{TavcodeApp, context_card};
use gpui::{AnimationExt, Context, FontWeight, SharedString, Window, deferred, div, prelude::*, px};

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
        // Daemon error banner if disconnected
        .when_some(app.daemon_error.clone(), |el, err| {
            el.child(
                div()
                    .mx(px(20.0))
                    .mt(px(8.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(t.radius(14.0)))
                    .bg(t.muted)
                    .border_1()
                    .border_color(t.error)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(t.error)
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
                                    .child(render_thread_timeline(app, &thr, &t, cx))
                                    .child(render_composer_zone(app, Some(&thr), pane.width, &t, cx)),
                            )
                            // In-thread find overlay (Ctrl+F)
                            .when_some(find_active.clone(), |el, f| {
                                el.child(render_find_bar(app, &f, &t, cx))
                            })
                            // Narrow-pane backdrop to dismiss floating ContextCard
                            .when(card_visible && !room, |el| {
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
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.floating_card = None;
                                            cx.notify();
                                        })),
                                )
                            })
                            // Floating top-right ContextCard
                            .when(card_visible, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .top(px(11.0))
                                        .right(px(15.0))
                                        .child(context_card::render_context_card(
                                            app, &thr, !room, window, cx,
                                        ))
                                        .with_animation(
                                            SharedString::from(format!("ctx-card-enter-{}", thr.id)),
                                            gpui::Animation::new(std::time::Duration::from_millis(180)),
                                            |el, delta| {
                                                let p = crate::ui::parts::ease_out_cubic(delta);
                                                el.opacity(0.2 + 0.8 * p).mt(px(-6.0 * (1.0 - p)))
                                            },
                                        ),
                                )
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

    div()
        .id("in-thread-find")
        .occlude()
        .absolute()
        .top(px(8.0))
        .right(px(16.0))
        .w(px(310.0))
        .h(px(38.0))
        .px(px(10.0))
        .rounded_full()
        .bg(t.surface_overlay)
        .border_1()
        .border_color(t.border)
        .flex()
        .items_center()
        .gap(px(6.0))
        .shadow(vec![gpui::BoxShadow {
            color: alpha(gpui::rgb(0x171023), 0.14),
            offset: gpui::point(px(0.0), px(4.0)),
            blur_radius: px(14.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .child(icon("search", 14.0, t.text_muted))
        .child(div().flex_1().min_w_0().text_size(px(13.0)).child(app.find_input.clone()))
        .when(!label.is_empty(), |el| {
            el.child(
                div()
                    .flex_none()
                    .text_size(px(11.5))
                    .text_color(t.text_muted)
                    .child(SharedString::from(label)),
            )
        })
        .child(icon_button(
            "find-prev",
            "chevron-up",
            "上一筆",
            24.0,
            false,
            t,
            cx.listener(|this, _, _, cx| {
                this.step_find_match(-1);
                cx.notify();
            }),
        ))
        .child(icon_button(
            "find-next",
            "chevron-down",
            "下一筆",
            24.0,
            false,
            t,
            cx.listener(|this, _, _, cx| {
                this.step_find_match(1);
                cx.notify();
            }),
        ))
        .child(icon_button(
            "find-close",
            "x",
            "關閉搜尋",
            24.0,
            false,
            t,
            cx.listener(|this, _, _, cx| {
                this.find = None;
                cx.notify();
            }),
        ))
}

/// Folders of the chosen device, for when the system dialog of this computer cannot help.
fn render_folder_browser(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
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
    let mut list = popup("folder-browser", t)
        .absolute()
        .top(px(44.0))
        .left_0()
        .w(px(400.0))
        .max_h(px(340.0))
        .overflow_y_scroll()
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.project_menu_open = false;
            this.folder_browse = None;
            cx.notify();
        }));
    if let Some(listing) = listing {
        let (choose_env, choose_dir) = (env_id.clone(), listing.dir.clone());
        list = list.child(
            popup_row("folder-choose", true, t, cx.listener(move |this, _, _, cx| {
                this.project_menu_open = false;
                this.set_draft_target(choose_env.clone(), choose_dir.clone(), cx);
            }))
            .child(icon("check", 14.0, t.accent_surface_foreground))
            .child(div().min_w_0().truncate().child(SharedString::from(format!(
                "使用「{}」", crate::ui::peers::folder_name(&listing.dir)
            )))),
        );
        if let Some(parent) = listing.parent {
            list = list.child(
                folder_row("folder-up".into(), parent, cx)
                    .child(icon("arrow-up", 14.0, t.text_muted))
                    .child("上一層"),
            );
        } else {
            for (i, root) in listing.roots.into_iter().enumerate().filter(|(_, r)| *r != listing.dir) {
                list = list.child(
                    folder_row(("folder-root", i).into(), root.clone(), cx)
                        .child(icon(if i == 0 { "house" } else { "server" }, 14.0, t.text_muted))
                        .child(div().min_w_0().truncate().child(SharedString::from(root))),
                );
            }
        }
        for (i, entry) in listing.entries.into_iter().enumerate() {
            list = list.child(
                folder_row(("folder-entry", i).into(), entry.path, cx)
                    .child(icon("folder", 14.0, t.text_muted))
                    .child(div().min_w_0().truncate().child(SharedString::from(entry.name))),
            );
        }
    } else if error.is_none() {
        list = list.child(div().p(px(10.0)).text_color(t.text_muted).child("讀取資料夾中…"));
    }
    if let Some(error) = error {
        list = list.child(div().p(px(10.0)).text_color(t.error).child(SharedString::from(error)));
    }
    deferred(list).with_priority(3)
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
    let is_local_draft = app
        .local_environment
        .as_ref()
        .is_some_and(|e| !e.id.is_empty() && e.id == effective_env_id);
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

    // Collect known project choices from bootstrap projects + thread cwds
    let mut project_choices: Vec<(String, String, String)> = Vec::new();
    for p in &app.projects {
        if p.missing || is_managed_worktree(&p.path) {
            continue;
        }
        if !project_choices.iter().any(|(_, path, eid)| path == &p.path && eid == &p.environment_id) {
            project_choices.push((p.name.clone(), p.path.clone(), p.environment_id.clone()));
        }
    }
    for thr in &app.threads {
        // An old chat must not bring back a folder that is gone from its device.
        let missing = app
            .projects
            .iter()
            .any(|p| p.missing && p.path == thr.cwd && p.environment_id == thr.environment_id);
        if thr.worktree_path.is_none() && !thr.cwd.is_empty() && !missing && !is_managed_worktree(&thr.cwd) {
            if !project_choices
                .iter()
                .any(|(_, path, eid)| path == &thr.cwd && eid == &thr.environment_id)
            {
                let name = thr
                    .project_name
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        thr.cwd
                            .rsplit(['\\', '/'])
                            .find(|s| !s.is_empty())
                            .unwrap_or(&thr.cwd)
                            .to_string()
                    });
                project_choices.push((name, thr.cwd.clone(), thr.environment_id.clone()));
            }
        }
    }

    let folder_label = project_choices
        .iter()
        .find(|(_, p, eid)| p == &cwd_display && (effective_env_id.is_empty() || eid == &effective_env_id))
        .map(|(n, _, _)| n.clone())
        .unwrap_or_else(|| {
            cwd_display
                .rsplit(['\\', '/'])
                .find(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| "選擇專案或資料夾".to_string())
        });

    let has_projects = !project_choices.is_empty();
    let multi_env = envs.len() > 1;
    let can_switch = app.online_devices().iter().any(|id| *id != effective_env_id);
    let pad_x = if pane_width < 610.0 { 13.0 } else { 27.0 };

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
                .max_w(px(720.0))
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
                .child(render_composer_box_with_pet(app, None, pane_width, t, cx))
                // Working directory, device, & worktree bar (`.cwd`)
                .child(
                    div()
                        .relative()
                        .mt(px(12.0))
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(t.radius(24.0)))
                        .bg(t.muted)
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.0))
                        .text_size(px(13.0))
                        // Project / folder selector trigger
                        .child(
                            div()
                                .id("btn-pick-cwd")
                                .max_w(px(320.0))
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_color(t.text)
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .tip(if cwd_display.is_empty() { "選擇專案或資料夾".to_string() } else { cwd_display.clone() }, t)
                                .on_click(cx.listener(move |this, _, _, cx| {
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
                        .child(
                            div()
                                .id("btn-draft-env")
                                .h(px(28.0))
                                .px(px(8.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_color(t.text_muted)
                                .when(can_switch, |el| {
                                    el.cursor_pointer()
                                        .hover(|s| s.bg(t.hover_overlay()))
                                        .tip("點擊切換執行裝置", t)
                                        .on_click(cx.listener(|this, _, _, cx| this.switch_draft_device(cx)))
                                })
                                .child(icon("server", 14.0, t.text_muted))
                                .child(div().max_w(px(180.0)).truncate().child(SharedString::from(env_name))),
                        )
                        // Git Worktree toggle
                        .child(
                            div()
                                .id("btn-toggle-worktree")
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .cursor_pointer()
                                .map(|s| {
                                    if worktree {
                                        s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                    } else {
                                        s.text_color(t.text_muted).hover(|h| h.bg(t.hover_overlay()))
                                    }
                                })
                                .tip("自動建立獨立的 Git Worktree", t)
                                .on_click(cx.listener(|this, _, _, cx| {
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
                        )
                        // Project menu popover
                        .when(app.project_menu_open && app.folder_browse.is_some(), |el| {
                            el.child(render_folder_browser(app, t, cx))
                        })
                        .when(app.project_menu_open && app.folder_browse.is_none(), |el| {
                            let choices = project_choices.clone();
                            let cur_cwd = cwd_display.clone();
                            let cur_env = effective_env_id.clone();
                            let t2 = t.clone();
                            el.child(
                                deferred(
                                    popup("project-menu", &t2)
                                        .absolute()
                                        .top(px(44.0))
                                        .left_0()
                                        .w(px(360.0))
                                        .max_h(px(280.0))
                                        .overflow_y_scroll()
                                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                            this.project_menu_open = false;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .px(px(10.0))
                                                .py(px(4.0))
                                                .text_size(px(11.0))
                                                .text_color(t2.text_muted)
                                                .child("專案清單"),
                                        )
                                        .children(choices.into_iter().enumerate().map(|(i, (name, path, eid))| {
                                            let selected = path == cur_cwd && eid == cur_env;
                                            let place = match envs.iter().find(|(id, _)| *id == eid) {
                                                Some((_, device)) if multi_env => format!("{device} · {path}"),
                                                _ => path.clone(),
                                            };
                                            let p_click = path.clone();
                                            let e_click = eid.clone();
                                            popup_row(
                                                ("proj-choice", i),
                                                selected,
                                                &t2,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.project_menu_open = false;
                                                    this.set_draft_target(e_click.clone(), p_click.clone(), cx);
                                                }),
                                            )
                                            .child(icon("folder", 14.0, t2.text_muted))
                                            .child(div().min_w_0().truncate().child(SharedString::from(name)))
                                            .child(
                                                div()
                                                    .ml_auto()
                                                    .max_w(px(150.0))
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .text_color(t2.text_muted)
                                                    .child(SharedString::from(place)),
                                            )
                                        }))
                                        .child(div().h(px(1.0)).mx(px(8.0)).my(px(4.0)).bg(t2.border))
                                        .child(
                                            popup_row(
                                                "proj-browse",
                                                false,
                                                &t2,
                                                cx.listener(|this, _, _, cx| {
                                                    this.pick_new_thread_folder(cx);
                                                }),
                                            )
                                            .text_color(t2.accent)
                                            .child(icon("folder-open", 14.0, t2.accent))
                                            .child("瀏覽其他資料夾…"),
                                        ),
                                )
                                .with_priority(3),
                            )
                        }),
                ),
        )
}

//! Choose a device and a directory together. Browsing leaves the draft untouched.
use super::TavcodeApp;
use super::parts::{Tactile, TooltipExt, choice_state, icon, popup_row};
use super::peers::FolderBrowse;
use super::projects::collect_project_choices;
use crate::theme::ThemeTokens;
use gpui::Focusable;
use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, SharedString, Stateful, Window, div, prelude::*, px, rgba,
};

fn button(id: impl Into<ElementId>, selected: bool, t: &ThemeTokens) -> Stateful<Div> {
    choice_state(
        div()
            .id(id)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(36.0))
            .px(px(10.0))
            .rounded(px(t.control_radius()))
            .cursor_pointer(),
        selected,
        t,
    )
}

pub(super) fn render(
    app: &TavcodeApp,
    b: &FolderBrowse,
    t: &ThemeTokens,
    window: &Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let view = window.viewport_size();
    let safe = window.insets().effective();
    let width = f32::from(view.width - safe.left - safe.right);
    let height = f32::from(view.height - safe.top - safe.bottom);
    let compact = width < 560.0;
    let gap = if compact { 0.0 } else { 24.0 };
    let online = app.online_devices();
    let available = online.contains(&b.env_id);
    let projects = b.projects;
    let devices = app.devices().into_iter().enumerate().map(|(i, (id, name))| {
        let reachable = online.contains(&id);
        let note = if !reachable {
            "（離線）"
        } else if app.is_this_machine(&id) {
            "（本機）"
        } else {
            ""
        };
        button(("picker-device", i), id == b.env_id, t)
            .child(icon("server", 15.0, t.text_muted))
            .child(div().max_w(px(190.0)).truncate().child(format!("{name}{note}")))
            .when(!reachable, |s| s.opacity(0.5))
            .when(reachable, |s| {
                s.on_pick(cx.listener(move |this, _, _, cx| {
                    this.select_folder_device(id.clone(), projects, cx);
                }))
            })
    });
    let tabs = [(true, "最近專案"), (false, "瀏覽資料夾")]
        .into_iter()
        .enumerate()
        .map(|(i, (show, title))| {
            let id = b.env_id.clone();
            button(("picker-tab", i), projects == show, t)
                .child(title)
                .when(projects != show, |s| {
                    s.on_pick(cx.listener(move |this, _, _, cx| {
                        this.select_folder_device(id.clone(), show, cx);
                    }))
                })
        });
    let close = cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
        this.folder_browse = None;
        cx.notify();
    });
    let mut panel = div()
        .id("project-picker")
        .occlude()
        .flex()
        .flex_col()
        .overflow_hidden()
        .w(px((width - gap).min(760.0)))
        .h(px((height - gap).min(640.0)))
        .rounded(px(if compact { 0.0 } else { t.card_radius() }))
        .bg(t.canvas)
        .shadow(t.shadow(t.dialog().shadow))
        .p(px(if compact { 10.0 } else { 18.0 }))
        .gap(px(8.0))
        .text_size(t.font(14.0))
        .text_color(t.text)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(t.font(17.0))
                        .child("選擇專案或資料夾"),
                )
                .child(
                    button("picker-close", false, t)
                        .child(icon("x", 18.0, t.text_muted))
                        .on_tap(close),
                ),
        )
        .child(
            div()
                .id("picker-devices")
                .flex()
                .flex_none()
                .gap(px(6.0))
                .flex_wrap()
                .max_h(px(84.0))
                .overflow_y_scroll()
                .children(devices),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .children(tabs)
                .when(app.is_this_machine(&b.env_id) && !compact, |s| {
                    let env = b.env_id.clone();
                    s.child(
                        button("picker-system", false, t)
                            .ml_auto()
                            .text_color(t.text_muted)
                            .child("系統選擇器")
                            .on_tap(cx.listener(move |this, _, _, cx| this.pick_system_folder(env.clone(), cx))),
                    )
                }),
        );
    if !available {
        panel = panel.child("電腦尚未連線，請選擇其他電腦");
    } else if projects {
        let mut rows = Vec::new();
        for choice in collect_project_choices(&app.projects, &app.threads) {
            for path in choice.paths_on(&b.env_id) {
                let selected = app.draft_env() == Some(&b.env_id) && app.new_thread_cwd == path;
                let (id, dir) = (b.env_id.clone(), path.to_owned());
                rows.push(
                    popup_row(
                        ("project", rows.len()),
                        selected,
                        t,
                        cx.listener(move |this, _, _, cx| {
                            this.set_draft_target(id.clone(), dir.clone(), cx);
                        }),
                    )
                    .child(icon("folder", 18.0, t.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(choice.name.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(t.font(12.0))
                                    .text_color(t.text_muted)
                                    .child(path.to_owned()),
                            ),
                    )
                    .tip(path.to_owned(), t),
                );
            }
        }
        panel = panel.child(
            div()
                .id("picker-projects")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .when(rows.is_empty(), |s| {
                    s.p(px(12.0))
                        .text_color(t.text_muted)
                        .child("這台電腦還沒有專案，請切換到「瀏覽資料夾」")
                })
                .children(rows),
        );
    } else {
        panel = panel.child(folders(app, b, t, cx));
    }
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .pt(safe.top)
        .pb(safe.bottom)
        .pl(safe.left)
        .pr(safe.right)
        .child(
            div()
                .id("picker-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000066))
                .on_tap(cx.listener(|this, _, _, cx| {
                    this.folder_browse = None;
                    cx.notify();
                })),
        )
        .child(panel)
        .into_any_element()
}

fn folders(app: &TavcodeApp, b: &FolderBrowse, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let mut area = div().flex_1().min_h_0().flex().flex_col().gap(px(8.0)).child(
        div()
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(t.control_radius()))
            .bg(t.muted)
            .when_some(b.listing.as_ref().and_then(|l| l.parent.clone()), |s, parent| {
                s.child(
                    button("folder-up", false, t)
                        .child(icon("arrow-up", 16.0, t.text))
                        .tip("上一層", t)
                        .on_tap(cx.listener(move |this, _, _, cx| this.browse_folder(parent.clone(), cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(8.0))
                    .child(app.folder_path_input.clone()),
            )
            .child(
                button("folder-go", false, t)
                    .child("前往")
                    .on_tap(cx.listener(|this, _, _, cx| {
                        let path = this.folder_path_input.read(cx).text().trim().to_owned();
                        this.browse_typed_folder(path, cx);
                    })),
            ),
    );
    if let Some(error) = &b.error {
        area = area.child(div().text_color(t.error).child(error.clone()));
    }
    if b.loading {
        return area
            .child(if b.creating {
                "正在新增資料夾…"
            } else {
                "讀取資料夾中…"
            })
            .into_any_element();
    }
    let Some(l) = &b.listing else {
        return area.into_any_element();
    };
    let roots = l.roots.iter().enumerate().map(|(i, path)| {
        let root = path.clone();
        button(("folder-root", i), root == l.dir, t)
            .child(if i == 0 { "家目錄".to_owned() } else { root.clone() })
            .on_tap(cx.listener(move |this, _, _, cx| this.browse_folder(root.clone(), cx)))
    });
    area = area.child(
        div()
            .id("picker-roots")
            .flex()
            .flex_none()
            .overflow_x_scroll()
            .children(roots),
    );
    if b.creating {
        area = area.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p(px(8.0))
                        .rounded(px(t.control_radius()))
                        .bg(t.muted)
                        .child(app.folder_name_input.clone()),
                )
                .child(
                    button("folder-cancel", false, t)
                        .child("取消")
                        .on_tap(cx.listener(|this, _, _, cx| {
                            if let Some(b) = &mut this.folder_browse {
                                b.creating = false;
                                b.error = None;
                            }
                            cx.notify();
                        })),
                )
                .child(
                    button("folder-create", true, t)
                        .child("建立")
                        .on_tap(cx.listener(|this, _, _, cx| this.create_folder(cx))),
                ),
        );
    }
    let entries = l.entries.iter().enumerate().map(|(i, entry)| {
        let path = entry.path.clone();
        popup_row(
            ("folder-entry", i),
            false,
            t,
            cx.listener(move |this, _, _, cx| this.browse_folder(path.clone(), cx)),
        )
        .min_h(px(40.0))
        .child(icon("folder", 16.0, t.text_muted))
        .child(div().flex_1().min_w_0().truncate().child(entry.name.clone()))
        .child(icon("chevron-right", 14.0, t.text_muted))
    });
    let (env, dir) = (b.env_id.clone(), l.dir.clone());
    area.child(
        div()
            .id(SharedString::from(format!("folder-list-{}", b.seq)))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .when(l.entries.is_empty(), |s| {
                s.p(px(12.0)).text_color(t.text_muted).child("空資料夾")
            })
            .children(entries),
    )
    .when(!b.creating && app.folder_path_input.read(cx).text() == l.dir, |s| {
        s.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .child(
                    button("folder-new", false, t)
                        .child(icon("plus", 15.0, t.text))
                        .child("新增資料夾")
                        .on_tap(cx.listener(|this, _, window, cx| {
                            if let Some(b) = &mut this.folder_browse {
                                b.creating = true;
                                b.error = None;
                            }
                            this.folder_name_input
                                .update(cx, |input, cx| input.set_text(String::new(), cx));
                            window.focus(&this.folder_name_input.focus_handle(cx), cx);
                            cx.notify();
                        })),
                )
                .child(
                    button("folder-use", true, t)
                        .child("使用此資料夾")
                        .on_tap(cx.listener(move |this, _, _, cx| this.set_draft_target(env.clone(), dir.clone(), cx))),
                ),
        )
    })
    .into_any_element()
}

//! Right Surface Drawer (`Subagents` | `Diff` | `Files`).
//! Files click through directly to the in-place Quick Look preview so local/remote policy is 100% unified!

use crate::file_ref::{ParsedFileRef, RefKind, parse_file_ref};
use crate::icons::driver_icon_path;
use crate::ui::{SurfaceTab, TavcodeApp};
use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px, svg};

pub fn render_surface_drawer(
    app: &TavcodeApp,
    _window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let t = app.theme.clone();
    let active_tab = app.drawer_tab;
    let active_thread_id = app.active_thread_id.clone();

    div()
        .w(px(app.drawer_width))
        .flex_none()
        .h_full()
        .bg(t.canvas)
        .border_l_1()
        .border_color(t.border)
        .flex()
        .flex_col()
        // Drawer 40px header with tabs & close button
        .child(
            div()
                .h(px(40.0))
                .px(px(12.0))
                .border_b_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .gap(px(6.0))
                .children(
                    [
                        (SurfaceTab::Subagents, "子代理"),
                        (SurfaceTab::Diff, "變更"),
                        (SurfaceTab::Files, "檔案"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (tab, label))| {
                        let is_sel = active_tab == tab;
                        div()
                            .id(SharedString::from(format!("drawer-tab-{i}")))
                            .h(px(28.0))
                            .px(px(11.0))
                            .rounded(px(999.0))
                            .text_size(px(12.5))
                            .font_weight(if is_sel {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .when(is_sel, |s| {
                                s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                            })
                            .when(!is_sel, |s| {
                                s.text_color(t.text_muted).hover(|h| h.bg(t.hover_overlay()))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_surface(tab, cx);
                            }))
                            .child(label)
                    }),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .id("drawer-close")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drawer_open = false;
                            cx.notify();
                        }))
                        .child(svg().path("icons/x.svg").size(px(15.0)).text_color(t.text_muted)),
                ),
        )
        // Drawer content
        .child(
            div()
                .id("drawer-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(12.0))
                .child(match active_tab {
                    SurfaceTab::Subagents => {
                        let children: Vec<_> = app
                            .threads
                            .iter()
                            .filter(|x| {
                                active_thread_id.is_some()
                                    && x.parent_thread_id == active_thread_id
                            })
                            .cloned()
                            .collect();
                        if children.is_empty() {
                            div()
                                .py(px(32.0))
                                .flex()
                                .justify_center()
                                .text_size(px(13.0))
                                .text_color(t.text_muted)
                                .child("此對話尚無子代理")
                                .into_any_element()
                        } else {
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .children(children.into_iter().enumerate().map(|(i, sub)| {
                                    let sid = sub.id.clone();
                                    div()
                                        .id(SharedString::from(format!("drw-sub-{i}")))
                                        .p(px(10.0))
                                        .rounded(px(t.radius(14.0)))
                                        .bg(t.muted)
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(t.secondary))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_thread(sid.clone(), cx);
                                        }))
                                        .child(svg().path(driver_icon_path(sub.provider_driver)).size(px(15.0)))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(13.0))
                                                .child(SharedString::from(sub.title)),
                                        )
                                }))
                                .into_any_element()
                        }
                    }
                    SurfaceTab::Diff => {
                        if app.diff_files.is_empty() {
                            div()
                                .py(px(32.0))
                                .flex()
                                .justify_center()
                                .text_size(px(13.0))
                                .text_color(t.text_muted)
                                .child("目前沒有未提交變更")
                                .into_any_element()
                        } else {
                            let tid = active_thread_id.clone().unwrap_or_default();
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .children(app.diff_files.iter().enumerate().map(|(i, f)| {
                                    let is_sel = app.selected_diff_path.as_deref() == Some(f.path.as_str());
                                    let path = f.path.clone();
                                    let thread_id = tid.clone();
                                    div()
                                        .id(SharedString::from(format!("drw-diff-{i}")))
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .rounded(px(t.radius(10.0)))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .text_size(px(12.5))
                                        .cursor_pointer()
                                        .when(is_sel, |s| {
                                            s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                        })
                                        .when(!is_sel, |s| s.hover(|h| h.bg(t.hover_overlay())))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.load_diff_file(thread_id.clone(), path.clone());
                                            cx.notify();
                                        }))
                                        .child(div().flex_1().min_w_0().truncate().child(SharedString::from(f.path.clone())))
                                        .child(div().text_color(t.success).child(SharedString::from(format!("+{}", f.added))))
                                        .child(div().text_color(t.error).child(SharedString::from(format!("-{}", f.removed))))
                                }))
                                .when(!app.selected_diff_content.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .mt(px(8.0))
                                            .p(px(10.0))
                                            .rounded(px(t.radius(12.0)))
                                            .bg(t.code_background)
                                            .font_family(crate::theme::FONT_MONO)
                                            .text_size(px(11.5))
                                            .flex()
                                            .flex_col()
                                            .children(app.selected_diff_content.lines().take(300).map(|line| {
                                                let color = if line.starts_with('+') && !line.starts_with("+++") {
                                                    t.success
                                                } else if line.starts_with('-') && !line.starts_with("---") {
                                                    t.error
                                                } else if line.starts_with("@@") {
                                                    t.accent
                                                } else {
                                                    t.code_foreground
                                                };
                                                div().text_color(color).child(SharedString::from(line.to_string()))
                                            })),
                                    )
                                })
                                .into_any_element()
                        }
                    }
                    SurfaceTab::Files => {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .when(!app.drawer_files_dir.is_empty(), |el| {
                                el.child(
                                    div()
                                        .id("drw-files-up")
                                        .h(px(30.0))
                                        .px(px(10.0))
                                        .rounded(px(t.radius(10.0)))
                                        .bg(t.muted)
                                        .text_size(px(12.5))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some((parent, _)) = this.drawer_files_dir.rsplit_once('/') {
                                                this.drawer_files_dir = parent.to_string();
                                            } else {
                                                this.drawer_files_dir.clear();
                                            }
                                            this.refresh_drawer_data();
                                            cx.notify();
                                        }))
                                        .child("← 上一層"),
                                )
                            })
                            .children(app.drawer_files.iter().enumerate().map(|(i, entry)| {
                                let is_dir = entry.is_directory;
                                let p = entry.path.clone();
                                let n = entry.name.clone();
                                let n_click = n.clone();
                                div()
                                    .id(SharedString::from(format!("drw-file-{i}")))
                                    .h(px(32.0))
                                    .px(px(10.0))
                                    .rounded(px(t.radius(10.0)))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_size(px(13.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.hover_overlay()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if is_dir {
                                            this.drawer_files_dir = p.clone();
                                            this.refresh_drawer_data();
                                            cx.notify();
                                        } else {
                                            let fr = parse_file_ref(&p, "").unwrap_or(ParsedFileRef {
                                                path: p.clone(),
                                                name: n_click.clone(),
                                                ext: String::new(),
                                                kind: RefKind::File,
                                                line: None,
                                                end_line: None,
                                            });
                                            this.open_quick_look(fr, None, cx);
                                        }
                                    }))
                                    .child(
                                        svg()
                                            .path(if is_dir {
                                                "icons/folder.svg"
                                            } else {
                                                "icons/file-text.svg"
                                            })
                                            .size(px(14.0))
                                            .text_color(if is_dir { t.accent } else { t.text_muted }),
                                    )
                                    .child(div().flex_1().min_w_0().truncate().child(SharedString::from(n)))
                            }))
                            .into_any_element()
                    }
                }),
        )
}

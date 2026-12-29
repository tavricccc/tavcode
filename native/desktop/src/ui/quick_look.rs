//! In-Place Quick Look Preview Modal for all agent-mentioned folders, paths, files, and images.
//!
//! Strictly enforces the acceptance requirements:
//! - Folders: list entries via owning device API, drill down, go back, never blank `file://` page.
//! - Files & Code: inline preview with line numbers and highlighted target line range.
//! - Images: inline preview loaded via owning device API.
//! - Local desktop (`is_local_device`): NEVER shows Download; files offer 「開啟」 & 「在檔案總管中顯示」;
//!   folders offer 「在檔案總管中開啟」.
//! - Remote device (`!is_local_device`): offers 「下載」 for files and NEVER opens a local path.
//! - Never auto-executes any file or script.

use crate::ui::{QuickLookBody, TavcodeApp};
use gpui::{
    ClipboardItem, Context, FontWeight, MouseButton, ObjectFit, SharedString, Window, div, img,
    prelude::*, px, rgba, svg,
};

pub fn render_quick_look(
    app: &TavcodeApp,
    _window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let Some(ql) = app.quick_look.clone() else {
        return div().into_any_element();
    };
    let t = app.theme.clone();
    let caps = ql.capabilities;
    let authorized = ql.authorized
        && !ql.resolved_path.is_empty()
        && !matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_));
    let can_go_back = ql.parent_subpath.is_some();
    let path_for_copy = ql.resolved_path.clone();
    let subtitle = if ql.resolved_path.is_empty() {
        ql.anchor_path.clone()
    } else {
        ql.resolved_path.clone()
    };

    div()
        .id("quick-look-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x00000055))
        .flex()
        .items_center()
        .justify_center()
        .on_click(cx.listener(|this, _, _, cx| {
            this.quick_look = None;
            cx.notify();
        }))
        .child(
            div()
                .id("quick-look-dialog")
                .w(px(820.0))
                .h(px(600.0))
                .max_w(gpui::relative(0.9))
                .max_h(gpui::relative(0.86))
                .rounded(px(t.radius(24.0)))
                .bg(t.surface)
                .border_1()
                .border_color(t.border)
                .flex()
                .flex_col()
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                // Header
                .child(
                    div()
                        .h(px(52.0))
                        .px(px(16.0))
                        .border_b_1()
                        .border_color(t.border)
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .when(can_go_back, |el| {
                            el.child(
                                div()
                                    .id("ql-back")
                                    .px(px(10.0))
                                    .h(px(28.0))
                                    .rounded(px(999.0))
                                    .bg(t.secondary)
                                    .text_size(px(12.5))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.quick_look_go_back(cx);
                                    }))
                                    .child("← 返回"),
                            )
                        })
                        .child(
                            svg()
                                .path(if ql.is_folder {
                                    "icons/folder.svg"
                                } else {
                                    "icons/file-text.svg"
                                })
                                .size(px(16.0))
                                .text_color(t.accent),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(px(14.0))
                                        .truncate()
                                        .child(SharedString::from(ql.display_name.clone())),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(t.text_muted)
                                        .truncate()
                                        .child(SharedString::from(subtitle)),
                                ),
                        )
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(999.0))
                                .bg(t.muted)
                                .text_size(px(11.5))
                                .text_color(t.text_muted)
                                .child(if caps.is_local_device {
                                    "本機裝置"
                                } else {
                                    "遠端裝置"
                                }),
                        )
                        .child(
                            div()
                                .id("ql-close")
                                .w(px(30.0))
                                .h(px(30.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.quick_look = None;
                                    cx.notify();
                                }))
                                .child(svg().path("icons/x.svg").size(px(16.0)).text_color(t.text_muted)),
                        ),
                )
                // Body
                .child(
                    div()
                        .id("ql-body-scroll")
                        .track_scroll(&app.ql_scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(16.0))
                        .child(match ql.body {
                            QuickLookBody::Loading => div()
                                .py(px(48.0))
                                .flex()
                                .justify_center()
                                .text_color(t.text_muted)
                                .child("讀取預覽中…")
                                .into_any_element(),
                            QuickLookBody::Folder { entries, .. } => {
                                if entries.is_empty() {
                                    div()
                                        .py(px(40.0))
                                        .flex()
                                        .justify_center()
                                        .text_color(t.text_muted)
                                        .child("此資料夾目前沒有檔案")
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .children(entries.into_iter().enumerate().map(|(i, entry)| {
                                            let next_sub = entry.subpath.clone();
                                            let next_name = entry.name.clone();
                                            let is_dir = entry.is_directory;
                                            div()
                                                .id(SharedString::from(format!("ql-dir-{i}")))
                                                .h(px(36.0))
                                                .px(px(12.0))
                                                .rounded(px(t.radius(12.0)))
                                                .flex()
                                                .items_center()
                                                .gap(px(10.0))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(t.hover_overlay()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.navigate_quick_look_subpath(
                                                        next_sub.clone(),
                                                        next_name.clone(),
                                                        is_dir,
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    svg()
                                                        .path(if entry.is_directory {
                                                            "icons/folder.svg"
                                                        } else {
                                                            "icons/file-text.svg"
                                                        })
                                                        .size(px(15.0))
                                                        .text_color(if entry.is_directory {
                                                            t.accent
                                                        } else {
                                                            t.text_muted
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(SharedString::from(entry.name)),
                                                )
                                                .when_some(entry.size, |el, sz| {
                                                    el.child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(t.text_muted)
                                                            .child(SharedString::from(format!(
                                                                "{sz} B"
                                                            ))),
                                                    )
                                                })
                                        }))
                                        .into_any_element()
                                }
                            }
                            QuickLookBody::TextFile {
                                content,
                                truncated,
                                target_line,
                                end_line,
                            } => {
                                let all_lines: Vec<&str> = content.lines().collect();
                                let total_lines = all_lines.len();
                                let hi_start = target_line.unwrap_or(0) as usize;
                                let hi_end = end_line.unwrap_or(target_line.unwrap_or(0)) as usize;
                                const MAX_WINDOW: usize = 1500;
                                let (win_start, win_end, windowed) = if total_lines > MAX_WINDOW {
                                    if hi_start > 0 {
                                        let s = hi_start.saturating_sub(400).max(1);
                                        let e = (s + MAX_WINDOW - 1).min(total_lines);
                                        (s, e, true)
                                    } else {
                                        (1, MAX_WINDOW, true)
                                    }
                                } else {
                                    (1, total_lines, false)
                                };
                                let lines: Vec<(usize, String)> = if total_lines == 0 {
                                    Vec::new()
                                } else {
                                    all_lines[win_start - 1..win_end]
                                        .iter()
                                        .enumerate()
                                        .map(|(i, l)| (win_start + i, (*l).to_string()))
                                        .collect()
                                };
                                let target_out_of_range = hi_start > total_lines && total_lines > 0;
                                div()
                                    .flex()
                                    .flex_col()
                                    .font_family(crate::theme::FONT_MONO)
                                    .text_size(px(12.5))
                                    .when(truncated || windowed || target_out_of_range, |el| {
                                        let msg = if target_out_of_range {
                                            format!(
                                                "目標行號 L{hi_start} 超出已載入範圍（共 {total_lines} 行{}）",
                                                if truncated { "，檔案過長已截斷" } else { "" }
                                            )
                                        } else if windowed && hi_start > 0 {
                                            format!(
                                                "已定位至第 {hi_start} 行（顯示第 {win_start}–{win_end} / 共 {total_lines} 行）"
                                            )
                                        } else if windowed {
                                            format!(
                                                "檔案行數較多，目前顯示第 {win_start}–{win_end} / 共 {total_lines} 行"
                                            )
                                        } else {
                                            "檔案過長，已截斷顯示前段內容".to_string()
                                        };
                                        el.child(
                                            div()
                                                .mb(px(8.0))
                                                .px(px(10.0))
                                                .py(px(6.0))
                                                .rounded(px(8.0))
                                                .bg(t.muted)
                                                .text_color(t.warning)
                                                .child(SharedString::from(msg)),
                                        )
                                    })
                                    .children(lines.into_iter().map(|(lineno, line_str)| {
                                        let highlighted =
                                            hi_start > 0 && lineno >= hi_start && lineno <= hi_end;
                                        div()
                                            .flex()
                                            .gap(px(12.0))
                                            .px(px(8.0))
                                            .py(px(1.5))
                                            .when(highlighted, |s| s.bg(t.accent_surface))
                                            .child(
                                                div()
                                                    .w(px(46.0))
                                                    .flex_none()
                                                    .text_color(if highlighted {
                                                        t.accent
                                                    } else {
                                                        t.text_muted
                                                    })
                                                    .child(SharedString::from(format!("{lineno:>5}"))),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_color(t.code_foreground)
                                                    .child(SharedString::from(line_str)),
                                            )
                                    }))
                                    .into_any_element()
                            }
                            QuickLookBody::Image {
                                mime_type,
                                bytes_len,
                                gpui_image,
                                dimensions,
                                ..
                            } => {
                                let dim_str = dimensions
                                    .map(|(w, h)| format!("{w} × {h} px"))
                                    .unwrap_or_else(|| "向量 / 圖片".to_string());
                                div()
                                    .w_full()
                                    .py(px(12.0))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(if let Some(arc_img) = gpui_image {
                                        div()
                                            .w_full()
                                            .h(px(410.0))
                                            .rounded(px(t.radius(14.0)))
                                            .bg(t.muted)
                                            .p(px(10.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .overflow_hidden()
                                            .child(
                                                img(arc_img)
                                                    .max_w_full()
                                                    .max_h_full()
                                                    .object_fit(ObjectFit::Contain),
                                            )
                                            .into_any_element()
                                    } else {
                                        div()
                                            .w_full()
                                            .py(px(48.0))
                                            .rounded(px(t.radius(14.0)))
                                            .bg(t.muted)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(t.error)
                                            .child("無法解碼圖片內容（檔案可能損毀或格式不支援）")
                                            .into_any_element()
                                    })
                                    .child(
                                        div()
                                            .px(px(12.0))
                                            .py(px(5.0))
                                            .rounded(px(999.0))
                                            .bg(t.muted)
                                            .text_size(px(12.0))
                                            .text_color(t.text_muted)
                                            .child(SharedString::from(format!(
                                                "{mime_type} · {dim_str} · {:.1} KB",
                                                bytes_len as f64 / 1024.0
                                            ))),
                                    )
                                    .into_any_element()
                            }
                            QuickLookBody::Unsupported { reason } => div()
                                .py(px(40.0))
                                .flex()
                                .justify_center()
                                .text_color(t.text_muted)
                                .child(SharedString::from(reason))
                                .into_any_element(),
                            QuickLookBody::Error(err) => div()
                                .py(px(40.0))
                                .flex()
                                .justify_center()
                                .text_color(t.error)
                                .child(SharedString::from(err))
                                .into_any_element(),
                        }),
                )
                // Footer action bar obeying strict local vs remote policy
                .child(
                    div()
                        .h(px(54.0))
                        .px(px(16.0))
                        .border_t_1()
                        .border_color(t.border)
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .when(authorized, |el| {
                            el.child(
                                div()
                                    .id("ql-copy-path")
                                    .h(px(34.0))
                                    .px(px(14.0))
                                    .rounded(px(999.0))
                                    .bg(t.secondary)
                                    .text_color(t.text)
                                    .text_size(px(13.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            path_for_copy.clone(),
                                        ));
                                        this.toast("已複製路徑", false);
                                        cx.notify();
                                    }))
                                    .child(svg().path("icons/copy.svg").size(px(14.0)).text_color(t.text_muted))
                                    .child("複製路徑"),
                            )
                        })
                        // Local file: 開啟 + 在檔案總管中顯示 (NEVER Download!)
                        .when(authorized && caps.can_reveal_in_explorer, |el| {
                            el.child(
                                div()
                                    .id("ql-local-reveal")
                                    .h(px(34.0))
                                    .px(px(14.0))
                                    .rounded(px(999.0))
                                    .bg(t.secondary)
                                    .text_color(t.text)
                                    .text_size(px(13.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.quick_look_local_reveal();
                                        cx.notify();
                                    }))
                                    .child(svg().path("icons/folder.svg").size(px(14.0)).text_color(t.text_muted))
                                    .child("在檔案總管中顯示"),
                            )
                        })
                        .when(authorized && caps.can_open_in_os, |el| {
                            el.child(
                                div()
                                    .id("ql-local-open")
                                    .h(px(34.0))
                                    .px(px(16.0))
                                    .rounded(px(999.0))
                                    .bg(t.accent)
                                    .text_color(t.accent_foreground)
                                    .text_size(px(13.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.quick_look_local_open();
                                        cx.notify();
                                    }))
                                    .child(
                                        svg()
                                            .path("icons/external-link.svg")
                                            .size(px(14.0))
                                            .text_color(t.accent_foreground),
                                    )
                                    .child("開啟"),
                            )
                        })
                        // Local folder: 在檔案總管中開啟 (NEVER Download!)
                        .when(authorized && caps.can_open_folder_in_explorer, |el| {
                            el.child(
                                div()
                                    .id("ql-local-open-folder")
                                    .h(px(34.0))
                                    .px(px(16.0))
                                    .rounded(px(999.0))
                                    .bg(t.accent)
                                    .text_color(t.accent_foreground)
                                    .text_size(px(13.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.quick_look_local_open_folder();
                                        cx.notify();
                                    }))
                                    .child(
                                        svg()
                                            .path("icons/folder.svg")
                                            .size(px(14.0))
                                            .text_color(t.accent_foreground),
                                    )
                                    .child("在檔案總管中開啟"),
                            )
                        })
                        // Remote file ONLY: 下載 (NEVER local OS open!)
                        .when(authorized && caps.can_download, |el| {
                            el.child(
                                div()
                                    .id("ql-remote-download")
                                    .h(px(34.0))
                                    .px(px(16.0))
                                    .rounded(px(999.0))
                                    .bg(t.accent)
                                    .text_color(t.accent_foreground)
                                    .text_size(px(13.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.quick_look_remote_download();
                                        cx.notify();
                                    }))
                                    .child(
                                        svg()
                                            .path("icons/download.svg")
                                            .size(px(14.0))
                                            .text_color(t.accent_foreground),
                                    )
                                    .child("下載"),
                            )
                        }),
                ),
        )
        .into_any_element()
}

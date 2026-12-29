//! In-Drawer Quick Look Preview matching `apps/web/src/components/FilePreview.tsx`
//! and `conversationFiles.css`.
//!
//! Strictly preserves local-vs-remote security policy:
//! - Folders: breadcrumbs + entry list via owning device API, drill down, go back.
//! - Files: Markdown preview (with `預覽`/`原始碼` toggle), CSV/TSV table (with `預覽`/`原始碼` toggle),
//!   plain/code source with highlighted target line range (`mark`), auto-scrolled to target line.
//! - Images: fit-to-container or zoomed (`135%`), gallery prev/next counter, supports both daemon files and data URLs.
//! - Local desktop (`is_local_device`): NEVER shows Download; files offer 「開啟」 & 「在檔案總管中顯示」;
//!   folders offer 「在檔案總管中開啟」.
//! - Remote device (`!is_local_device`): offers 「下載原檔」 for files and NEVER opens a local path.

use crate::theme::FONT_MONO;
use crate::ui::drawer::PreviewTarget;
use crate::ui::messages::{render_markdown_document, rgba_alpha};
use crate::ui::{QuickLookBody, TavcodeApp};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, ObjectFit, SharedString, Window, div, img,
    prelude::*, px, rgb, svg,
};

fn format_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

fn is_markdown_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".mdx") || lower.ends_with(".markdown")
}

fn is_csv_or_tsv(name: &str) -> Option<char> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".csv") {
        Some(',')
    } else if lower.ends_with(".tsv") {
        Some('\t')
    } else {
        None
    }
}

/// Simple RFC-4180 CSV/TSV parser (up to 500 rows, 100 columns), matching `delimited` in web.
fn parse_delimited(text: &str, sep: char) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.is_empty() {
            in_quotes = true;
        } else if c == sep {
            if row.len() < 100 {
                row.push(std::mem::take(&mut cell));
            } else {
                cell.clear();
            }
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            if row.len() < 100 {
                row.push(std::mem::take(&mut cell));
            }
            if !(row.len() == 1 && row[0].is_empty()) {
                rows.push(std::mem::take(&mut row));
                if rows.len() >= 500 {
                    break;
                }
            } else {
                row.clear();
            }
        } else {
            cell.push(c);
        }
    }
    if (!cell.is_empty() || !row.is_empty()) && rows.len() < 500 {
        if row.len() < 100 {
            row.push(cell);
        }
        rows.push(row);
    }
    rows
}

/// Kept as an empty no-op because Quick Look renders inside `SurfaceDrawer` (matching Electron/web).
pub fn render_quick_look(
    _app: &TavcodeApp,
    _window: &mut Window,
    _cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    div()
}

pub(crate) fn render_quick_look_in_drawer(
    app: &TavcodeApp,
    gallery: &[PreviewTarget],
    gallery_index: usize,
    _window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let t = app.theme.clone();
    let Some(ql) = app.quick_look.clone() else {
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.0))
            .text_color(t.text_muted)
            .child("讀取中…")
            .into_any_element();
    };

    let caps = ql.capabilities;
    let authorized = ql.authorized
        && !ql.resolved_path.is_empty()
        && !matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_));
    let can_go_back = ql.parent_subpath.is_some();
    let is_image = !ql.is_folder && matches!(ql.body, QuickLookBody::Image { .. });
    let has_gallery = !ql.is_folder && ql.subpath.is_empty() && gallery.len() > 1;
    let is_data_url = ql.anchor_path.starts_with("data:")
        || gallery
            .get(gallery_index)
            .is_some_and(|g| g.data_url.is_some());

    let line_suffix = match &ql.body {
        QuickLookBody::TextFile {
            target_line: Some(s),
            end_line: Some(e),
            ..
        } if *e > *s => format!(" · L{s}–{e}"),
        QuickLookBody::TextFile {
            target_line: Some(s),
            ..
        } => format!(" · L{s}"),
        _ => String::new(),
    };

    let has_rich_toggle = !ql.is_folder
        && matches!(ql.body, QuickLookBody::TextFile { .. })
        && (is_markdown_name(&ql.display_name) || is_csv_or_tsv(&ql.display_name).is_some());
    let source_mode = app.drawer_state.ql_source_mode;
    let zoomed = app.drawer_state.ql_zoomed;

    let path_for_copy = if ql.resolved_path.is_empty() {
        ql.anchor_path.clone()
    } else {
        ql.resolved_path.clone()
    };

    let icon_btn = |id: &'static str, icon: &'static str, on_click: Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>| {
        div()
            .id(id)
            .w(px(30.0))
            .h(px(30.0))
            .rounded(px(999.0))
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .cursor_pointer()
            .hover(|s| s.bg(t.muted))
            .on_click(move |ev, w, cx| on_click(ev, w, cx))
            .child(svg().path(icon).size(px(16.0)).text_color(t.text_muted))
    };

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .text_color(t.text)
        .text_size(px(13.0))
        // .file-preview > header
        .child(
            div()
                .flex_none()
                .px(px(12.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .gap(px(6.0))
                .when(can_go_back, |el| {
                    el.child(icon_btn(
                        "ql-back",
                        "icons/arrow-left.svg",
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.quick_look_go_back(cx);
                        })),
                    ))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.0))
                        .truncate()
                        .child(SharedString::from(format!("{}{}", ql.display_name, line_suffix))),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        // Gallery navigation
                        .when(has_gallery, |el| {
                            let prev_i = gallery_index as isize - 1;
                            let next_i = gallery_index as isize + 1;
                            let total = gallery.len();
                            el.child(icon_btn(
                                "ql-gal-prev",
                                "icons/chevron-left.svg",
                                Box::new(cx.listener(move |this, _, _, cx| {
                                    this.set_preview_gallery_index(prev_i, cx);
                                })),
                            ))
                            .child(
                                div()
                                    .px(px(4.0))
                                    .text_size(px(12.0))
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(format!(
                                        "{} / {}",
                                        gallery_index + 1,
                                        total
                                    ))),
                            )
                            .child(icon_btn(
                                "ql-gal-next",
                                "icons/chevron-right.svg",
                                Box::new(cx.listener(move |this, _, _, cx| {
                                    this.set_preview_gallery_index(next_i, cx);
                                })),
                            ))
                        })
                        // Zoom toggle for images
                        .when(is_image, |el| {
                            el.child(icon_btn(
                                "ql-zoom",
                                if zoomed {
                                    "icons/zoom-out.svg"
                                } else {
                                    "icons/zoom-in.svg"
                                },
                                Box::new(cx.listener(|this, _, _, cx| {
                                    this.drawer_state.ql_zoomed = !this.drawer_state.ql_zoomed;
                                    cx.notify();
                                })),
                            ))
                        })
                        // Preview / Source toggle for Markdown & CSV
                        .when(has_rich_toggle, |el| {
                            el.child(
                                div()
                                    .id("ql-toggle-source")
                                    .h(px(30.0))
                                    .px(px(8.0))
                                    .rounded(px(999.0))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text_muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.muted).text_color(t.text))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.drawer_state.ql_source_mode =
                                            !this.drawer_state.ql_source_mode;
                                        cx.notify();
                                    }))
                                    .child(if source_mode { "預覽" } else { "原始碼" }),
                            )
                        })
                        // Local file: Open in OS
                        .when(authorized && caps.can_open_in_os, |el| {
                            el.child(icon_btn(
                                "ql-local-open",
                                "icons/external-link.svg",
                                Box::new(cx.listener(|this, _, _, cx| {
                                    this.quick_look_local_open();
                                    cx.notify();
                                })),
                            ))
                        })
                        // Local file: Reveal in Explorer
                        .when(authorized && caps.can_reveal_in_explorer, |el| {
                            el.child(icon_btn(
                                "ql-local-reveal",
                                "icons/folder-open.svg",
                                Box::new(cx.listener(|this, _, _, cx| {
                                    this.quick_look_local_reveal();
                                    cx.notify();
                                })),
                            ))
                        })
                        // Local folder: Open folder in Explorer
                        .when(authorized && caps.can_open_folder_in_explorer, |el| {
                            el.child(icon_btn(
                                "ql-local-open-folder",
                                "icons/folder-open.svg",
                                Box::new(cx.listener(|this, _, _, cx| {
                                    this.quick_look_local_open_folder();
                                    cx.notify();
                                })),
                            ))
                        })
                        // Remote file ONLY: Download
                        .when(authorized && !ql.is_folder && caps.can_download, |el| {
                            el.child(icon_btn(
                                "ql-remote-download",
                                "icons/download.svg",
                                Box::new(cx.listener(|this, _, _, cx| {
                                    this.quick_look_remote_download();
                                    cx.notify();
                                })),
                            ))
                        })
                        // Copy path
                        .when(authorized && !is_data_url, |el| {
                            el.child(icon_btn(
                                "ql-copy-path",
                                "icons/copy.svg",
                                Box::new(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        path_for_copy.clone(),
                                    ));
                                    this.toast("已複製路徑", false);
                                    cx.notify();
                                })),
                            ))
                        }),
                ),
        )
        // .file-preview > article
        .child(match ql.body {
            QuickLookBody::Loading => div()
                .flex_1()
                .p(px(14.0))
                .text_color(t.text_muted)
                .child("讀取中…")
                .into_any_element(),
            QuickLookBody::Error(err) => div()
                .flex_1()
                .p(px(14.0))
                .child(
                    div()
                        .p(px(14.0))
                        .rounded(px(t.radius(10.0)))
                        .bg(rgba_alpha(t.error, 0.10))
                        .text_color(t.error)
                        .text_size(px(13.0))
                        .line_height(px(19.5))
                        .child(SharedString::from(err)),
                )
                .into_any_element(),
            QuickLookBody::Unsupported { reason } => div()
                .flex_1()
                .p(px(14.0))
                .text_color(t.text_muted)
                .child(SharedString::from(reason))
                .into_any_element(),
            QuickLookBody::Folder { entries, .. } => {
                let root_name = ql
                    .anchor_path
                    .trim_end_matches(['/', '\\'])
                    .rsplit(['/', '\\'])
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&ql.anchor_path)
                    .to_string();
                let segments: Vec<String> = ql
                    .subpath
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect();
                let at_root = segments.is_empty();

                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    // Breadcrumbs
                    .child(
                        div()
                            .flex_none()
                            .px(px(12.0))
                            .py(px(8.0))
                            .border_b_1()
                            .border_color(t.border)
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(2.0))
                            .text_size(px(12.0))
                            .child({
                                let rname = root_name.clone();
                                div()
                                    .id("ql-crumb-root")
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(6.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if at_root { t.text } else { t.text_muted })
                                    .when(!at_root, |s| {
                                        s.cursor_pointer()
                                            .hover(|h| h.bg(t.muted).text_color(t.text))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.navigate_quick_look_subpath(
                                                    String::new(),
                                                    rname.clone(),
                                                    true,
                                                    cx,
                                                );
                                            }))
                                    })
                                    .child(SharedString::from(root_name))
                            })
                            .children(segments.iter().enumerate().flat_map(|(si, seg)| {
                                let is_cur = si + 1 == segments.len();
                                let target_sub = segments[..=si].join("/");
                                let target_name = seg.clone();
                                vec![
                                    svg()
                                        .path("icons/chevron-right.svg")
                                        .size(px(13.0))
                                        .text_color(rgba_alpha(t.text_muted, 0.45))
                                        .into_any_element(),
                                    div()
                                        .id(SharedString::from(format!("ql-crumb-{si}")))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(6.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if is_cur { t.text } else { t.text_muted })
                                        .when(!is_cur, |s| {
                                            s.cursor_pointer()
                                                .hover(|h| h.bg(t.muted).text_color(t.text))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.navigate_quick_look_subpath(
                                                        target_sub.clone(),
                                                        target_name.clone(),
                                                        true,
                                                        cx,
                                                    );
                                                }))
                                        })
                                        .child(SharedString::from(seg.clone()))
                                        .into_any_element(),
                                ]
                            })),
                    )
                    // Folder entry list
                    .child(
                        div()
                            .id("ql-folder-scroll")
                            .track_scroll(&app.ql_scroll)
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p(px(8.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(if entries.is_empty() {
                                div()
                                    .py(px(28.0))
                                    .flex()
                                    .justify_center()
                                    .text_size(px(12.5))
                                    .text_color(t.text_muted)
                                    .child("此資料夾為空")
                                    .into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .children(entries.into_iter().enumerate().map(|(i, entry)| {
                                        let next_sub = entry.subpath.clone();
                                        let next_name = entry.name.clone();
                                        let is_dir = entry.is_directory;
                                        let is_img = entry.is_image.unwrap_or(false);
                                        let (icon, icon_color) = if is_dir {
                                            ("icons/folder.svg", t.accent)
                                        } else if is_img {
                                            ("icons/image.svg", rgb(0xDB4778))
                                        } else {
                                            ("icons/file-code-2.svg", t.text_muted)
                                        };
                                        div()
                                            .id(SharedString::from(format!("ql-dir-{i}")))
                                            .w_full()
                                            .px(px(10.0))
                                            .py(px(7.0))
                                            .rounded(px(t.radius(10.0)))
                                            .flex()
                                            .items_center()
                                            .gap(px(9.0))
                                            .text_size(px(13.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.muted))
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
                                                    .path(icon)
                                                    .size(px(15.0))
                                                    .text_color(icon_color),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(SharedString::from(entry.name)),
                                            )
                                            .when(!is_dir && entry.size.is_some(), |el| {
                                                el.child(
                                                    div()
                                                        .flex_none()
                                                        .text_size(px(11.5))
                                                        .text_color(t.text_muted)
                                                        .child(SharedString::from(
                                                            format_file_size(entry.size.unwrap()),
                                                        )),
                                                )
                                            })
                                            .when(is_dir, |el| {
                                                el.child(
                                                    svg()
                                                        .path("icons/chevron-right.svg")
                                                        .size(px(14.0))
                                                        .text_color(rgba_alpha(t.text_muted, 0.5)),
                                                )
                                            })
                                    }))
                                    .into_any_element()
                            }),
                    )
                    .into_any_element()
            }
            QuickLookBody::Image {
                gpui_image,
                dimensions,
                ..
            } => {
                if let Some(arc_img) = gpui_image {
                    if zoomed {
                        let (w, h) = dimensions
                            .map(|(dw, dh)| ((dw as f32 * 1.35).max(600.0), (dh as f32 * 1.35).max(400.0)))
                            .unwrap_or((800.0, 600.0));
                        div()
                            .id("ql-img-zoomed-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_scroll()
                            .p(px(8.0))
                            .child(
                                div()
                                    .id("ql-img-zoom-click")
                                    .w(px(w))
                                    .h(px(h))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.drawer_state.ql_zoomed = false;
                                        cx.notify();
                                    }))
                                    .child(
                                        img(arc_img)
                                            .size_full()
                                            .rounded(px(t.radius(8.0)))
                                            .object_fit(ObjectFit::Contain),
                                    ),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .id("ql-img-fit-click")
                            .flex_1()
                            .min_h_0()
                            .p(px(8.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.drawer_state.ql_zoomed = true;
                                cx.notify();
                            }))
                            .child(
                                img(arc_img)
                                    .max_w_full()
                                    .max_h_full()
                                    .rounded(px(t.radius(8.0)))
                                    .object_fit(ObjectFit::Contain),
                            )
                            .into_any_element()
                    }
                } else {
                    div()
                        .flex_1()
                        .p(px(14.0))
                        .text_color(t.error)
                        .child("無法解碼圖片內容")
                        .into_any_element()
                }
            }
            QuickLookBody::TextFile {
                content,
                truncated,
                target_line,
                end_line,
            } => {
                // Rich Markdown preview when `!source_mode`
                if !source_mode && is_markdown_name(&ql.display_name) {
                    div()
                        .id("ql-md-scroll")
                        .track_scroll(&app.ql_scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(14.0))
                        .child(render_markdown_document(app, &content, "ql-md", &t, cx))
                        .into_any_element()
                } else if let Some(sep) = (!source_mode).then(|| is_csv_or_tsv(&ql.display_name)).flatten() {
                    // Rich CSV/TSV table preview when `!source_mode`
                    let rows = parse_delimited(&content, sep);
                    div()
                        .id("ql-csv-scroll")
                        .track_scroll(&app.ql_scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_scroll()
                        .p(px(14.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(t.text_muted)
                                .child("最多 500 列、100 欄"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .border_t_1()
                                .border_l_1()
                                .border_color(t.border)
                                .children(rows.into_iter().map(|row| {
                                    div().flex().flex_row().children(row.into_iter().map(
                                        |cell| {
                                            div()
                                                .min_w(px(80.0))
                                                .px(px(10.0))
                                                .py(px(5.0))
                                                .border_r_1()
                                                .border_b_1()
                                                .border_color(t.border)
                                                .text_size(px(12.5))
                                                .child(SharedString::from(cell))
                                        },
                                    ))
                                })),
                        )
                        .into_any_element()
                } else {
                    // Source / Code preview matching FilePreview.tsx `Source`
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
                    let out_of_range = hi_start > total_lines && total_lines > 0;

                    div()
                        .id("ql-body-scroll")
                        .track_scroll(&app.ql_scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(14.0))
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .line_height(px(19.8))
                        .flex()
                        .flex_col()
                        .when(truncated || windowed || out_of_range, |el| {
                            let msg = if out_of_range {
                                format!("預覽範圍內沒有第 {hi_start} 行")
                            } else if windowed {
                                format!("顯示第 {win_start}–{win_end} / 共 {total_lines} 行")
                            } else {
                                "只顯示前 512 KB".to_string()
                            };
                            el.child(
                                div()
                                    .mb(px(8.0))
                                    .text_size(px(12.5))
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(msg)),
                            )
                        })
                        .children(lines.into_iter().map(|(lineno, line_str)| {
                            let highlighted =
                                hi_start > 0 && lineno >= hi_start && lineno <= hi_end;
                            div()
                                .w_full()
                                .px(px(4.0))
                                .rounded(px(3.0))
                                .when(highlighted, |s| {
                                    s.bg(t.accent_surface).border_1().border_color(t.accent)
                                })
                                .text_color(t.text)
                                .child(SharedString::from(if line_str.is_empty() {
                                    " ".to_string()
                                } else {
                                    line_str
                                }))
                        }))
                        .into_any_element()
                }
            }
        })
        .into_any_element()
}

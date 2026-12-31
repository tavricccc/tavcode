//! In-Drawer Quick Look Preview & Full-Window Image Lightbox.
//!
//! Features:
//! - Folders: breadcrumbs + entry list via owning device API, drill down, go back.
//! - Files: Markdown preview & CSV/TSV table (with `預覽`/`原始碼` toggle),
//!   monospace source view (with TC fallback), line numbers, click/Shift+click line selection,
//!   inline text search with match counter & prev/next auto-scroll jump, copy selected/all content.
//! - PDF pages, office text and tables, HTML pages as pictures, audio and video.
//! - Images: smooth wheel zoom (`25%`–`600%`), click-drag pan, double-click fit ↔ 200%,
//!   full-window Lightbox overlay, gallery prev/next counter, supports daemon files and data URLs.
//! - Strict local-vs-remote security policy:
//!   * Local desktop (`is_local_device`): NEVER shows Download; files offer Open & Reveal; folders offer Open Folder.
//!   * Remote device (`!is_local_device`): offers Download for files and NEVER opens a local path.

use crate::theme::{ThemeTokens, font_mono};
use crate::ui::phone::sheet::SheetHandle;
use crate::ui::drawer::{DrawerTabKind, PreviewTarget};
use crate::ui::messages::{render_markdown_document, rgba_alpha};
use crate::ui::parts::{TooltipExt, alpha, caption_space, full_width_of_content, icon, icon_button};
use crate::media;
use crate::platform::{Feature, MediaPlayer, supports};
use crate::video::Video;
use crate::document::{MAX_COLUMNS, MAX_ROWS, Section, SectionContent};
use crate::ui::html_card::{file_key, is_html_name, picture};
use crate::ui::{QuickLookBody, TavcodeApp};
use gpui::{
    AnyElement, ClipboardItem, Context, CursorStyle, FontWeight, DispatchPhase, MouseButton,
    MouseDownEvent, ObjectFit, ScrollEvent, SharedString, Window, canvas, div, img, prelude::*, px, rgb, rgba,
};
use std::collections::HashSet;
use std::sync::Arc;

// Keep short axes centred and never let a drag lose the picture off-screen.
fn image_layout(
    dimensions: Option<(u32, u32)>, width: f32, height: f32,
    zoom: f32, pan_x: f32, pan_y: f32,
) -> (f32, f32, f32, f32) {
    let (w, h) = match dimensions {
        Some((w, h)) if w > 0 && h > 0 => (w as f32, h as f32),
        _ => (width, height),
    };
    let scale = (width / w).min(height / h).min(1.0) * zoom;
    let (w, h) = (w * scale, h * scale);
    let dx = ((w - width) / 2.0).max(0.0);
    let dy = ((h - height) / 2.0).max(0.0);
    (w, h, pan_x.clamp(-dx, dx), pan_y.clamp(-dy, dy))
}

#[test]
fn fit_and_pan_preserve_aspect_and_keep_short_axis_centered() {
    assert_eq!(image_layout(Some((1600, 400)), 800., 600., 2., 999., 80.), (1600., 400., 400., 0.));
    assert_eq!(image_layout(Some((100, 200)), 800., 600., 1., 60., 60.), (100., 200., 0., 0.));
}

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

/// Kept for compatibility; Quick Look renders inside `SurfaceDrawer` and optional Lightbox overlay.
pub fn render_quick_look(
    _app: &TavcodeApp,
    _window: &mut Window,
    _cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    div()
}

/// Full-window Image Lightbox with continuous wheel zoom, click-drag pan, and gallery navigation.
pub fn render_quick_look_lightbox(
    app: &TavcodeApp,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let t = app.theme.clone();
    let Some(ql) = app.quick_look.clone() else {
        return div().into_any_element();
    };
    let (arc_img, dimensions) = match ql.body {
        QuickLookBody::Image { gpui_image: Some(image), dimensions, .. }
        | QuickLookBody::Pdf { image, dimensions, .. } => (image, dimensions),
        other => {
            let message = match other {
                QuickLookBody::Loading => "讀取中…".to_string(),
                QuickLookBody::Error(err) => err,
                _ => "無法顯示圖片".to_string(),
            };
            return div().id("lightbox-status").absolute().inset_0()
                .bg(rgba(0x0B0B0EF5)).text_color(rgb(0xF4F4F6))
                .flex().items_center().justify_center().gap(px(16.0))
                .child(SharedString::from(message))
                .child(icon_button("close-lightbox-status", "x", "關閉", 36.0, false, &t,
                    cx.listener(|this, _, _, cx| {
                        this.drawer_state.ql_lightbox_open = false;
                        this.ql_reset_zoom();
                        cx.notify();
                    }))).into_any_element();
        }
    };

    let (gallery, gallery_index) = app
        .drawer_state
        .tabs
        .iter()
        .find_map(|tab| match &tab.kind {
            DrawerTabKind::Preview { gallery, index } => Some((gallery.clone(), *index)),
            _ => None,
        })
        .unwrap_or_default();
    let has_gallery = gallery.len() > 1;
    let zoom = app.drawer_state.effective_ql_zoom();
    let zoom_pct = (zoom * 100.0).round() as u32;
    let panning = app.drawer_state.ql_panning;
    let vp = window.viewport_size();
    let (draw_w, draw_h, pan_x, pan_y) = image_layout(
        dimensions, f32::from(vp.width) - 32.0, f32::from(vp.height) - 100.0,
        zoom, app.drawer_state.ql_pan_x, app.drawer_state.ql_pan_y,
    );

    let dims_label = dimensions
        .map(|(w, h)| format!("{w} × {h}"))
        .unwrap_or_default();
    let caps = ql.capabilities;
    let authorized = ql.authorized && !ql.resolved_path.is_empty();
    let is_data_url = ql.anchor_path.starts_with("data:")
        || gallery
            .get(gallery_index)
            .is_some_and(|g| g.data_url.is_some());
    let path_copy = if ql.resolved_path.is_empty() {
        ql.anchor_path.clone()
    } else {
        ql.resolved_path.clone()
    };

    let lb_btn = |id: &'static str,
                  icon_name: &'static str,
                  tip_text: &'static str,
                  on_click: Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>| {
        div()
            .id(id)
            .size(px(32.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(alpha(rgb(0xFFFFFF), 0.14)))
            .active(|s| s.opacity(0.72))
            .tip(tip_text, &t)
            .on_click(move |ev, w, cx| on_click(ev, w, cx))
            .child(icon(icon_name, 16.0, rgb(0xF4F4F6)))
    };

    div()
        .id("ql-lightbox-backdrop")
        .occlude()
        .absolute()
        .inset_0()
        .bg(rgba(0x0B0B0EF5))
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|this, _, _, cx| {
            this.drawer_state.ql_lightbox_open = false;
            this.ql_reset_zoom();
            cx.notify();
        }))
        // Floating top toolbar (respects Windows top-right caption space)
        .child(
            div()
                .id("ql-lightbox-bar")
                .flex_none()
                .h(px(52.0))
                .pl(px(18.0))
                .pr(px(18.0 + caption_space()))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_color(rgb(0xF4F4F6))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(13.5))
                                .child(SharedString::from(ql.display_name)),
                        )
                        .when(!dims_label.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(alpha(rgb(0xFFFFFF), 0.10))
                                    .text_size(px(11.5))
                                    .text_color(rgb(0xC9C8D0))
                                    .child(SharedString::from(dims_label)),
                            )
                        }),
                )
                // Gallery controls
                .when(has_gallery, |el| {
                    let prev_i = gallery_index as isize - 1;
                    let next_i = gallery_index as isize + 1;
                    let total = gallery.len();
                    el.child(lb_btn(
                        "lb-prev",
                        "chevron-left",
                        "上一張",
                        Box::new(cx.listener(move |this, _, _, cx| {
                            this.set_preview_gallery_index(prev_i, cx);
                        })),
                    ))
                    .child(
                        div()
                            .px(px(4.0))
                            .text_size(px(12.0))
                            .text_color(rgb(0xD4D4DA))
                            .child(SharedString::from(format!(
                                "{} / {total}",
                                gallery_index + 1
                            ))),
                    )
                    .child(lb_btn(
                        "lb-next",
                        "chevron-right",
                        "下一張",
                        Box::new(cx.listener(move |this, _, _, cx| {
                            this.set_preview_gallery_index(next_i, cx);
                        })),
                    ))
                })
                // Zoom controls
                .child(
                    div()
                        .px(px(4.0))
                        .h(px(34.0))
                        .rounded_full()
                        .bg(alpha(rgb(0xFFFFFF), 0.10))
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(lb_btn(
                            "lb-zoom-out",
                            "zoom-out",
                            "縮小",
                            Box::new(cx.listener(|this, _, _, cx| {
                                this.ql_zoom_by(1.0 / 1.25);
                                cx.notify();
                            })),
                        ))
                        .child(
                            div()
                                .id("lb-zoom-reset")
                                .h(px(28.0))
                                .px(px(8.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(0xF4F4F6))
                                .cursor_pointer()
                                .hover(|s| s.bg(alpha(rgb(0xFFFFFF), 0.14)))
                                .tip("重設為適應視窗", &t)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ql_reset_zoom();
                                    cx.notify();
                                }))
                                .child(SharedString::from(format!("{zoom_pct}%"))),
                        )
                        .child(lb_btn(
                            "lb-zoom-in",
                            "zoom-in",
                            "放大",
                            Box::new(cx.listener(|this, _, _, cx| {
                                this.ql_zoom_by(1.25);
                                cx.notify();
                            })),
                        )),
                )
                .when(authorized && caps.can_open_in_os, |el| {
                    el.child(lb_btn(
                        "lb-open",
                        "external-link",
                        "以系統程式開啟",
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.quick_look_local_open();
                            cx.notify();
                        })),
                    ))
                })
                .when(authorized && caps.can_reveal_in_explorer, |el| {
                    el.child(lb_btn(
                        "lb-reveal",
                        "folder-open",
                        "在檔案總管中顯示",
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.quick_look_local_reveal();
                            cx.notify();
                        })),
                    ))
                })
                .when(authorized && caps.can_download, |el| {
                    el.child(lb_btn(
                        "lb-dl",
                        "download",
                        "下載原檔",
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.quick_look_remote_download();
                            cx.notify();
                        })),
                    ))
                })
                .when(authorized && !is_data_url, |el| {
                    el.child(lb_btn(
                        "lb-copy",
                        "copy",
                        "複製路徑",
                        Box::new(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path_copy.clone()));
                            this.toast("已複製路徑", false);
                            cx.notify();
                        })),
                    ))
                })
                .child(lb_btn(
                    "lb-close",
                    "x",
                    "關閉燈箱 (Esc)",
                    Box::new(cx.listener(|this, _, _, cx| {
                        this.drawer_state.ql_lightbox_open = false;
                        this.ql_reset_zoom();
                        this.drawer_state.ql_panning = false;
                        this.drawer_state.ql_pan_anchor = None;
                        cx.notify();
                    })),
                )),
        )
        // Interactive zoom/pan stage
        .child(
            div()
                .id("ql-lightbox-stage")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .cursor(if panning {
                    CursorStyle::ClosedHand
                } else if zoom > 1.02 {
                    CursorStyle::OpenHand
                } else {
                    CursorStyle::PointingHand
                })
                .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                    this.ql_scroll_image(ev, pan_x, pan_y);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            if this.drawer_state.effective_ql_zoom() > 1.15 {
                                this.ql_reset_zoom();
                            } else {
                                this.drawer_state.ql_zoom = 2.0;
                                this.drawer_state.ql_zoomed = true;
                                this.drawer_state.ql_pan_x = 0.0;
                                this.drawer_state.ql_pan_y = 0.0;
                            }
                            cx.notify();
                        } else if this.drawer_state.effective_ql_zoom() > 1.02 {
                            this.drawer_state.ql_panning = true;
                            this.drawer_state.ql_pan_anchor = Some((
                                f32::from(ev.position.x),
                                f32::from(ev.position.y),
                                pan_x, pan_y,
                            ));
                            cx.notify();
                        }
                    }),
                )
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .w(px(draw_w))
                        .h(px(draw_h))
                        .flex_none()
                        .relative()
                        .left(px(pan_x))
                        .top(px(pan_y))
                        .child(
                            img(arc_img)
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        ),
                ),
        )
        // Bottom hint strip
        .child(
            div()
                .flex_none()
                .h(px(32.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.5))
                .text_color(alpha(rgb(0xFFFFFF), 0.55))
                .child(if has_gallery { "← → 切換圖片　·　雙擊放大或還原　·　Esc 關閉" } else { "滾輪縮放　·　雙擊放大或還原　·　Esc 關閉" }),
        )
        .into_any_element()
}

pub(crate) fn render_quick_look_in_drawer(
    app: &TavcodeApp,
    gallery: &[PreviewTarget],
    gallery_index: usize,
    sheet: Option<&SheetHandle>,
    window: &mut Window,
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
    let is_image = !ql.is_folder && matches!(ql.body, QuickLookBody::Image { .. } | QuickLookBody::Pdf { .. });
    let is_text = !ql.is_folder && matches!(ql.body, QuickLookBody::TextFile { .. });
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

    let has_rich_toggle = is_text
        && (is_markdown_name(&ql.display_name)
            || is_csv_or_tsv(&ql.display_name).is_some()
            || is_html_name(&ql.display_name));
    let source_mode = app.drawer_state.ql_source_mode;
    let zoom = app.drawer_state.effective_ql_zoom();
    let zoom_pct = (zoom * 100.0).round() as u32;
    let find_open = is_text && app.drawer_state.ql_find_open;
    let selected_count = app.drawer_state.ql_selected_lines.map(|(a, b)| a.abs_diff(b) + 1);

    let full_text_for_copy = match &ql.body {
        QuickLookBody::TextFile { content, .. } => Some(content.clone()),
        QuickLookBody::Document(sections) => Some(document_text(sections)),
        _ => None,
    };
    let pdf_pages = match &ql.body {
        QuickLookBody::Pdf { page, pages, .. } => Some((*page, *pages)),
        _ => None,
    };
    let path_for_copy = if ql.resolved_path.is_empty() {
        ql.anchor_path.clone()
    } else {
        ql.resolved_path.clone()
    };

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .text_color(t.text)
        .text_size(px(13.0))
        // Keep the filename visible above image actions on narrow drawers.
        .child(
            div()
                .flex_none()
                .px(px(10.0))
                .py(px(7.0))
                .border_b_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .gap(px(4.0))
                .when(is_image && app.drawer_width_in(window) < 540.0, |el| el.flex_col().items_start())
                .when(can_go_back, |el| {
                    el.child(icon_button(
                        "ql-back",
                        "arrow-left",
                        "返回上一層",
                        28.0,
                        false,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.quick_look_go_back(cx);
                        }),
                    ))
                })
                .when_some(sheet.filter(|_| !can_go_back).cloned(), |el, sheet| {
                    el.child(icon_button("ql-leave", "arrow-left", "返回", t.ui.components.phone.top_button_size, false, &t,
                        cx.listener(move |this, _, window, cx| {
                            if this.drawer_state.preview_from_panel && !this.close_preview() {
                                cx.notify();
                            } else {
                                sheet.close(window);
                            }
                        })))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(is_image && app.drawer_width_in(window) < 540.0, |el| el.flex_none().w_full())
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
                        .when(is_image, |el| el.max_w(gpui::relative(1.0)).flex_wrap())
                        // Gallery navigation
                        .when(has_gallery, |el| {
                            let prev_i = gallery_index as isize - 1;
                            let next_i = gallery_index as isize + 1;
                            let total = gallery.len();
                            el.child(icon_button(
                                "ql-gal-prev",
                                "chevron-left",
                                "上一張",
                                28.0,
                                false,
                                &t,
                                cx.listener(move |this, _, _, cx| {
                                    this.set_preview_gallery_index(prev_i, cx);
                                }),
                            ))
                            .child(
                                div()
                                    .px(px(3.0))
                                    .text_size(px(11.5))
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(format!(
                                        "{} / {}",
                                        gallery_index + 1,
                                        total
                                    ))),
                            )
                            .child(icon_button(
                                "ql-gal-next",
                                "chevron-right",
                                "下一張",
                                28.0,
                                false,
                                &t,
                                cx.listener(move |this, _, _, cx| {
                                    this.set_preview_gallery_index(next_i, cx);
                                }),
                            ))
                        })
                        .when_some(pdf_pages, |el, (page, pages)| {
                            el.child(icon_button("ql-pdf-prev", "chevron-left", "上一頁", 28.0, false, &t,
                                cx.listener(|this, _, _, _| this.turn_pdf_page(-1)))
                                .when(page == 0, |b| b.opacity(0.35)))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(format!("{} / {pages}", page + 1))),
                            )
                            .child(icon_button("ql-pdf-next", "chevron-right", "下一頁", 28.0, false, &t,
                                cx.listener(|this, _, _, _| this.turn_pdf_page(1)))
                                .when(page + 1 >= pages, |b| b.opacity(0.35)))
                        })
                        // Image zoom & lightbox controls
                        .when(is_image, |el| {
                            el.child(icon_button(
                                "ql-zoom-out",
                                "zoom-out",
                                "縮小",
                                28.0,
                                false,
                                &t,
                                cx.listener(|this, _, _, cx| {
                                    this.ql_zoom_by(1.0 / 1.25);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("ql-zoom-reset")
                                    .h(px(26.0))
                                    .px(px(6.0))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.5))
                                    .text_color(t.text_muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.hover_overlay()).text_color(t.text))
                                    .tip("重設為適應寬度", &t)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ql_reset_zoom();
                                        cx.notify();
                                    }))
                                    .child(SharedString::from(format!("{zoom_pct}%"))),
                            )
                            .child(icon_button(
                                "ql-zoom-in",
                                "zoom-in",
                                "放大",
                                28.0,
                                false,
                                &t,
                                cx.listener(|this, _, _, cx| {
                                    this.ql_zoom_by(1.25);
                                    cx.notify();
                                }),
                            ))
                            .child(icon_button(
                                "ql-open-lightbox",
                                "maximize-2",
                                "全視窗燈箱檢視",
                                28.0,
                                false,
                                &t,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_state.ql_lightbox_open = true;
                                    this.drawer_state.ql_pan_x = 0.0;
                                    this.drawer_state.ql_pan_y = 0.0;
                                    cx.notify();
                                }),
                            ))
                        })
                        // Text file: inline search toggle
                        .when(is_text, |el| {
                            el.child(icon_button(
                                "ql-find-toggle",
                                "search",
                                "在檔案中搜尋",
                                28.0,
                                find_open,
                                &t,
                                cx.listener(|this, _, window, cx| {
                                    this.toggle_ql_find(window, cx);
                                }),
                            ))
                        })
                        .when(is_text && (source_mode || !has_rich_toggle), |el| {
                            el.child(icon_button(
                                "ql-wrap",
                                "wrap-text",
                                "自動換行",
                                28.0,
                                !app.drawer_state.ql_no_wrap,
                                &t,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_state.ql_no_wrap = !this.drawer_state.ql_no_wrap;
                                    cx.notify();
                                }),
                            ))
                        })
                        // Text file: copy selected lines or full content
                        .when_some(full_text_for_copy, |el, full_text| {
                            let label = match selected_count {
                                Some(n) => format!("複製 {n} 行"),
                                None => "複製內容".to_string(),
                            };
                            let is_sel = selected_count.is_some();
                            el.child(
                                div()
                                    .id("ql-copy-content")
                                    .h(px(26.0))
                                    .px(px(8.0))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .map(|s| {
                                        if is_sel {
                                            s.bg(t.accent_surface)
                                                .text_color(t.accent_surface_foreground)
                                        } else {
                                            s.text_color(t.text_muted)
                                                .hover(|h| h.bg(t.hover_overlay()).text_color(t.text))
                                        }
                                    })
                                    .tip(
                                        if is_sel {
                                            "複製所選行（Ctrl+C）"
                                        } else {
                                            "複製檔案全文"
                                        },
                                        &t,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(sel) = this.ql_selected_text() {
                                            cx.write_to_clipboard(ClipboardItem::new_string(sel));
                                            this.toast("已複製選取內容", false);
                                        } else {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                full_text.clone(),
                                            ));
                                            this.toast("已複製檔案內容", false);
                                        }
                                        cx.notify();
                                    }))
                                    .child(SharedString::from(label)),
                            )
                        })
                        // Preview / Source toggle for Markdown & CSV
                        .when(has_rich_toggle, |el| {
                            el.child(
                                div()
                                    .id("ql-toggle-source")
                                    .h(px(26.0))
                                    .px(px(8.0))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text_muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.hover_overlay()).text_color(t.text))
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
                            el.child(icon_button(
                                "ql-local-open",
                                "external-link",
                                "以系統程式開啟",
                                28.0,
                                false,
                                &t,
                                cx.listener(|this, _, _, cx| {
                                    this.quick_look_local_open();
                                    cx.notify();
                                }),
                            ))
                        })
                        // Local file: Reveal in Explorer
                        .when(authorized && caps.can_reveal_in_explorer, |el| {
                            el.child(icon_button(
                                "ql-local-reveal",
                                "folder-open",
                                "在檔案總管中顯示",
                                28.0,
                                false,
                                &t,
                                cx.listener(|this, _, _, cx| {
                                    this.quick_look_local_reveal();
                                    cx.notify();
                                }),
                            ))
                        })
                        // Local folder: Open folder in Explorer
                        .when(authorized && caps.can_open_folder_in_explorer, |el| {
                            el.child(icon_button(
                                "ql-local-open-folder",
                                "folder-open",
                                "在檔案總管中開啟",
                                28.0,
                                false,
                                &t,
                                cx.listener(|this, _, _, cx| {
                                    this.quick_look_local_open_folder();
                                    cx.notify();
                                }),
                            ))
                        })
                        // Remote file ONLY: Download
                        .when(authorized && !ql.is_folder && caps.can_download, |el| {
                            el.child(icon_button(
                                "ql-remote-download",
                                "download",
                                "下載原檔",
                                28.0,
                                false,
                                &t,
                                cx.listener(|this, _, _, cx| {
                                    this.quick_look_remote_download();
                                    cx.notify();
                                }),
                            ))
                        })
                        // Copy path
                        .when(authorized && !is_data_url, |el| {
                            el.child(icon_button(
                                "ql-copy-path",
                                "copy",
                                "複製路徑",
                                28.0,
                                false,
                                &t,
                                cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        path_for_copy.clone(),
                                    ));
                                    this.toast("已複製路徑", false);
                                    cx.notify();
                                }),
                            ))
                        }),
                ),
        )
        // Optional inline text search bar
        .when(find_open, |el| {
            let matches = app.ql_find_matches();
            let count_label = if app.drawer_state.ql_find_query.trim().is_empty() {
                String::new()
            } else if matches.is_empty() {
                "0 / 0".to_string()
            } else {
                format!(
                    "{} / {}",
                    (app.drawer_state.ql_find_match_idx % matches.len()) + 1,
                    matches.len()
                )
            };
            el.child(
                div()
                    .flex_none()
                    .px(px(10.0))
                    .py(px(6.0))
                    .border_b_1()
                    .border_color(t.border)
                    .bg(t.muted)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon("search", 14.0, t.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .child(app.ql_find_input.clone()),
                    )
                    .when(!count_label.is_empty(), |bar| {
                        bar.child(
                            div()
                                .flex_none()
                                .text_size(px(11.5))
                                .text_color(t.text_muted)
                                .child(SharedString::from(count_label)),
                        )
                    })
                    .child(icon_button(
                        "ql-find-prev",
                        "chevron-up",
                        "上一筆",
                        24.0,
                        false,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.step_ql_find_match(-1);
                            cx.notify();
                        }),
                    ))
                    .child(icon_button(
                        "ql-find-next",
                        "chevron-down",
                        "下一筆",
                        24.0,
                        false,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.step_ql_find_match(1);
                            cx.notify();
                        }),
                    ))
                    .child(icon_button(
                        "ql-find-close",
                        "x",
                        "關閉搜尋",
                        24.0,
                        false,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.drawer_state.ql_find_open = false;
                            this.drawer_state.ql_find_query.clear();
                            this.drawer_state.ql_find_match_idx = 0;
                            cx.notify();
                        }),
                    )),
            )
        })
        // .file-preview > article
        .child(match show_pdf_as_image(ql.body) {
            QuickLookBody::Loading => div()
                .flex_1()
                .p(px(14.0))
                .text_color(t.text_muted)
                .child(match app.preview_progress {
                    Some((id, percent)) if id == ql.request_id && percent < 100 => {
                        SharedString::from(format!("讀取中… {percent}%"))
                    }
                    _ => "讀取中…".into(),
                })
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
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(14.0))
                .p(px(14.0))
                .text_color(t.text_muted)
                .child(SharedString::from(reason))
                .when(authorized && (caps.can_reveal_in_explorer || caps.can_download), |el| {
                    el.child(
                        div()
                            .id("ql-open-elsewhere")
                            .h(px(34.0))
                            .px(px(16.0))
                            .rounded_full()
                            .bg(t.accent)
                            .text_color(t.accent_foreground)
                            .font_weight(FontWeight::MEDIUM)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if caps.can_reveal_in_explorer {
                                    this.quick_look_local_reveal();
                                } else if supports(Feature::SystemViewer) {
                                    this.quick_look_view();
                                } else {
                                    this.quick_look_remote_download();
                                }
                                cx.notify();
                            }))
                            .child(if caps.can_reveal_in_explorer {
                                "在檔案總管中顯示"
                            } else if supports(Feature::SystemViewer) {
                                "開啟"
                            } else {
                                "下載"
                            }),
                    )
                })
                .into_any_element(),
            // Already turned into an image above.
            QuickLookBody::Pdf { .. } => div().into_any_element(),
            QuickLookBody::Document(sections) => crate::ui::bounce::bouncy("ql-doc-scroll-bounce", crate::ui::bounce::Scrolled::Area(app.ql_scroll.clone()), div()
                .id("ql-doc-scroll")
                .track_scroll(&app.ql_scroll)
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .p(px(14.0))
                .flex()
                .flex_col()
                .gap(px(18.0))
                .children(sections.iter().map(|section| {
                    // Text wraps to the page; only a table may be wider.
                    let table = matches!(section.content, SectionContent::Rows(_));
                    div()
                        .when(table, full_width_of_content)
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .when(!section.title.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(section.title.clone())),
                            )
                        })
                        .child(match &section.content {
                            SectionContent::Rows(rows) => render_table(rows, &t),
                            SectionContent::Text(text) => div()
                                .text_size(px(13.5))
                                .line_height(px(22.0))
                                .children(text.lines().map(|line| {
                                    div().min_h(px(22.0)).child(SharedString::from(line.to_owned()))
                                }))
                                .into_any_element(),
                        })
                })))
                .into_any_element(),
            QuickLookBody::Audio(player) => div()
                .flex_1()
                .flex()
                .items_center()
                .p(px(20.0))
                .child(player_controls(player, |p| p, &t, cx))
                .into_any_element(),
            QuickLookBody::Video(player) => render_video(player, &t, window, cx),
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
                                    icon("chevron-right", 13.0, rgba_alpha(t.text_muted, 0.45))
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
                        crate::ui::bounce::bouncy("ql-folder-scroll-bounce", crate::ui::bounce::Scrolled::Area(app.ql_scroll.clone()), div()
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
                                        let (icon_name, icon_color) = if is_dir {
                                            ("folder", t.accent)
                                        } else {
                                            (crate::file_icons::file_icon(&entry.name), t.text_muted)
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
                                            .child(icon(icon_name, 15.0, icon_color))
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
                                                el.child(icon(
                                                    "chevron-right",
                                                    14.0,
                                                    rgba_alpha(t.text_muted, 0.5),
                                                ))
                                            })
                                    }))
                                    .into_any_element()
                            })),
                    )
                    .into_any_element()
            }
            QuickLookBody::Image {
                gpui_image,
                dimensions,
                ..
            } => {
                if let Some(arc_img) = gpui_image {
                    let drawer_w = (app.drawer_width_in(window) - 24.0).max(260.0);
                    let drawer_h = (f32::from(window.viewport_size().height) - 140.0).max(240.0);
                    let (draw_w, draw_h, pan_x, pan_y) = image_layout(
                        dimensions, drawer_w, drawer_h, zoom,
                        app.drawer_state.ql_pan_x, app.drawer_state.ql_pan_y,
                    );
                    let panning = app.drawer_state.ql_panning;

                    div()
                        .id("ql-img-viewport")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .p(px(10.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(if panning {
                            CursorStyle::ClosedHand
                        } else if zoom > 1.02 {
                            CursorStyle::OpenHand
                        } else {
                            CursorStyle::PointingHand
                        })
                        .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                            this.ql_scroll_image(ev, pan_x, pan_y);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                if ev.click_count >= 2 {
                                    // Double-click opens full-window Lightbox for comfortable zoom & pan
                                    this.drawer_state.ql_lightbox_open = true;
                                    this.drawer_state.ql_pan_x = 0.0;
                                    this.drawer_state.ql_pan_y = 0.0;
                                    cx.notify();
                                } else if this.drawer_state.effective_ql_zoom() > 1.02 {
                                    this.drawer_state.ql_panning = true;
                                    this.drawer_state.ql_pan_anchor = Some((
                                        f32::from(ev.position.x),
                                        f32::from(ev.position.y),
                                        pan_x, pan_y,
                                    ));
                                    cx.notify();
                                }
                            }),
                        )
                        .child(
                            div()
                                .w(px(draw_w))
                                .h(px(draw_h))
                                .flex_none()
                                .relative()
                                .left(px(pan_x))
                                .top(px(pan_y))
                                .child(
                                    img(arc_img)
                                        .size_full()
                                        .object_fit(ObjectFit::Contain),
                                ),
                        )
                        .into_any_element()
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
                    crate::ui::bounce::bouncy("ql-md-scroll-bounce", crate::ui::bounce::Scrolled::Area(app.ql_scroll.clone()), div()
                        .id("ql-md-scroll")
                        .track_scroll(&app.ql_scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(14.0))
                        .child(render_markdown_document(app, &content, "ql-md", &t, cx)))
                        .into_any_element()
                } else if !source_mode && is_html_name(&ql.display_name) {
                    let shot = app.timeline_state.html_shots.get(&file_key(ql.request_id));
                    crate::ui::bounce::bouncy("ql-html-scroll-bounce", crate::ui::bounce::Scrolled::Area(app.ql_scroll.clone()), div()
                        .id("ql-html-scroll")
                        .track_scroll(&app.ql_scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(picture(shot, app.display_scale, &t)))
                        .into_any_element()
                } else if let Some(sep) =
                    (!source_mode).then(|| is_csv_or_tsv(&ql.display_name)).flatten()
                {
                    // Rich CSV/TSV table preview when `!source_mode`
                    let rows = parse_delimited(&content, sep);
                    crate::ui::bounce::bouncy("ql-csv-scroll-bounce", crate::ui::bounce::Scrolled::Area(app.ql_scroll.clone()), div()
                        .id("ql-csv-scroll")
                        .track_scroll(&app.ql_scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_scroll()
                        .p(px(14.0))
                        .flex()
                        .flex_col()
                        .child(render_table(&rows, &t)))
                        .into_any_element()
                } else {
                    render_source_preview(
                        app,
                        &content,
                        truncated,
                        target_line,
                        end_line,
                        &t,
                        cx,
                    )
                }
            }
        })
        .into_any_element()
}

/// A PDF page zooms and drags like any other picture.
fn show_pdf_as_image(body: QuickLookBody) -> QuickLookBody {
    match body {
        QuickLookBody::Pdf { image, dimensions, .. } => QuickLookBody::Image {
            mime_type: "image/png".into(),
            bytes_len: 0,
            raw_bytes: Arc::default(),
            gpui_image: Some(image),
            dimensions,
        },
        body => body,
    }
}

fn document_text(sections: &[Section]) -> String {
    let parts: Vec<String> = sections
        .iter()
        .map(|section| match &section.content {
            SectionContent::Text(text) => text.clone(),
            SectionContent::Rows(rows) => {
                rows.iter().map(|row| row.join("\t")).collect::<Vec<_>>().join("\n")
            }
        })
        .collect();
    parts.join("\n\n")
}

/// Column widths that fit the text, in half-width characters: Chinese counts double.
fn column_widths(rows: &[Vec<String>]) -> Vec<usize> {
    let mut widths = vec![0; rows.iter().map(Vec::len).max().unwrap_or(0)];
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            let line = |line: &str| line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
            *width = cell.lines().map(line).max().unwrap_or(0).max(*width);
        }
    }
    widths
}

fn render_table(rows: &[Vec<String>], t: &ThemeTokens) -> AnyElement {
    let widths: Vec<f32> =
        column_widths(rows).into_iter().map(|w| (w as f32 * 7.2 + 22.0).clamp(56.0, 300.0)).collect();
    full_width_of_content(div())
        .flex()
        .flex_col()
        .items_start()
        .child(
            div()
                .flex()
                .flex_col()
                .border_t_1()
                .border_l_1()
                .border_color(t.border)
                .children(rows.iter().map(|row| {
                    div().flex().flex_row().children(widths.iter().enumerate().map(|(i, width)| {
                        div()
                            .w(px(*width))
                            .flex_none()
                            .px(px(10.0))
                            .py(px(5.0))
                            .border_r_1()
                            .border_b_1()
                            .border_color(t.border)
                            .text_size(px(12.5))
                            .child(SharedString::from(row.get(i).cloned().unwrap_or_default()))
                    }))
                })),
        )
        .when(rows.len() >= MAX_ROWS || widths.len() >= MAX_COLUMNS, |el| {
            el.child(
                div()
                    .pt(px(8.0))
                    .text_size(px(12.0))
                    .text_color(t.text_muted)
                    .child(SharedString::from(format!("只顯示前 {MAX_ROWS} 列、{MAX_COLUMNS} 欄"))),
            )
        })
        .into_any_element()
}

fn render_video(
    player: Arc<Video>,
    t: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let toggle = player.clone();
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .p(px(14.0))
        .gap(px(12.0))
        .child(
            div()
                .id("ql-video")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| {
                    toggle.player().toggle();
                    cx.notify();
                }))
                .children(player.picture(window).map(|picture| {
                    img(gpui::ImageSource::Render(picture)).absolute().inset_0().size_full().object_fit(ObjectFit::Contain)
                })),
        )
        .child(player_controls(player, |p| p.player(), t, cx))
        .into_any_element()
}

/// Play or pause, the time, and a track to jump along.
fn player_controls<P: ?Sized + 'static>(
    owner: Arc<P>,
    of: fn(&P) -> &dyn MediaPlayer,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let player = of(&owner);
    let state = player.state();
    let share = if state.duration > 0.0 { (state.position / state.duration).clamp(0.0, 1.0) } else { 0.0 };
    let toggle = owner.clone();
    let time = |seconds: f32| {
        div()
            .w(px(40.0))
            .flex_none()
            .text_size(px(12.0))
            .text_color(t.text_muted)
            .child(SharedString::from(media::clock(seconds)))
    };
    div()
        .w_full()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .id("ql-audio-toggle")
                        .size(px(44.0))
                        .flex_none()
                        .rounded_full()
                        .bg(t.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.9))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            of(&toggle).toggle();
                            cx.notify();
                        }))
                        .child(icon(if state.playing { "pause" } else { "play" }, 18.0, t.accent_foreground)),
                )
                .child(time(state.position).text_right())
                .child(
                    div()
                        .id("ql-audio-track")
                        .relative()
                        .flex_1()
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .child(
                            div().w_full().h(px(4.0)).rounded_full().bg(t.muted).child(
                                div().h_full().w(gpui::relative(share)).rounded_full().bg(t.accent),
                            ),
                        )
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    let player = of(&owner);
                                    if player.moving() {
                                        window.request_animation_frame();
                                    }
                                    let owner = owner.clone();
                                    window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, _| {
                                        if phase == DispatchPhase::Bubble && bounds.contains(&ev.position) {
                                            of(&owner).seek((ev.position.x - bounds.left()) / bounds.size.width);
                                            window.refresh();
                                        }
                                    });
                                },
                            )
                            .absolute()
                            .inset_0(),
                        ),
                )
                .child(time(state.duration)),
        )
        .into_any_element()
}

#[test]
fn table_columns_fit_their_widest_cell() {
    let rows = vec![vec!["a".into(), "名稱".into()], vec!["abc".into()]];
    assert_eq!(column_widths(&rows), [3, 4]);
}

fn render_source_preview(
    app: &TavcodeApp,
    content: &str,
    truncated: bool,
    target_line: Option<u32>,
    end_line: Option<u32>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let all_lines: Vec<&str> = content.lines().collect();
    let total_lines = all_lines.len();
    let hi_start = target_line.unwrap_or(0) as usize;
    let hi_end = end_line.unwrap_or(target_line.unwrap_or(0)) as usize;
    let matches = app.ql_find_matches();
    let active_match_line = (!matches.is_empty())
        .then(|| matches[app.drawer_state.ql_find_match_idx % matches.len()]);
    let match_set: HashSet<usize> = matches.into_iter().collect();

    const MAX_WINDOW: usize = 1500;
    let focus_line = active_match_line.unwrap_or(hi_start);
    let (win_start, win_end, windowed) = if total_lines > MAX_WINDOW {
        if focus_line > 0 {
            let s = focus_line.saturating_sub(400).max(1);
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
    let no_wrap = app.drawer_state.ql_no_wrap;
    let sel_range = app.drawer_state.ql_selected_lines.map(|(a, b)| (a.min(b), a.max(b)));

    crate::ui::bounce::bouncy("ql-body-scroll-bounce", crate::ui::bounce::Scrolled::Area(app.ql_scroll.clone()), div()
        .id("ql-body-scroll")
        .track_scroll(&app.ql_scroll)
        .flex_1()
        .min_h_0()
        .overflow_scroll()
        .p(px(12.0))
        .font(font_mono())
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
                    .text_size(px(12.0))
                    .text_color(t.text_muted)
                    .child(SharedString::from(msg)),
            )
        })
        .children(lines.into_iter().map(|(lineno, line_str)| {
            let is_target = hi_start > 0 && lineno >= hi_start && lineno <= hi_end;
            let is_active_match = active_match_line == Some(lineno);
            let is_match = match_set.contains(&lineno);
            let is_selected = sel_range.is_some_and(|(lo, hi)| lineno >= lo && lineno <= hi);

            let row_bg: Option<gpui::Hsla> = if is_active_match {
                Some(alpha(t.warning, 0.28))
            } else if is_selected || is_target {
                Some(t.accent_surface.into())
            } else if is_match {
                Some(alpha(t.warning, 0.14))
            } else {
                None
            };

            div()
                .id(("ql-src-line", lineno))
                .map(|s| if no_wrap { full_width_of_content(s) } else { s.w_full() })
                .px(px(4.0))
                .rounded(px(4.0))
                .flex()
                .items_start()
                .gap(px(10.0))
                .cursor_pointer()
                .when_some(row_bg, |s, bg| s.bg(bg))
                .when(is_active_match, |s| s.border_1().border_color(t.warning))
                .when(!is_active_match && is_target, |s| {
                    s.border_1().border_color(t.accent)
                })
                .hover(|s| s.bg(t.hover_overlay()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        if ev.modifiers.shift {
                            let anchor = this
                                .drawer_state
                                .ql_selected_lines
                                .map(|(a, _)| a)
                                .unwrap_or(lineno);
                            this.drawer_state.ql_selected_lines = Some((anchor, lineno));
                        } else if this.drawer_state.ql_selected_lines == Some((lineno, lineno)) {
                            this.drawer_state.ql_selected_lines = None;
                        } else {
                            this.drawer_state.ql_selected_lines = Some((lineno, lineno));
                        }
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .w(px(38.0))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .text_size(px(11.0))
                        .text_color(if is_selected || is_target || is_active_match {
                            gpui::Hsla::from(t.text)
                        } else {
                            alpha(t.text_muted, 0.55)
                        })
                        .child(SharedString::from(lineno.to_string())),
                )
                .child(
                    div()
                        .map(|s| if no_wrap { s.flex_none().whitespace_nowrap() } else { s.flex_1().min_w_0() })
                        .text_color(t.text)
                        .child(SharedString::from(if line_str.is_empty() {
                            " ".to_string()
                        } else {
                            line_str
                        })),
                )
        })))
        .into_any_element()
}

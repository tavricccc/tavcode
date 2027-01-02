//! In-Drawer Quick Look Preview & Full-Window Image Lightbox.
//!
//! Features:
//! - One row on top: the name with its size, what is used most, and `⋯` for the rest.
//! - Folders: breadcrumbs + entry list via owning device API, drill down, go back.
//! - Files: Markdown preview & CSV/TSV table (with `預覽`/`原始碼` switch),
//!   coloured source with line numbers, click/Shift+click line selection,
//!   inline text search with match counter & prev/next auto-scroll jump, copy selected/all content.
//! - PDF pages, office text and tables, HTML pages as pictures, audio and video.
//! - Images: smooth wheel zoom (`25%`–`600%`), click-drag pan, double-click fit ↔ 200%,
//!   controls that float over the picture, full-window Lightbox overlay, gallery prev/next counter, supports daemon files and data URLs.
//! - Strict local-vs-remote security policy:
//!   * Local desktop (`is_local_device`): NEVER shows Download; files offer Open & Reveal; folders offer Open Folder.
//!   * Remote device (`!is_local_device`): offers Download for files and NEVER opens a local path.

mod table;
mod picture;
mod source;

use table::*;
use picture::*;
pub(super) use source::*;

use crate::ui::parts::Tactile;
use crate::theme::{ThemeTokens, font_mono};
use crate::ui::phone::sheet::SheetHandle;
use crate::ui::drawer::{DrawerTabKind, PreviewTarget};
use crate::ui::messages::{code_colors, render_markdown_document, rgba_alpha};
use crate::ui::modals::settings::render_segments;
use crate::ui::parts::{TooltipExt, alpha, caption_space, dropdown, full_width_of_content, icon, icon_button, loader, mix, popup_row};
use crate::media;
use crate::platform::{Feature, MediaPlayer, supports};
use crate::video::Video;
use crate::document::{MAX_COLUMNS, MAX_ROWS, Section, SectionContent};
use crate::ui::html_card::{file_key, is_html_name, picture};
use crate::ui::{QuickLookBody, TavcodeApp};
use gpui::{
    AnyElement, ClipboardItem, Context, CursorStyle, FontWeight, DispatchPhase, MouseButton,
    MouseDownEvent, ObjectFit, Rgba, ScrollEvent, SharedString, StyledText, Window, canvas, div, img, prelude::*, px, rgb, rgba,
};
use std::collections::HashSet;
use std::sync::Arc;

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
    let pages = pages_of(app, &ql.body);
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
    let zoom = app.drawer_state.effective_ql_zoom();
    let panning = app.drawer_state.ql_panning;
    let vp = window.viewport_size();
    let (draw_w, draw_h, pan_x, pan_y) = image_layout(
        dimensions, f32::from(vp.width) - 32.0, f32::from(vp.height) - 52.0 - PICTURE_BAR - 16.0,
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
            .hover(|s| s.bg(alpha(rgb(0xFFFFFF), 0.14)))
            .active(|s| s.opacity(0.72))
            .tip(tip_text, &t)
            .on_tap(move |ev, w, cx| on_click(ev, w, cx))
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
                                .text_size(t.font(14.0))
                                .child(SharedString::from(ql.display_name)),
                        )
                        .when(!dims_label.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .text_size(t.font(12.0))
                                    .text_color(rgb(0xC9C8D0))
                                    .child(SharedString::from(dims_label)),
                            )
                        }),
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
                                .rounded(px(4.0))
                                .object_fit(ObjectFit::Contain),
                        ),
                ),
        )
        .child(
            div().flex_none().h(px(PICTURE_BAR)).flex().items_center().justify_center()
                .child(picture_bar(app, "lb", pages, &PictureBarLook::over_black(), &t, cx)),
        )
        .into_any_element()
}

/// How many pictures or pages there are to turn, and which one shows.
#[derive(Clone, Copy)]
enum Pages {
    Gallery(usize, usize),
    Pdf(usize, usize),
}

fn pages_of(app: &TavcodeApp, body: &QuickLookBody) -> Option<Pages> {
    if let QuickLookBody::Pdf { page, pages, .. } = body {
        return (*pages > 1).then_some(Pages::Pdf(*page as usize, *pages as usize));
    }
    let in_folder = app.quick_look.as_ref().is_some_and(|ql| !ql.subpath.is_empty());
    app.drawer_state.tabs.iter().find_map(|tab| match &tab.kind {
        DrawerTabKind::Preview { gallery, index } if gallery.len() > 1 && !in_folder => {
            Some(Pages::Gallery(*index, gallery.len()))
        }
        _ => None,
    })
}

/// What stands next to the name: the size of a picture, the lines of a text.
fn summary(ql: &crate::ui::QuickLookState) -> Option<String> {
    match &ql.body {
        QuickLookBody::Image { dimensions, bytes_len, .. } => {
            let size = dimensions.map(|(w, h)| format!("{w} × {h}"));
            let bytes = (*bytes_len > 0).then(|| format_file_size(*bytes_len as u64));
            let parts: Vec<String> = size.into_iter().chain(bytes).collect();
            (!parts.is_empty()).then(|| parts.join(" · "))
        }
        QuickLookBody::Pdf { pages, .. } => Some(format!("{pages} 頁")),
        QuickLookBody::TextFile { target_line: Some(from), end_line: Some(to), .. } if to > from => {
            Some(format!("第 {from}–{to} 行"))
        }
        QuickLookBody::TextFile { target_line: Some(line), .. } => Some(format!("第 {line} 行")),
        QuickLookBody::TextFile { content, truncated: false, .. } => Some(format!("{} 行", content.lines().count())),
        QuickLookBody::Folder { entries, .. } if !entries.is_empty() => Some(format!("{} 個項目", entries.len())),
        _ => None,
    }
}

fn close_preview_menu(app: &mut TavcodeApp) {
    app.drawer_state.ql_menu_open = false;
}

/// A large icon with a few words, in place of a preview.
fn notice(symbol: &str, color: Rgba, text: String, t: &ThemeTokens) -> gpui::Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(14.0))
        .p(px(24.0))
        .text_size(t.font(13.0))
        .line_height(px(20.0))
        .text_color(t.text_muted)
        .child(icon(symbol, 36.0, color))
        .when(!text.is_empty(), |el| {
            el.child(div().max_w(px(360.0)).text_center().child(SharedString::from(text)))
        })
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
            .text_size(t.font(13.0))
            .child(loader("ql-starting", 32.0, t.accent, &t))
            .into_any_element();
    };

    let caps = ql.capabilities;
    let authorized = ql.authorized
        && !ql.resolved_path.is_empty()
        && !matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_));
    let can_go_back = ql.parent_subpath.is_some();
    let pages = pages_of(app, &ql.body);
    let is_image = !ql.is_folder && matches!(ql.body, QuickLookBody::Image { .. } | QuickLookBody::Pdf { .. });
    let is_text = !ql.is_folder && matches!(ql.body, QuickLookBody::TextFile { .. });
    let is_data_url = ql.anchor_path.starts_with("data:")
        || gallery
            .get(gallery_index)
            .is_some_and(|g| g.data_url.is_some());
    let has_rich_toggle = is_text
        && (is_markdown_name(&ql.display_name)
            || is_csv_or_tsv(&ql.display_name).is_some()
            || is_html_name(&ql.display_name));
    let source_mode = app.drawer_state.ql_source_mode;
    let zoom = app.drawer_state.effective_ql_zoom();
    let find_open = is_text && app.drawer_state.ql_find_open;
    let selected_count = app.drawer_state.ql_selected_lines.filter(|_| is_text).map(|(a, b)| a.abs_diff(b) + 1);

    let full_text_for_copy = match &ql.body {
        QuickLookBody::TextFile { content, .. } => Some(content.clone()),
        QuickLookBody::Document(sections) => Some(document_text(sections)),
        _ => None,
    };
    let path_for_copy = if ql.resolved_path.is_empty() {
        ql.anchor_path.clone()
    } else {
        ql.resolved_path.clone()
    };
    let side = if t.is_compact() { t.ui.components.phone.top_button_size } else { 30.0 };

    // Everything that is not needed at once.
    let menu_sheet = SheetHandle::default();
    let mut choices: Vec<AnyElement> = Vec::new();
    let mut choice = |symbol: &'static str, label: &'static str, cx: &mut Context<TavcodeApp>,
                      act: Box<dyn Fn(&mut TavcodeApp, &mut Context<TavcodeApp>)>| {
        let sheet = menu_sheet.clone();
        choices.push(
            popup_row(("ql-choice", choices.len()), false, &t, cx.listener(move |this, _, window, cx| {
                this.dismiss(&sheet, close_preview_menu, window);
                act(this, cx);
                cx.notify();
            }))
            .child(icon(symbol, 16.0, t.text_muted))
            .child(label)
            .into_any_element(),
        );
    };
    if authorized && caps.can_reveal_in_explorer {
        choice("folder-open", "在檔案總管中顯示", cx, Box::new(|this, _| this.quick_look_local_reveal()));
    }
    if authorized && !is_data_url {
        choice("copy", "複製路徑", cx, Box::new(move |this, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(path_for_copy.clone()));
            this.toast("已複製路徑", false);
        }));
    }
    if is_text && (source_mode || !has_rich_toggle) {
        let label = if app.drawer_state.ql_no_wrap { "自動換行" } else { "不換行" };
        choice("wrap-text", label, cx, Box::new(|this, _| {
            this.drawer_state.ql_no_wrap = !this.drawer_state.ql_no_wrap;
        }));
    }
    let has_choices = !choices.is_empty();
    let menu = (app.drawer_state.ql_menu_open && has_choices).then(|| {
        dropdown(app, "ql-menu", ql.display_name.clone(), menu_sheet, close_preview_menu,
            |menu| menu.absolute().top(gpui::relative(1.0)).right_0().mt(px(4.0)).w(px(200.0)), choices, &t, cx)
    });

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .relative()
        .flex()
        .flex_col()
        .text_color(t.text)
        .text_size(t.font(13.0))
        .child(
            div()
                .flex_none()
                .min_h(px(44.0))
                .pl(px(if can_go_back || sheet.is_some() { 6.0 } else { 14.0 }))
                .pr(px(8.0))
                .py(px(6.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .when(can_go_back, |el| {
                    el.child(icon_button(
                        "ql-back",
                        "chevron-left",
                        "返回上一層",
                        side,
                        false,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.quick_look_go_back(cx);
                        }),
                    ))
                })
                .when_some(sheet.filter(|_| !can_go_back).cloned(), |el, sheet| {
                    el.child(icon_button("ql-leave", "chevron-left", "返回", t.ui.components.phone.top_button_size, false, &t,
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
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(t.font(13.0))
                                .line_height(px(18.0))
                                .child(SharedString::from(ql.display_name.clone())),
                        )
                        .children(summary(&ql).map(|text| {
                            div()
                                .w_full()
                                .truncate()
                                .text_size(t.font(11.5))
                                .line_height(px(15.0))
                                .text_color(t.text_muted)
                                .child(SharedString::from(text))
                        })),
                )
                .when(has_rich_toggle, |el| {
                    el.child(div().flex_none().mr(px(4.0)).child(render_segments(
                        "ql-view".into(),
                        vec![("preview", "預覽".into()), ("source", "原始碼".into())],
                        if source_mode { "source" } else { "preview" },
                        Some(t.muted),
                        &t,
                        cx,
                        |this, view, cx| {
                            this.drawer_state.ql_source_mode = view == "source";
                            if this.drawer_state.ql_find_open && view != "source" {
                                this.drawer_state.ql_find_open = false;
                                this.drawer_state.ql_find_query.clear();
                            }
                            cx.notify();
                        },
                    )))
                })
                .when(is_text, |el| {
                    el.child(icon_button("ql-find-toggle", "search", "在檔案中搜尋", side, find_open, &t,
                        cx.listener(|this, _, window, cx| this.toggle_ql_find(window, cx))))
                })
                .when_some(full_text_for_copy, |el, full_text| {
                    el.child(icon_button("ql-copy-content", "copy", "複製全文", side, false, &t,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(full_text.clone()));
                            this.toast("已複製檔案內容", false);
                            cx.notify();
                        })))
                })
                .when(is_image, |el| {
                    el.child(icon_button("ql-open-lightbox", "maximize-2", "全視窗檢視", side, false, &t,
                        cx.listener(|this, _, _, cx| {
                            this.drawer_state.ql_lightbox_open = true;
                            this.drawer_state.ql_pan_x = 0.0;
                            this.drawer_state.ql_pan_y = 0.0;
                            cx.notify();
                        })))
                })
                .when(authorized && caps.can_open_in_os, |el| {
                    el.child(icon_button("ql-local-open", "external-link", "以系統程式開啟", side, false, &t,
                        cx.listener(|this, _, _, cx| {
                            this.quick_look_local_open();
                            cx.notify();
                        })))
                })
                .when(authorized && caps.can_open_folder_in_explorer, |el| {
                    el.child(icon_button("ql-local-open-folder", "folder-open", "在檔案總管中開啟", side, false, &t,
                        cx.listener(|this, _, _, cx| {
                            this.quick_look_local_open_folder();
                            cx.notify();
                        })))
                })
                .when(authorized && !ql.is_folder && caps.can_download, |el| {
                    el.child(icon_button("ql-remote-download", "download", "下載原檔", side, false, &t,
                        cx.listener(|this, _, _, cx| {
                            this.quick_look_remote_download();
                            cx.notify();
                        })))
                })
                .when(has_choices, |el| {
                    el.child(
                        div()
                            .relative()
                            .flex_none()
                            .child(icon_button("ql-more", "ellipsis", "更多", side, app.drawer_state.ql_menu_open, &t,
                                cx.listener(|this, _, _, cx| {
                                    this.drawer_state.ql_menu_open = !this.drawer_state.ql_menu_open && this.may_open_dropdown();
                                    cx.notify();
                                })))
                            .children(menu),
                    )
                }),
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
                    .bg(t.muted)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon("search", 14.0, t.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(t.font(13.0))
                            .child(app.ql_find_input.clone()),
                    )
                    .when(!count_label.is_empty(), |bar| {
                        bar.child(
                            div()
                                .flex_none()
                                .text_size(t.font(12.0))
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
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .text_size(t.font(12.0))
                .text_color(t.text_muted)
                .child(loader("ql-loading", 32.0, t.accent, &t))
                .children(app.preview_progress.filter(|(id, percent)| *id == ql.request_id && *percent < 100)
                    .map(|(_, percent)| SharedString::from(format!("{percent}%"))))
                .into_any_element(),
            QuickLookBody::Error(err) => notice("circle-alert", t.error, err, &t).into_any_element(),
            // The name stands above already.
            QuickLookBody::Unsupported { reason } => notice(crate::file_icons::file_icon(&ql.display_name), t.text_muted,
                if reason == ql.display_name { "這種檔案無法預覽".to_owned() } else { reason }, &t)
                .when(authorized && (caps.can_reveal_in_explorer || caps.can_download), |el| {
                    el.child(
                        crate::ui::controls::button(
                            "ql-open-elsewhere",
                            if caps.can_reveal_in_explorer {
                                "在檔案總管中顯示"
                            } else if supports(Feature::SystemViewer) {
                                "開啟"
                            } else {
                                "下載"
                            },
                            None,
                            crate::ui::controls::BtnVariant::Filled,
                            false,
                            false,
                            false,
                            &t,
                            cx.listener(move |this, _, _, cx| {
                                if caps.can_reveal_in_explorer {
                                    this.quick_look_local_reveal();
                                } else if supports(Feature::SystemViewer) {
                                    this.quick_look_view();
                                } else {
                                    this.quick_look_remote_download();
                                }
                                cx.notify();
                            }),
                        ),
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
                                    .text_size(t.font(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(section.title.clone())),
                            )
                        })
                        .child(match &section.content {
                            SectionContent::Rows(rows) => render_table(rows, &t),
                            SectionContent::Text(text) => div()
                                .text_size(t.font(14.0))
                                .line_height(px(22.0))
                                .children(text.lines().map(|line| {
                                    div().min_h(px(22.0)).child(SharedString::from(line.to_owned()))
                                }))
                                .into_any_element(),
                        })
                })))
                .into_any_element(),
            QuickLookBody::Audio(player) => notice("file-audio", t.text_muted, String::new(), &t)
                .child(div().w_full().max_w(px(420.0)).child(player_controls(player, |p| p, &t, cx)))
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
                    // Where a folder inside the first one is. The first one is named above.
                    .when(!at_root, |el| el.child(
                        div()
                            .flex_none()
                            .px(px(12.0))
                            .py(px(8.0))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(2.0))
                            .text_size(t.font(12.0))
                            .child({
                                let rname = root_name.clone();
                                div()
                                    .id("ql-crumb-root")
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(t.small_radius()))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if at_root { t.text } else { t.text_muted })
                                    .when(!at_root, |s| {
                                        s
                                            .hover(|h| h.bg(t.muted).text_color(t.text))
                                            .on_tap(cx.listener(move |this, _, _, cx| {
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
                                    icon("chevron-right", 14.0, rgba_alpha(t.text_muted, 0.45))
                                        .into_any_element(),
                                    div()
                                        .id(SharedString::from(format!("ql-crumb-{si}")))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(t.small_radius()))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if is_cur { t.text } else { t.text_muted })
                                        .when(!is_cur, |s| {
                                            s
                                                .hover(|h| h.bg(t.muted).text_color(t.text))
                                                .on_tap(cx.listener(move |this, _, _, cx| {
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
                    ))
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
                                    .text_size(t.font(13.0))
                                    .text_color(t.text_muted)
                                    .child("沒有檔案")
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
                                            .rounded(px(t.control_radius()))
                                            .flex()
                                            .items_center()
                                            .gap(px(9.0))
                                            .text_size(t.font(13.0))
                                            .hover(|s| s.bg(t.muted))
                                            .on_tap(cx.listener(move |this, _, _, cx| {
                                                this.navigate_quick_look_subpath(
                                                    next_sub.clone(),
                                                    next_name.clone(),
                                                    is_dir,
                                                    cx,
                                                );
                                            }))
                                            .child(icon(icon_name, 16.0, icon_color))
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
                                                        .text_size(t.font(12.0))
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
                    let drawer_h = (f32::from(window.viewport_size().height) - 120.0 - PICTURE_BAR).max(240.0);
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
                        .relative()
                        .overflow_hidden()
                        .bg(mix(t.muted, t.canvas, 0.6))
                        .px(px(12.0))
                        .pt(px(12.0))
                        .pb(px(PICTURE_BAR))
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
                                        .rounded(px(t.small_radius()))
                                        .object_fit(ObjectFit::Contain),
                                ),
                        )
                        .child(
                            div().absolute().bottom(px(12.0)).left_0().right_0().flex().justify_center()
                                .child(picture_bar(app, "ql", pages, &PictureBarLook::of_theme(&t), &t, cx)),
                        )
                        .into_any_element()
                } else {
                    notice("file-image", t.text_muted, "無法解碼這張圖片".to_owned(), &t)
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
                        .px(px(20.0))
                        .py(px(16.0))
                        .child(div().w_full().max_w(px(760.0)).mx_auto().child(render_markdown_document(app, &content, "ql-md", &t, cx))))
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
                        crate::highlight::language_of(&ql.display_name),
                        truncated,
                        target_line,
                        end_line,
                        &t,
                        cx,
                    )
                }
            }
        })
        .when_some(selected_count, |el, count| {
            el.child(
                div().absolute().bottom(px(14.0)).left_0().right_0().flex().justify_center().child(
                    div()
                        .id("ql-selection")
                        .occlude()
                        .p(px(4.0))
                        .pl(px(14.0))
                        .rounded_full()
                        .bg(t.surface_overlay)
                        .border_1()
                        .border_color(t.border)
                        .shadow(t.shadow(tavcode_design::ShadowToken::FindBar))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(SharedString::from(format!("已選 {count} 行")))
                        .child(crate::ui::controls::button("ql-copy-lines", "複製", None,
                            crate::ui::controls::BtnVariant::Filled, true, false, false, &t,
                            cx.listener(|this, _, _, cx| {
                                if let Some(text) = this.ql_selected_text() {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                    this.toast("已複製選取內容", false);
                                }
                                cx.notify();
                            })))
                        .child(icon_button("ql-selection-clear", "x", "取消選取", side, false, &t,
                            cx.listener(|this, _, _, cx| {
                                this.drawer_state.ql_selected_lines = None;
                                cx.notify();
                            }))),
                ),
            )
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


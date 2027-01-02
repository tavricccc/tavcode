//! Right Surface Drawer (`Files` | `Diff` | `Tasks` | `Subagents` | `Subagent Live` | `Quick Look Preview`).
//! - Per-main-thread surface state: switching main threads saves & restores that thread's own drawer, tabs, and subagent.
//! - Multi-tab 40px header bar with `+` launcher, expand/collapse (`65%` wide), and close button.
//! - Nested expandable file tree, inline collapsible unified diff viewer, background tasks, subagents list,
//!   subagent live view (reusing `composer::render_composer_zone`), and in-drawer Quick Look preview tab.

mod files;
mod diff;
mod tasks;

use files::*;
use diff::*;
pub(super) use diff::DiffText;
use tasks::*;

use crate::ui::shapes::group_corners;
use crate::ui::parts::Tactile;
use crate::ui::disclosure::disclosure;
use crate::file_ref::{ParsedFileRef, RefKind, parse_file_ref};
use crate::format::format_compact_count;
use crate::ui::parts::driver_mark;
use crate::protocol::{DiffFileSummary, FileEntry, Thread, ThreadEvent, ThreadStatus};
use crate::theme::{ThemeTokens, font_mono};
use crate::timeline::{
    background_tasks, clean_single_line, format_elapsed_ms, format_relative_time_compact,
};
use crate::ui::messages::{render_compact_timeline, rgba_alpha};
use crate::ui::parts::{TooltipExt, caption_space, content_card, icon, icon_button, title_bar};
use crate::ui::phone::sheet::SheetHandle;
use crate::ui::lazy::{RowList, lazy_rows};
use crate::ui::quick_look::{PageView, SourceView, render_quick_look_in_drawer};
use crate::ui::{QuickLookState, SurfaceTab, TavcodeApp};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, MouseButton, SharedString, Window, div,
    prelude::*, px, rgba, svg,
};
use crate::ui::parts::CARD_GAP;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub const PREVIEW_TAB: &str = "preview";

#[derive(Debug, Clone)]
pub struct PreviewTarget {
    pub thread_id: String,
    pub event_id: Option<String>,
    pub path: String,
    pub name: String,
    pub data_url: Option<String>,
    pub line: Option<u32>,
    pub end_line: Option<u32>,
}

#[derive(Debug, Clone)]
pub enum DrawerTabKind {
    Files,
    Diff,
    Tasks,
    Subagents,
    Subagent {
        thread_id: String,
    },
    Preview {
        gallery: Vec<PreviewTarget>,
        index: usize,
    },
}

#[derive(Debug, Clone)]
pub struct DrawerTab {
    pub id: String,
    pub kind: DrawerTabKind,
    pub title: String,
}

#[derive(Debug, Clone, Default)]
pub struct ThreadSurfaceView {
    pub open: bool,
    pub tabs: Vec<DrawerTab>,
    pub active_tab_id: Option<String>,
    pub quick_look: Option<QuickLookState>,
}

#[derive(Default)]
pub struct DrawerState {
    /// Saved drawer state per main thread ID (`ThreadSurfaces` in web).
    pub surfaces: HashMap<String, ThreadSurfaceView>,
    pub tabs: Vec<DrawerTab>,
    /// `Some("")` means panel chooser (`.launch`); `Some(id)` selects a tab; `None` means no tab.
    pub active_tab_id: Option<String>,
    pub expanded: bool,
    /// The preview was opened from another tab, not straight from a conversation.
    pub preview_from_panel: bool,

    // Diff panel state (per thread)
    pub diff_files: HashMap<String, Vec<DiffFileSummary>>,
    pub diff_loading: HashSet<String>,
    pub diff_expanded: HashMap<String, HashSet<String>>,
    pub(in crate::ui) diff_contents: HashMap<(String, String), Rc<DiffText>>,
    pub(super) diff_list: RefCell<Option<DiffList>>,
    pub diff_file_loading: HashSet<(String, String)>,

    // Files tree state (per thread)
    pub files_tree: HashMap<(String, String), Vec<FileEntry>>,
    pub files_expanded: HashMap<String, HashSet<String>>,

    // Tasks panel state
    pub expanded_tasks: HashSet<String>,

    // Quick Look view toggles & interactive lightbox/search/selection state
    pub ql_source_mode: bool,
    /// Long lines run off the side instead of wrapping.
    pub ql_no_wrap: bool,
    pub ql_zoomed: bool,
    pub ql_zoom: f32,
    pub ql_pan_x: f32,
    pub ql_pan_y: f32,
    pub ql_panning: bool,
    pub ql_pan_anchor: Option<(f32, f32, f32, f32)>,
    pub ql_lightbox_open: bool,
    pub ql_find_open: bool,
    pub ql_find_query: String,
    pub ql_find_match_idx: usize,
    pub ql_selected_lines: Option<(usize, usize)>,
    /// The text file or table on screen, ready to draw.
    pub(super) ql_source: RefCell<Option<Rc<SourceView>>>,
    pub(super) ql_page: RefCell<Option<Rc<PageView>>>,
    /// The menu with the less common actions of the preview.
    pub ql_menu_open: bool,
    pub hovered_tab_id: Option<String>,
}

impl DrawerState {
    pub fn reset_quick_look_view(&mut self, close_lightbox: bool) {
        self.ql_zoomed = false;
        self.ql_zoom = 1.0;
        self.ql_pan_x = 0.0;
        self.ql_pan_y = 0.0;
        self.ql_panning = false;
        self.ql_pan_anchor = None;
        if close_lightbox {
            self.ql_lightbox_open = false;
        }
        self.ql_find_open = false;
        self.ql_find_query.clear();
        self.ql_find_match_idx = 0;
        self.ql_selected_lines = None;
        self.ql_menu_open = false;
    }

    pub fn effective_ql_zoom(&self) -> f32 {
        if self.ql_zoom > 0.0 {
            self.ql_zoom.clamp(0.25, 6.0)
        } else if self.ql_zoomed {
            1.35
        } else {
            1.0
        }
    }
    pub fn save_for(&mut self, thread_id: Option<&str>, open: bool, ql: Option<QuickLookState>) {
        let Some(tid) = thread_id else { return };
        if self.tabs.is_empty() && !open {
            self.surfaces.remove(tid);
        } else {
            self.surfaces.insert(
                tid.to_string(),
                ThreadSurfaceView {
                    open,
                    tabs: self.tabs.clone(),
                    active_tab_id: self.active_tab_id.clone(),
                    quick_look: ql,
                },
            );
        }
    }

    pub fn restore_for(
        &mut self,
        thread_id: Option<&str>,
        live_thread_ids: &HashSet<String>,
    ) -> (bool, Option<QuickLookState>) {
        let Some(tid) = thread_id else {
            self.tabs.clear();
            self.active_tab_id = None;
            return (false, None);
        };
        let Some(view) = self.surfaces.get(tid).cloned() else {
            self.tabs.clear();
            self.active_tab_id = None;
            return (false, None);
        };
        let tabs: Vec<DrawerTab> = view
            .tabs
            .into_iter()
            .filter(|tab| match &tab.kind {
                DrawerTabKind::Subagent { thread_id } => live_thread_ids.contains(thread_id),
                _ => true,
            })
            .collect();
        let active = match view.active_tab_id.as_deref() {
            Some("") => Some(String::new()),
            Some(id) if tabs.iter().any(|t| t.id == id) => Some(id.to_string()),
            _ => tabs.last().map(|t| t.id.clone()),
        };
        let open = view.open && !tabs.is_empty();
        self.tabs = tabs;
        self.active_tab_id = active;
        (open, view.quick_look)
    }

    pub fn forget(&mut self, thread_id: &str) {
        self.surfaces.remove(thread_id);
        self.diff_files.remove(thread_id);
        self.diff_expanded.remove(thread_id);
        self.files_expanded.remove(thread_id);
    }

    pub fn active_tab(&self) -> Option<&DrawerTab> {
        let id = self.active_tab_id.as_deref()?;
        if id.is_empty() {
            return None;
        }
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn ensure_tab(&mut self, tab: DrawerTab) {
        if let Some(existing) = self.tabs.iter_mut().find(|t| t.id == tab.id) {
            *existing = tab.clone();
        } else {
            self.tabs.push(tab.clone());
        }
        self.active_tab_id = Some(tab.id);
    }

    /// Close a tab; returns `true` if drawer should stay open, `false` if last tab was closed.
    pub fn close_tab(&mut self, tab_id: &str) -> bool {
        let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return !self.tabs.is_empty();
        };
        self.tabs.remove(pos);
        if self.active_tab_id.as_deref() == Some(tab_id) {
            if self.tabs.is_empty() {
                self.active_tab_id = None;
                return false;
            }
            let next_ix = pos.min(self.tabs.len() - 1);
            self.active_tab_id = Some(self.tabs[next_ix].id.clone());
        }
        !self.tabs.is_empty()
    }
}

// ---------------------------------------------------------------------------
// App-level drawer actions
// ---------------------------------------------------------------------------

impl TavcodeApp {
    /// Effective drawer width, clamped to the active responsive viewport on mobile/compact screens.
    pub(crate) fn drawer_width_in(&self, window: &Window) -> f32 {
        let spec = self.responsive_spec(window);
        let vp_w = super::parts::usable_width(window);
        if spec.overlay {
            return vp_w.min(tavcode_design::design().components.phone.sheet_max_width);
        }
        let snap = tavcode_design::design();
        let style = snap.components.workspace.get(self.size_class);
        let min = style.drawer_min_width;
        if self.drawer_state.expanded {
            (vp_w * style.drawer_expanded_share).clamp(420.0, (vp_w - 300.0).max(420.0))
        } else {
            let max_w = if self.sidebar_open && !spec.overlay {
                (vp_w - self.sidebar_width_in(window) - 330.0).max(min)
            } else {
                (vp_w - 404.0).max(min)
            };
            self.drawer_width.clamp(min, max_w)
        }
    }

    pub(crate) fn launcher_visible(&self) -> bool {
        self.drawer_open
            && matches!(self.active_modal, super::ActiveModal::None)
            && self.drawer_state.active_tab().is_none()
            && self.active_thread().is_some()
    }

    /// Opens the panel where it was left.
    pub(crate) fn show_drawer(&mut self, cx: &mut Context<Self>) {
        if self.phone.active() && self.drawer_state.active_tab().is_none() {
            let changed = self.active_thread().is_some_and(|t| t.diff_added > 0 || t.diff_removed > 0);
            self.open_surface_kind(if changed { SurfaceTab::Diff } else { SurfaceTab::Files }, cx);
            return;
        }
        self.drawer_open = true;
        self.refresh_drawer_data();
        cx.notify();
    }

    /// Opens the panel for a preview and remembers what going back from it leads to.
    pub(super) fn show_drawer_for_preview(&mut self) {
        let previewing = self.drawer_state.active_tab_id.as_deref() == Some(PREVIEW_TAB);
        if !(self.drawer_open && previewing) {
            self.drawer_state.preview_from_panel = self.drawer_open;
        }
        self.drawer_open = true;
    }

    /// Drops the preview. `true` when its tab was the last one.
    pub(super) fn close_preview(&mut self) -> bool {
        self.quick_look = None;
        self.drawer_state.reset_quick_look_view(true);
        !self.drawer_state.close_tab(PREVIEW_TAB)
    }

    pub(crate) fn open_surface_kind(&mut self, kind: SurfaceTab, cx: &mut Context<Self>) {
        let (id, tab_kind, title) = match kind {
            SurfaceTab::Files => ("files", DrawerTabKind::Files, "檔案"),
            SurfaceTab::Diff => ("diff", DrawerTabKind::Diff, "變更"),
            SurfaceTab::Tasks => ("tasks", DrawerTabKind::Tasks, "背景作業"),
            SurfaceTab::Subagents => ("subagents", DrawerTabKind::Subagents, "子代理"),
        };
        self.drawer_open = true;
        self.drawer_state.ensure_tab(DrawerTab {
            id: id.to_string(),
            kind: tab_kind,
            title: title.to_string(),
        });
        self.refresh_drawer_data();
        cx.notify();
    }

    /// Opens a child conversation: a tab of the panel, or a page of its own on a phone.
    pub(crate) fn open_subagent_tab(&mut self, child_id: String, cx: &mut Context<Self>) {
        if !self.events_by_thread.contains_key(&child_id) {
            self.fetch_thread_history(child_id.clone());
        }
        if self.phone.active() {
            self.push_subagent(child_id);
            cx.notify();
            return;
        }
        let title = self
            .threads
            .iter()
            .find(|t| t.id == child_id)
            .map(|t| {
                if t.title.is_empty() {
                    t.id.clone()
                } else {
                    t.title.clone()
                }
            })
            .unwrap_or_else(|| child_id.clone());
        let tab_id = format!("sub_{child_id}");
        self.drawer_open = true;
        self.drawer_state.ensure_tab(DrawerTab {
            id: tab_id,
            kind: DrawerTabKind::Subagent {
                thread_id: child_id.clone(),
            },
            title,
        });
        cx.notify();
    }

    pub(crate) fn open_preview_gallery(
        &mut self,
        gallery: Vec<PreviewTarget>,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = gallery.get(index).cloned() else {
            return;
        };
        let keep_lightbox = self.drawer_state.ql_lightbox_open;
        self.show_drawer_for_preview();
        self.drawer_state.reset_quick_look_view(!keep_lightbox);
        self.drawer_state.ql_source_mode = target.line.is_some();
        self.drawer_state.ensure_tab(DrawerTab {
            id: PREVIEW_TAB.to_string(),
            kind: DrawerTabKind::Preview {
                gallery,
                index,
            },
            title: target.name.clone(),
        });

        if let Some(du) = target.data_url {
            self.open_quick_look_data_url(target.thread_id, target.path, target.name, du, cx);
        } else {
            let mut fr = parse_file_ref(&target.path, "")
                .unwrap_or_else(|| ParsedFileRef::from_path(&target.path));
            if target.line.is_some() {
                fr.line = target.line;
                fr.end_line = target.end_line;
            }
            self.open_quick_look_in_drawer_for_thread(
                Some(target.thread_id),
                fr,
                target.event_id,
                cx,
            );
        }
    }

    pub(crate) fn set_preview_gallery_index(&mut self, next_idx: isize, cx: &mut Context<Self>) {
        let existing = self.drawer_state.tabs.iter().find_map(|tab| match &tab.kind {
            DrawerTabKind::Preview { gallery, .. } if gallery.len() > 1 => Some(gallery.clone()),
            _ => None,
        });
        let Some(gallery) = existing else { return };
        let len = gallery.len() as isize;
        let wrapped = ((next_idx % len) + len) as usize;
        self.open_preview_gallery(gallery, wrapped, cx);
    }
}

// ---------------------------------------------------------------------------
// SurfaceDrawer main render
// ---------------------------------------------------------------------------

pub fn render_surface_drawer(
    app: &mut TavcodeApp,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let t = app.theme.clone();
    let width = app.drawer_width_in(window);

    let parent = app.active_thread().cloned();
    let active_tab = app.drawer_state.active_tab().cloned();
    let active_tab_id = app.drawer_state.active_tab_id.clone();

    // Order active tab first (matching CSS `.tabs > div[aria-current="true"] { order: -1; }`)
    let mut ordered_tabs = app.drawer_state.tabs.clone();
    if let Some(aid) = &active_tab_id {
        if let Some(pos) = ordered_tabs.iter().position(|x| &x.id == aid) {
            let active_item = ordered_tabs.remove(pos);
            ordered_tabs.insert(0, active_item);
        }
    }

    let body = render_drawer_body(app, parent.as_ref(), active_tab.as_ref(), width - CARD_GAP, None, &t, window, cx);

    div()
        .w(px(width))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        // 40px top header bar (.surface > .bar): doubles as window drag titlebar and leaves room for the window buttons
        .child(
            title_bar()
                .pl(px(8.0))
                .pr(px(12.0 + caption_space()))
                .gap(px(3.0))
                // Scrollable tabs strip
                .child(
                    div()
                        .id("drawer-tabs-strip")
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(px(3.0))
                        .min_w_0()
                        .overflow_x_scroll()
                        .children(ordered_tabs.into_iter().enumerate().map(|(ti, tab)| {
                            let is_cur = active_tab_id.as_deref() == Some(tab.id.as_str());
                            let is_hovered =
                                app.drawer_state.hovered_tab_id.as_deref() == Some(tab.id.as_str());
                            let tid_sel = tab.id.clone();
                            let tid_mid = tab.id.clone();
                            let tid_close = tab.id.clone();
                            let tid_hover = tab.id.clone();
                            let icon_name = match tab.kind {
                                DrawerTabKind::Files => "files",
                                DrawerTabKind::Diff => "file-diff",
                                DrawerTabKind::Tasks => "activity",
                                DrawerTabKind::Subagents | DrawerTabKind::Subagent { .. } => "bot",
                                DrawerTabKind::Preview { .. } => crate::file_icons::file_icon(&tab.title),
                            };
                            div()
                                .id(SharedString::from(format!("dtab-wrap-{ti}")))
                                .occlude()
                                .flex_none()
                                .max_w(px(165.0))
                                .h(px(26.0))
                                .px(px(5.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .on_hover(cx.listener(move |this, hovering: &bool, _, cx| {
                                    if *hovering {
                                        this.drawer_state.hovered_tab_id = Some(tid_hover.clone());
                                    } else if this.drawer_state.hovered_tab_id.as_deref()
                                        == Some(tid_hover.as_str())
                                    {
                                        this.drawer_state.hovered_tab_id = None;
                                    }
                                    cx.notify();
                                }))
                                .when(is_cur, |s| {
                                    s.bg(t.accent_surface)
                                        .text_color(t.accent_surface_foreground)
                                        .font_weight(FontWeight::SEMIBOLD)
                                })
                                .when(!is_cur, |s| {
                                    s.text_color(t.text_muted)
                                        .hover(|h| h.bg(t.hover_overlay()).text_color(t.text))
                                })
                                .on_mouse_down(
                                    MouseButton::Middle,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let last = if tid_mid == PREVIEW_TAB { this.close_preview() } else { !this.drawer_state.close_tab(&tid_mid) };
                                        this.drawer_open &= !last;
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("dtab-btn-{ti}")))
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(24.0))
                                        .px(px(3.0))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .text_size(t.font(12.0))
                                        .on_tap(cx.listener(move |this, _, _, cx| {
                                            this.drawer_state.active_tab_id =
                                                Some(tid_sel.clone());
                                            this.refresh_drawer_data();
                                            cx.notify();
                                        }))
                                        .child(icon(
                                            icon_name,
                                            12.0,
                                            if is_cur {
                                                t.accent_surface_foreground
                                            } else {
                                                t.text_muted
                                            },
                                        ))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .child(SharedString::from(tab.title)),
                                        ),
                                )
                                .when(is_hovered || is_cur, |el| {
                                    el.child(
                                        div()
                                            .id(SharedString::from(format!("dtab-x-{ti}")))
                                                .w(px(16.0))
                                            .h(px(18.0))
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .flex_none()
                                            .hover(|s| s.bg(t.hover_overlay()))
                                            .active(|s| s.bg(t.press_overlay()))
                                            .tip("關閉分頁", &t)
                                            .on_tap(cx.listener(move |this, _, _, cx| {
                                                let last = if tid_close == PREVIEW_TAB { this.close_preview() } else { !this.drawer_state.close_tab(&tid_close) };
                                                this.drawer_open &= !last;
                                                cx.notify();
                                            }))
                                            .child(icon(
                                                "x",
                                                11.0,
                                                rgba_alpha(
                                                    if is_cur {
                                                        t.accent_surface_foreground
                                                    } else {
                                                        t.text_muted
                                                    },
                                                    0.65,
                                                ),
                                            )),
                                    )
                                })
                        })),
                )
                // "+" panel launcher button
                .child(icon_button(
                    "drawer-add-tab",
                    "plus",
                    "開啟面板",
                    28.0,
                    active_tab_id.as_deref() == Some(""),
                    &t,
                    cx.listener(|this, _, _, cx| {
                        this.drawer_state.active_tab_id = Some(String::new());
                        cx.notify();
                    }),
                ))
                .child(div().flex_1())
                // Expand / restore width button
                .child(icon_button(
                    "drawer-expand",
                    if app.drawer_state.expanded {
                        "minimize-2"
                    } else {
                        "maximize-2"
                    },
                    if app.drawer_state.expanded {
                        "恢復面板寬度"
                    } else {
                        "展開面板"
                    },
                    28.0,
                    app.drawer_state.expanded,
                    &t,
                    cx.listener(|this, _, _, cx| {
                        this.drawer_state.expanded = !this.drawer_state.expanded;
                        cx.notify();
                    }),
                ))
                // Close drawer button (aria-pressed="true" -> accent_surface pill)
                .child(icon_button(
                    "drawer-close",
                    "panel-right",
                    "關閉面板",
                    28.0,
                    true,
                    &t,
                    cx.listener(|this, _, _, cx| {
                        this.drawer_open = false;
                        cx.notify();
                    }),
                )),
        )
        // Body
        .child(
            content_card(false, &t)
                .overflow_hidden()
                .child(body),
        )
}

/// The panel in the sheet of a phone: its four lists as one switch, or a preview.
pub(super) fn render_surface_sheet(
    app: &mut TavcodeApp,
    sheet: &SheetHandle,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let t = app.theme.clone();
    let style = &t.ui.components.phone;
    let parent = app.active_thread().cloned();
    let tab = app.drawer_state.active_tab().cloned();
    let width = app.drawer_width_in(window);
    let current = tab.as_ref().and_then(|tab| match tab.kind {
        DrawerTabKind::Files => Some(SurfaceTab::Files),
        DrawerTabKind::Diff => Some(SurfaceTab::Diff),
        DrawerTabKind::Tasks => Some(SurfaceTab::Tasks),
        DrawerTabKind::Subagents | DrawerTabKind::Subagent { .. } => Some(SurfaceTab::Subagents),
        DrawerTabKind::Preview { .. } => None,
    });
    let body = render_drawer_body(app, parent.as_ref(), tab.as_ref(), width, Some(sheet), &t, window, cx);
    let close = sheet.clone();
    div()
        .size_full()
        .flex()
        .flex_col()
        .when_some(current, |el, current| {
            el.child(
                div()
                    .flex_none()
                    .px(px(10.0))
                    .pb(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div().flex_1().min_w_0().p(px(2.0)).rounded_full().bg(t.muted).flex().gap(px(2.0)).children(
                            LAUNCHER.iter().map(|&(kind, label, key, _)| {
                                let picked = kind == current;
                                div()
                                    .id(key)
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(38.0))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(t.font(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .map(|s| if picked { s.bg(t.canvas).text_color(t.text) } else { s.text_color(t.text_muted) })
                                    .on_pick(cx.listener(move |this, _, _, cx| this.open_surface_kind(kind, cx)))
                                    .child(label)
                            }),
                        ),
                    )
                    .child(icon_button("surface-close", "x", "關閉面板", style.top_button_size, false, &t, move |_, window, _| {
                        close.close(window);
                    })),
            )
        })
        .child(div().flex_1().min_h_0().w_full().flex().flex_col().overflow_hidden().child(body))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_drawer_body(
    app: &mut TavcodeApp,
    parent: Option<&Thread>,
    active_tab: Option<&DrawerTab>,
    drawer_width: f32,
    sheet: Option<&SheetHandle>,
    t: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    if let Some(tab) = active_tab {
        if let DrawerTabKind::Preview { gallery, index } = &tab.kind {
            return render_quick_look_in_drawer(app, gallery, *index, sheet, window, cx);
        }
    }

    let Some(parent) = parent else {
        return div()
            .py(px(28.0))
            .flex()
            .justify_center()
            .text_size(t.font(13.0))
            .text_color(t.text_muted)
            .child("請先選擇對話")
            .into_any_element();
    };

    let Some(tab) = active_tab else {
        return render_launcher(t, cx);
    };

    match &tab.kind {
        DrawerTabKind::Files => render_files_surface(app, parent, t, cx),
        DrawerTabKind::Diff => render_diff_surface(app, parent, t, cx),
        DrawerTabKind::Tasks => render_tasks_surface(app, parent, t, cx),
        DrawerTabKind::Subagents => render_subagents_list(app, parent, t, cx),
        DrawerTabKind::Subagent { thread_id } => {
            if let Some(child) = app.threads.iter().find(|x| &x.id == thread_id).cloned() {
                render_subagent_live_view(app, &child, drawer_width, t, cx)
            } else {
                render_subagents_list(app, parent, t, cx)
            }
        }
        DrawerTabKind::Preview { .. } => unreachable!(),
    }
}

const LAUNCHER: [(SurfaceTab, &str, &str, &str); 4] = [
    (SurfaceTab::Files, "檔案", "F", "icons/files.svg"),
    (SurfaceTab::Diff, "變更", "D", "icons/file-diff.svg"),
    (SurfaceTab::Tasks, "背景作業", "B", "icons/activity.svg"),
    (SurfaceTab::Subagents, "子代理", "A", "icons/bot.svg"),
];

/// The panel a single key opens while the list of panels shows.
pub fn launcher_key(key: &str) -> Option<SurfaceTab> {
    LAUNCHER.iter().find(|(_, _, hint, _)| hint.eq_ignore_ascii_case(key)).map(|(kind, ..)| *kind)
}

fn render_launcher(t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    div()
        .flex_1()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .pb(px(40.0))
        .child(
            div()
                .w(px(280.0))
                .max_w(gpui::relative(0.88))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .mb(px(14.0))
                        .flex()
                        .justify_center()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(t.font(14.0))
                        .text_color(t.text)
                        .child("開啟面板"),
                )
                .children(LAUNCHER.iter().enumerate().map(|(i, (kind, label, key, icon))| {
                    let k = *kind;
                    div()
                        .id(SharedString::from(format!("launch-item-{i}")))
                        .h(px(34.0))
                        .px(px(10.0))
                        .rounded(px(t.control_radius()))
                        .flex()
                        .items_center()
                        .gap(px(11.0))
                        .text_size(t.font(14.0))
                        .text_color(t.text)
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            this.open_surface_kind(k, cx);
                        }))
                        .child(svg().path(*icon).size(px(16.0)).text_color(t.text_muted))
                        .child(div().flex_1().child(*label))
                        .child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded_full()
                                .bg(t.hover_overlay())
                                .text_size(t.font(12.0))
                                .text_color(t.text_muted)
                                .child(*key),
                        )
                })),
        )
        .into_any_element()
}


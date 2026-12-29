//! Right Surface Drawer (`Files` | `Diff` | `Tasks` | `Subagents` | `Subagent Live` | `Quick Look Preview`).
//! Faithfully mirrors `apps/web/src/components/SurfaceDrawer.tsx` and `lib/threadSurface.ts`:
//! - Per-main-thread surface state: switching main threads saves & restores that thread's own drawer, tabs, and subagent.
//! - Multi-tab 40px header bar with `+` launcher, expand/collapse (`65%` wide), and close button.
//! - Nested expandable file tree, inline collapsible unified diff viewer, background tasks, subagents list,
//!   subagent live view (reusing `composer::render_composer_zone`), and in-drawer Quick Look preview tab.

use crate::file_ref::{ParsedFileRef, RefKind, parse_file_ref};
use crate::format::format_compact_count;
use crate::icons::{driver_icon_color, driver_icon_path};
use crate::protocol::{DiffFileSummary, FileEntry, Thread, ThreadEvent, ThreadStatus};
use crate::theme::{FONT_MONO, ThemeTokens};
use crate::timeline::{
    background_tasks, clean_single_line, format_elapsed_ms, format_relative_time_compact,
};
use crate::ui::messages::{render_compact_timeline, rgba_alpha};
use crate::ui::quick_look::render_quick_look_in_drawer;
use crate::ui::{QuickLookState, SurfaceTab, TavcodeApp};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, MouseButton, SharedString, Window, div,
    prelude::*, px, rgba, svg,
};
use std::collections::{HashMap, HashSet};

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

    // Diff panel state (per thread)
    pub diff_files: HashMap<String, Vec<DiffFileSummary>>,
    pub diff_loading: HashSet<String>,
    pub diff_expanded: HashMap<String, HashSet<String>>,
    pub diff_contents: HashMap<(String, String), String>,
    pub diff_file_loading: HashSet<(String, String)>,

    // Files tree state (per thread)
    pub files_tree: HashMap<(String, String), Vec<FileEntry>>,
    pub files_expanded: HashMap<String, HashSet<String>>,

    // Tasks panel state
    pub expanded_tasks: HashSet<String>,

    // Quick Look view toggles
    pub ql_source_mode: bool,
    pub ql_zoomed: bool,
    pub hovered_tab_id: Option<String>,
}

impl DrawerState {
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
    pub fn open_surface_kind(&mut self, kind: SurfaceTab, cx: &mut Context<Self>) {
        let (id, tab_kind, title) = match kind {
            SurfaceTab::Files => ("files", DrawerTabKind::Files, "檔案"),
            SurfaceTab::Diff => ("diff", DrawerTabKind::Diff, "變更"),
            SurfaceTab::Tasks => ("tasks", DrawerTabKind::Tasks, "背景作業"),
            SurfaceTab::Subagents => ("subagents", DrawerTabKind::Subagents, "子代理"),
        };
        self.drawer_open = true;
        self.drawer_tab = kind;
        self.drawer_state.ensure_tab(DrawerTab {
            id: id.to_string(),
            kind: tab_kind,
            title: title.to_string(),
        });
        self.refresh_drawer_data();
        cx.notify();
    }

    pub fn open_subagent_tab(&mut self, child_id: String, cx: &mut Context<Self>) {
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
        if !self.events_by_thread.contains_key(&child_id) {
            self.fetch_thread_history_public(child_id);
        }
        cx.notify();
    }

    pub fn open_preview_gallery(
        &mut self,
        gallery: Vec<PreviewTarget>,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = gallery.get(index).cloned() else {
            return;
        };
        self.drawer_open = true;
        self.drawer_state.ql_zoomed = false;
        self.drawer_state.ql_source_mode = target.line.is_some();
        self.drawer_state.ensure_tab(DrawerTab {
            id: "preview".to_string(),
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
            self.open_quick_look_in_drawer(fr, target.event_id, cx);
        }
    }

    pub fn set_preview_gallery_index(&mut self, next_idx: isize, cx: &mut Context<Self>) {
        let existing = self.drawer_state.tabs.iter().find_map(|tab| match &tab.kind {
            DrawerTabKind::Preview { gallery, .. } if gallery.len() > 1 => Some(gallery.clone()),
            _ => None,
        });
        let Some(gallery) = existing else { return };
        let len = gallery.len() as isize;
        let wrapped = ((next_idx % len) + len) as usize;
        self.open_preview_gallery(gallery, wrapped, cx);
    }

    pub fn toggle_diff_file(&mut self, thread_id: String, path: String, cx: &mut Context<Self>) {
        let expanded = self
            .drawer_state
            .diff_expanded
            .entry(thread_id.clone())
            .or_default();
        let now_open = if expanded.contains(&path) {
            expanded.remove(&path);
            false
        } else {
            expanded.insert(path.clone());
            true
        };
        if now_open
            && !self
                .drawer_state
                .diff_contents
                .contains_key(&(thread_id.clone(), path.clone()))
        {
            self.drawer_state
                .diff_file_loading
                .insert((thread_id.clone(), path.clone()));
            self.load_diff_file(thread_id, path);
        }
        cx.notify();
    }

    pub fn toggle_files_dir(&mut self, thread_id: String, dir: String, cx: &mut Context<Self>) {
        let expanded = self
            .drawer_state
            .files_expanded
            .entry(thread_id.clone())
            .or_default();
        let now_open = if expanded.contains(&dir) {
            expanded.remove(&dir);
            false
        } else {
            expanded.insert(dir.clone());
            true
        };
        if now_open
            && !self
                .drawer_state
                .files_tree
                .contains_key(&(thread_id.clone(), dir.clone()))
        {
            self.load_drawer_files_dir(thread_id, dir);
        }
        cx.notify();
    }

    pub fn load_drawer_files_dir(&self, thread_id: String, dir: String) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id) else {
            return;
        };
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(b) => b,
            Err(err) => {
                let _ = ui_tx.send(crate::ui::UiSignal::Toast {
                    text: err,
                    is_error: true,
                });
                return;
            }
        };
        self.rt.spawn(async move {
            let dir_opt = if dir.is_empty() {
                None
            } else {
                Some(dir.as_str())
            };
            if let Ok(mut entries) = api.list_files(&thread_id, dir_opt, base.as_deref()).await {
                entries.sort_by(|a, b| {
                    b.is_directory
                        .cmp(&a.is_directory)
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                let _ = ui_tx.send(crate::ui::UiSignal::DrawerFilesLoaded {
                    thread_id,
                    dir,
                    entries,
                });
            }
        });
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
    let vp_w = f32::from(window.viewport_size().width);
    let width = if app.drawer_state.expanded {
        (vp_w * 0.65).clamp(420.0, (vp_w - 300.0).max(420.0))
    } else {
        let max_w = if app.sidebar_open {
            (vp_w - app.sidebar_width - 330.0).max(346.0)
        } else {
            (vp_w - 404.0).max(346.0)
        };
        app.drawer_width.clamp(346.0, max_w)
    };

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

    let body = render_drawer_body(app, parent.as_ref(), active_tab.as_ref(), &t, window, cx);

    div()
        .w(px(width))
        .flex_none()
        .h_full()
        .bg(t.canvas)
        .border_l_1()
        .border_color(t.border)
        .flex()
        .flex_col()
        .overflow_hidden()
        // 40px top header bar (.surface > .bar)
        .child(
            div()
                .h(px(40.0))
                .flex_none()
                .pl(px(8.0))
                .pr(px(12.0))
                .flex()
                .items_center()
                .gap(px(3.0))
                // Scrollable tabs strip
                .child(
                    div()
                        .id("drawer-tabs-strip")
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
                            let icon = match tab.kind {
                                DrawerTabKind::Files => "icons/files.svg",
                                DrawerTabKind::Diff => "icons/file-diff.svg",
                                DrawerTabKind::Tasks => "icons/activity.svg",
                                DrawerTabKind::Subagents | DrawerTabKind::Subagent { .. } => {
                                    "icons/bot.svg"
                                }
                                DrawerTabKind::Preview { .. } => "icons/file-code-2.svg",
                            };
                            div()
                                .id(SharedString::from(format!("dtab-wrap-{ti}")))
                                .flex_none()
                                .max_w(px(165.0))
                                .h(px(26.0))
                                .px(px(5.0))
                                .rounded(px(t.radius(20.0)))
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
                                        if !this.drawer_state.close_tab(&tid_mid) {
                                            this.drawer_open = false;
                                        }
                                        if tid_mid == "preview" {
                                            this.quick_look = None;
                                        }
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
                                        .text_size(px(12.0))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.drawer_state.active_tab_id =
                                                Some(tid_sel.clone());
                                            this.refresh_drawer_data();
                                            cx.notify();
                                        }))
                                        .child(svg().path(icon).size(px(12.0)).text_color(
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
                                .when(is_hovered, |el| {
                                    el.child(
                                        div()
                                            .id(SharedString::from(format!("dtab-x-{ti}")))
                                            .w(px(16.0))
                                            .h(px(18.0))
                                            .rounded(px(999.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .flex_none()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.hover_overlay()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !this.drawer_state.close_tab(&tid_close) {
                                                    this.drawer_open = false;
                                                }
                                                if tid_close == "preview" {
                                                    this.quick_look = None;
                                                }
                                                cx.notify();
                                            }))
                                            .child(
                                                svg()
                                                    .path("icons/x.svg")
                                                    .size(px(11.0))
                                                    .text_color(rgba_alpha(
                                                        if is_cur {
                                                            t.accent_surface_foreground
                                                        } else {
                                                            t.text_muted
                                                        },
                                                        0.6,
                                                    )),
                                            ),
                                    )
                                })
                        })),
                )
                // "+" panel launcher button
                .child(
                    div()
                        .id("drawer-add-tab")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drawer_state.active_tab_id = Some(String::new());
                            cx.notify();
                        }))
                        .child(svg().path("icons/plus.svg").size(px(15.0)).text_color(t.text_muted)),
                )
                .child(div().flex_1())
                // Expand / restore width button
                .child(
                    div()
                        .id("drawer-expand")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drawer_state.expanded = !this.drawer_state.expanded;
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path(if app.drawer_state.expanded {
                                    "icons/minimize-2.svg"
                                } else {
                                    "icons/maximize-2.svg"
                                })
                                .size(px(15.0))
                                .text_color(t.text_muted),
                        ),
                )
                // Close drawer button (aria-pressed="true" -> accent_surface pill matching Electron)
                .child(
                    div()
                        .id("drawer-close")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(999.0))
                        .bg(t.accent_surface)
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drawer_open = false;
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path("icons/panel-right.svg")
                                .size(px(15.0))
                                .text_color(t.accent_surface_foreground),
                        ),
                ),
        )
        // Body
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(body),
        )
}

fn render_drawer_body(
    app: &mut TavcodeApp,
    parent: Option<&Thread>,
    active_tab: Option<&DrawerTab>,
    t: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    if let Some(tab) = active_tab {
        if let DrawerTabKind::Preview { gallery, index } = &tab.kind {
            return render_quick_look_in_drawer(app, gallery, *index, window, cx);
        }
    }

    let Some(parent) = parent else {
        return div()
            .py(px(28.0))
            .flex()
            .justify_center()
            .text_size(px(13.0))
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
                render_subagent_live_view(app, &child, t, cx)
            } else {
                render_subagents_list(app, parent, t, cx)
            }
        }
        DrawerTabKind::Preview { .. } => unreachable!(),
    }
}

fn render_launcher(t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let items: &[(SurfaceTab, &str, &str, &str)] = &[
        (SurfaceTab::Files, "檔案", "F", "icons/files.svg"),
        (SurfaceTab::Diff, "變更", "D", "icons/file-diff.svg"),
        (SurfaceTab::Tasks, "背景作業", "B", "icons/activity.svg"),
        (SurfaceTab::Subagents, "子代理", "A", "icons/bot.svg"),
    ];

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
                        .text_size(px(14.0))
                        .text_color(t.text)
                        .child("開啟面板"),
                )
                .children(items.iter().enumerate().map(|(i, (kind, label, key, icon))| {
                    let k = *kind;
                    div()
                        .id(SharedString::from(format!("launch-item-{i}")))
                        .h(px(34.0))
                        .px(px(10.0))
                        .rounded(px(t.radius(12.0)))
                        .flex()
                        .items_center()
                        .gap(px(11.0))
                        .text_size(px(13.5))
                        .text_color(t.text)
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_surface_kind(k, cx);
                        }))
                        .child(svg().path(*icon).size(px(16.0)).text_color(t.text_muted))
                        .child(div().flex_1().child(*label))
                        .child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(5.0))
                                .bg(t.hover_overlay())
                                .text_size(px(12.0))
                                .text_color(t.text_muted)
                                .child(*key),
                        )
                })),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Files Surface (nested expandable tree matching SurfaceDrawer.tsx)
// ---------------------------------------------------------------------------

fn render_files_surface(
    app: &TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let tid = &thread.id;
    let root_entries = app
        .drawer_state
        .files_tree
        .get(&(tid.clone(), String::new()));

    let content = match root_entries {
        None => div()
            .py(px(32.0))
            .flex()
            .justify_center()
            .text_size(px(12.5))
            .text_color(t.text_muted)
            .child("讀取資料夾中…")
            .into_any_element(),
        Some(list) if list.is_empty() => div()
            .py(px(32.0))
            .flex()
            .justify_center()
            .text_size(px(12.5))
            .text_color(t.text_muted)
            .child("空資料夾")
            .into_any_element(),
        Some(_) => {
            let mut rows = Vec::new();
            collect_file_tree_rows(app, tid, "", 0, &mut rows, t, cx);
            div()
                .flex()
                .flex_col()
                .children(rows)
                .into_any_element()
        }
    };

    div()
        .id("drawer-files-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(8.0))
        .child(content)
        .into_any_element()
}

fn collect_file_tree_rows(
    app: &TavcodeApp,
    thread_id: &str,
    dir: &str,
    depth: usize,
    out: &mut Vec<AnyElement>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) {
    let Some(entries) = app
        .drawer_state
        .files_tree
        .get(&(thread_id.to_string(), dir.to_string()))
    else {
        return;
    };
    let expanded_set = app.drawer_state.files_expanded.get(thread_id);

    for entry in entries {
        let is_dir = entry.is_directory;
        let is_open = is_dir && expanded_set.is_some_and(|s| s.contains(&entry.path));
        let path = entry.path.clone();
        let name = entry.name.clone();
        let tid = thread_id.to_string();
        let row_idx = out.len();

        let icon = if is_dir {
            if is_open {
                "icons/folder-open.svg"
            } else {
                "icons/folder.svg"
            }
        } else {
            "icons/file-code-2.svg"
        };
        let icon_color = if is_dir {
            rgba_alpha(t.text, 0.70)
        } else {
            rgba_alpha(t.text, 0.55)
        };

        out.push(
            div()
                .id(SharedString::from(format!("ftree-{row_idx}")))
                .w_full()
                .pl(px((depth as f32) * 16.0 + 10.0))
                .pr(px(10.0))
                .py(px(6.0))
                .rounded(px(t.radius(12.0)))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(12.5))
                .text_color(t.text)
                .cursor_pointer()
                .hover(|s| s.bg(t.hover_overlay()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_dir {
                        this.toggle_files_dir(tid.clone(), path.clone(), cx);
                    } else {
                        let fr = parse_file_ref(&path, "").unwrap_or(ParsedFileRef {
                            path: path.clone(),
                            name: name.clone(),
                            ext: String::new(),
                            kind: RefKind::File,
                            line: None,
                            end_line: None,
                        });
                        this.open_quick_look(fr, None, cx);
                    }
                }))
                .child(svg().path(icon).size(px(14.0)).text_color(icon_color))
                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(entry.name.clone())))
                .into_any_element(),
        );

        if is_dir && is_open {
            collect_file_tree_rows(app, thread_id, &entry.path, depth + 1, out, t, cx);
        }
    }
}

// ---------------------------------------------------------------------------
// Diff Surface (collapsible file rows + inline unified diff matching SurfaceDrawer.tsx)
// ---------------------------------------------------------------------------

fn render_diff_surface(
    app: &TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let tid = thread.id.clone();
    let files = app
        .drawer_state
        .diff_files
        .get(&tid)
        .cloned()
        .unwrap_or_default();
    let loading = app.drawer_state.diff_loading.contains(&tid);
    let total_added: i64 = files.iter().map(|f| f.added).sum();
    let total_removed: i64 = files.iter().map(|f| f.removed).sum();
    let expanded_set = app.drawer_state.diff_expanded.get(&tid);

    let tid_refresh = tid.clone();

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        // 36px subheader
        .child(
            div()
                .h(px(36.0))
                .flex_none()
                .px(px(12.0))
                .border_b_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().font_weight(FontWeight::MEDIUM).text_color(t.text).child("變更"))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(t.text_muted)
                                .child(SharedString::from(format!("{} 個檔案", files.len()))),
                        )
                        .when(total_added > 0 || total_removed > 0, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .text_size(px(11.0))
                                    .child(
                                        div()
                                            .text_color(t.success)
                                            .child(SharedString::from(format!(
                                                "+{}",
                                                format_compact_count(total_added)
                                            ))),
                                    )
                                    .child(
                                        div()
                                            .text_color(t.error)
                                            .child(SharedString::from(format!(
                                                "-{}",
                                                format_compact_count(total_removed)
                                            ))),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .id("diff-refresh")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.drawer_state.diff_expanded.remove(&tid_refresh);
                            this.drawer_state
                                .diff_contents
                                .retain(|(t_id, _), _| t_id != &tid_refresh);
                            this.refresh_drawer_data();
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path("icons/refresh-cw.svg")
                                .size(px(14.0))
                                .text_color(t.text_muted),
                        ),
                ),
        )
        // Diff file list
        .child(
            div()
                .id("drawer-diff-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(if loading && files.is_empty() {
                    div()
                        .py(px(40.0))
                        .flex()
                        .justify_center()
                        .text_size(px(12.5))
                        .text_color(t.text_muted)
                        .child("讀取變更檔案中…")
                        .into_any_element()
                } else if files.is_empty() {
                    div()
                        .py(px(40.0))
                        .flex()
                        .justify_center()
                        .text_size(px(12.5))
                        .text_color(t.text_muted)
                        .child("目前沒有 Git 變更")
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .children(files.into_iter().enumerate().map(|(i, f)| {
                            let is_open = expanded_set.is_some_and(|s| s.contains(&f.path));
                            let (sym, status_color) = match f.status.as_str() {
                                "deleted" => ("−", t.error),
                                "added" | "untracked" => ("+", t.success),
                                _ => ("•", t.accent),
                            };
                            let tid_click = tid.clone();
                            let path_click = f.path.clone();
                            let diff_loading = app
                                .drawer_state
                                .diff_file_loading
                                .contains(&(tid.clone(), f.path.clone()));
                            let diff_text = app
                                .drawer_state
                                .diff_contents
                                .get(&(tid.clone(), f.path.clone()))
                                .cloned();

                            div()
                                .rounded(px(t.radius(12.0)))
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("diff-file-{i}")))
                                        .w_full()
                                        .px(px(10.0))
                                        .py(px(8.0))
                                        .rounded(px(t.radius(12.0)))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .text_size(px(12.5))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(t.hover_overlay()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_diff_file(
                                                tid_click.clone(),
                                                path_click.clone(),
                                                cx,
                                            );
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(
                                                    svg()
                                                        .path(if is_open {
                                                            "icons/chevron-down.svg"
                                                        } else {
                                                            "icons/chevron-right.svg"
                                                        })
                                                        .size(px(14.0))
                                                        .text_color(rgba_alpha(t.text, 0.55)),
                                                )
                                                // .diff-symbol (15x15 bordered box)
                                                .child(
                                                    div()
                                                        .w(px(15.0))
                                                        .h(px(15.0))
                                                        .mr(px(2.0))
                                                        .rounded(px(5.0))
                                                        .border_1()
                                                        .border_color(status_color)
                                                        .text_color(status_color)
                                                        .text_size(px(12.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .flex_none()
                                                        .child(sym),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_color(t.text)
                                                        .child(SharedString::from(f.path.clone())),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .text_size(px(11.5))
                                                .child(
                                                    div()
                                                        .text_color(t.success)
                                                        .child(SharedString::from(format!(
                                                            "+{}",
                                                            f.added
                                                        ))),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(t.error)
                                                        .child(SharedString::from(format!(
                                                            "-{}",
                                                            f.removed
                                                        ))),
                                                ),
                                        ),
                                )
                                .when(is_open, |el| {
                                    el.child(
                                        div()
                                            .id(SharedString::from(format!("diff-body-{i}")))
                                            .mx(px(4.0))
                                            .mb(px(8.0))
                                            .mt(px(4.0))
                                            .py(px(6.0))
                                            .rounded(px(t.radius(16.0)))
                                            .bg(t.code_background)
                                            .overflow_x_scroll()
                                            .font_family(FONT_MONO)
                                            .text_size(px(11.5))
                                            .line_height(px(18.4))
                                            .flex()
                                            .flex_col()
                                            .child(if diff_loading {
                                                div()
                                                    .p(px(16.0))
                                                    .flex()
                                                    .justify_center()
                                                    .text_color(t.text_muted)
                                                    .child("載入差異中…")
                                                    .into_any_element()
                                            } else {
                                                let txt = diff_text
                                                    .filter(|s| !s.is_empty())
                                                    .unwrap_or_else(|| "(無文字差異)".to_string());
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .children(txt.lines().take(500).map(|line| {
                                                        let (bg, color): (Option<gpui::Hsla>, gpui::Rgba) =
                                                            if line.starts_with('+')
                                                                && !line.starts_with("+++")
                                                            {
                                                                (
                                                                    Some(rgba(0x16A34A22).into()),
                                                                    t.text,
                                                                )
                                                            } else if line.starts_with('-')
                                                                && !line.starts_with("---")
                                                            {
                                                                (
                                                                    Some(rgba(0xDC262622).into()),
                                                                    t.text,
                                                                )
                                                            } else if line.starts_with("@@") {
                                                                (
                                                                    Some(rgba_alpha(t.accent, 0.10)),
                                                                    t.accent,
                                                                )
                                                            } else {
                                                                (None, t.code_foreground)
                                                            };
                                                        div()
                                                            .px(px(10.0))
                                                            .whitespace_nowrap()
                                                            .when_some(bg, |s, c| s.bg(c))
                                                            .text_color(color)
                                                            .child(SharedString::from(
                                                                if line.is_empty() {
                                                                    " ".to_string()
                                                                } else {
                                                                    line.to_string()
                                                                },
                                                            ))
                                                    }))
                                                    .into_any_element()
                                            }),
                                    )
                                })
                        }))
                        .into_any_element()
                }),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Tasks Surface (背景作業 matching SurfaceDrawer.tsx + our web bug fix!)
// ---------------------------------------------------------------------------

fn render_tasks_surface(
    app: &TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let events = app
        .events_by_thread
        .get(&thread.id)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let tasks = background_tasks(events);

    div()
        .id("drawer-tasks-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(12.0))
        .child(if tasks.is_empty() {
            div()
                .py(px(28.0))
                .flex()
                .justify_center()
                .text_size(px(13.0))
                .text_color(t.text_muted)
                .child("此對話沒有背景作業")
                .into_any_element()
        } else {
            div()
                .rounded(px(t.radius(22.0)))
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .children(tasks.into_iter().enumerate().map(|(i, task)| {
                    let open = app.drawer_state.expanded_tasks.contains(&task.id);
                    let toggle_id = task.id.clone();
                    let failed = task.raw_status == "failed";
                    let stopped = matches!(
                        task.raw_status.as_str(),
                        "cancelled" | "canceled" | "stopped"
                    );
                    let (bg, fg, icon) = if task.active {
                        (
                            t.accent_surface.into(),
                            t.accent_surface_foreground,
                            "icons/clock-3.svg",
                        )
                    } else if failed {
                        (rgba_alpha(t.error, 0.14), t.error, "icons/circle-alert.svg")
                    } else if stopped {
                        (
                            rgba_alpha(t.text, 0.07),
                            t.text_muted,
                            "icons/circle-stop.svg",
                        )
                    } else {
                        (
                            rgba_alpha(t.success, 0.14),
                            t.success,
                            "icons/circle-check.svg",
                        )
                    };

                    div()
                        .bg(t.muted)
                        .rounded(px(6.0))
                        .px(px(14.0))
                        .py(px(12.0))
                        .text_size(px(13.0))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id(SharedString::from(format!("dtask-{i}")))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.drawer_state.expanded_tasks.remove(&toggle_id) {
                                        this.drawer_state
                                            .expanded_tasks
                                            .insert(toggle_id.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .h(px(22.0))
                                        .pl(px(6.0))
                                        .pr(px(8.0))
                                        .rounded(px(999.0))
                                        .bg(bg)
                                        .text_color(fg)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .flex_none()
                                        .child(svg().path(icon).size(px(12.0)).text_color(fg))
                                        .child(task.status),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.text)
                                        .child(SharedString::from(task.label)),
                                ),
                        )
                        .when(open, |el| {
                            el.child(
                                div()
                                    .mt(px(8.0))
                                    .p(px(12.0))
                                    .rounded(px(t.radius(16.0)))
                                    .bg(t.code_background)
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.5))
                                    .line_height(px(17.8))
                                    .text_color(t.code_foreground)
                                    .child(SharedString::from(if task.output.is_empty() {
                                        "尚無輸出".to_string()
                                    } else {
                                        task.output
                                    })),
                            )
                        })
                }))
                .into_any_element()
        })
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Subagents List + Live View (matching SurfaceDrawer.tsx Subagents & Live)
// ---------------------------------------------------------------------------

fn subagent_snippet(
    child: &Thread,
    parent_events: &[ThreadEvent],
    child_events: &[ThreadEvent],
) -> (String, Option<u64>) {
    let mut duration_ms = None;
    let mut from_parent = String::new();
    for ev in parent_events.iter().rev() {
        if ev.kind == "subagent_completed"
            && ev.payload.get("childThreadId").and_then(|v| v.as_str()) == Some(child.id.as_str())
        {
            duration_ms = ev.payload.get("durationMs").and_then(|v| v.as_u64());
            if let Some(s) = ev.payload.get("summary").and_then(|v| v.as_str()) {
                from_parent = s.to_string();
            }
            break;
        }
    }
    let mut from_child = String::new();
    for ev in child_events.iter().rev() {
        if ev.kind == "assistant_message" || ev.kind == "assistant_delta" {
            let txt = crate::timeline::event_text(ev);
            if !txt.trim().is_empty() {
                from_child = txt;
                break;
            }
        }
    }
    let raw = if child.status == ThreadStatus::Running {
        "執行中…".to_string()
    } else if !from_parent.is_empty() {
        clean_single_line(&from_parent)
    } else {
        clean_single_line(&from_child)
    };
    let text = if raw.is_empty() {
        match child.status {
            ThreadStatus::NeedsApproval => "等待核准",
            ThreadStatus::Error => "執行失敗",
            ThreadStatus::Stopped => "已停止",
            ThreadStatus::Running | ThreadStatus::WaitingSubagent => "執行中…",
            ThreadStatus::Idle => "已完成",
        }
        .to_string()
    } else {
        raw
    };
    (text, duration_ms)
}

fn short_model_name(model: &str) -> &str {
    for prefix in ["gemini-4-", "gemini-", "claude-"] {
        if model.len() >= prefix.len() && model[..prefix.len()].eq_ignore_ascii_case(prefix) {
            return &model[prefix.len()..];
        }
    }
    model
}

fn render_subagents_list(
    app: &TavcodeApp,
    parent: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let dark = app.dark_mode;
    let children: Vec<Thread> = app
        .threads
        .iter()
        .filter(|x| x.parent_thread_id.as_deref() == Some(parent.id.as_str()))
        .cloned()
        .collect();
    let parent_events = app
        .events_by_thread
        .get(&parent.id)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);

    let running = children
        .iter()
        .filter(|c| matches!(c.status, ThreadStatus::Running | ThreadStatus::WaitingSubagent))
        .count();
    let waiting_approval = children
        .iter()
        .filter(|c| c.status == ThreadStatus::NeedsApproval)
        .count();
    let idle = children
        .iter()
        .filter(|c| c.status == ThreadStatus::Idle)
        .count();
    let failed = children
        .iter()
        .filter(|c| matches!(c.status, ThreadStatus::Error | ThreadStatus::Stopped))
        .count();

    let mut footer_parts = Vec::new();
    if running > 0 {
        footer_parts.push(format!("{running} 執行中"));
    }
    if waiting_approval > 0 {
        footer_parts.push(format!("{waiting_approval} 待核准"));
    }
    if idle > 0 {
        footer_parts.push(format!("{idle} 已完成"));
    }
    if failed > 0 {
        footer_parts.push(format!("{failed} 已停止/失敗"));
    }
    footer_parts.push(format!("共 {} 個子代理", children.len()));

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            div()
                .id("drawer-subagents-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(10.0))
                .py(px(8.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(if children.is_empty() {
                    div()
                        .py(px(28.0))
                        .flex()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(t.text_muted)
                        .child("尚無子代理")
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .children(children.into_iter().enumerate().map(|(i, child)| {
                            let child_events = app
                                .events_by_thread
                                .get(&child.id)
                                .map(|v| v.as_slice())
                                .unwrap_or(&[]);
                            let (snippet, duration_ms) =
                                subagent_snippet(&child, parent_events, child_events);
                            let short_model = short_model_name(&child.model).to_string();
                            let rel_time = format_relative_time_compact(&child.last_message_at);
                            let dot_color = match child.status {
                                ThreadStatus::Running | ThreadStatus::WaitingSubagent => t.accent,
                                ThreadStatus::NeedsApproval => t.warning,
                                ThreadStatus::Error => t.error,
                                ThreadStatus::Stopped => t.text_muted,
                                ThreadStatus::Idle => t.success,
                            };
                            let cid = child.id.clone();

                            div()
                                .id(SharedString::from(format!("drw-sub-{i}")))
                                .w_full()
                                .min_h(px(54.0))
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(t.radius(16.0)))
                                .flex()
                                .items_center()
                                .gap(px(12.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_subagent_tab(cid.clone(), cx);
                                }))
                                // Provider icon + status dot
                                .child(
                                    div()
                                        .w(px(26.0))
                                        .relative()
                                        .flex()
                                        .items_center()
                                        .flex_none()
                                        .child(
                                            svg()
                                                .path(driver_icon_path(child.provider_driver))
                                                .size(px(16.0))
                                                .text_color(driver_icon_color(
                                                    child.provider_driver,
                                                    dark,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(-3.0))
                                                .left(px(12.0))
                                                .w(px(9.0))
                                                .h(px(9.0))
                                                .rounded(px(999.0))
                                                .bg(dot_color)
                                                .border_2()
                                                .border_color(t.canvas),
                                        ),
                                )
                                // Title + model/snippet
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_size(px(13.5))
                                                .text_color(t.text)
                                                .truncate()
                                                .child(SharedString::from(child.title)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(t.text_muted)
                                                .truncate()
                                                .child(SharedString::from(format!(
                                                    "{short_model} · {snippet}"
                                                ))),
                                        ),
                                )
                                // Right metadata: duration + relative time
                                .child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .flex_col()
                                        .items_end()
                                        .justify_center()
                                        .gap(px(2.0))
                                        .text_size(px(11.5))
                                        .text_color(t.text_muted)
                                        .child(div().min_h(px(15.0)).child(SharedString::from(
                                            if child.status == ThreadStatus::Running {
                                                "…".to_string()
                                            } else if let Some(ms) = duration_ms {
                                                format_elapsed_ms(ms)
                                            } else {
                                                String::new()
                                            },
                                        )))
                                        .child(SharedString::from(rel_time)),
                                )
                        }))
                        .into_any_element()
                }),
        )
        // Footer summary
        .child(
            div()
                .flex_none()
                .border_t_1()
                .border_color(t.border)
                .px(px(12.0))
                .py(px(7.0))
                .text_size(px(12.0))
                .text_color(t.text_muted)
                .child(SharedString::from(footer_parts.join(" · "))),
        )
        .into_any_element()
}

fn render_thread_state_pill(status: ThreadStatus, t: &ThemeTokens) -> AnyElement {
    let (icon, label, bg, fg): (&'static str, &'static str, gpui::Hsla, gpui::Rgba) = match status {
        ThreadStatus::Running => (
            "icons/clock-3.svg",
            "執行中",
            t.accent_surface.into(),
            t.accent_surface_foreground,
        ),
        ThreadStatus::WaitingSubagent => (
            "icons/clock-3.svg",
            "等待中",
            rgba_alpha(t.text, 0.07),
            t.text_muted,
        ),
        ThreadStatus::NeedsApproval => (
            "icons/shield-question.svg",
            "待核准",
            rgba_alpha(t.warning, 0.14),
            t.warning,
        ),
        ThreadStatus::Error => (
            "icons/circle-alert.svg",
            "錯誤",
            rgba_alpha(t.error, 0.14),
            t.error,
        ),
        ThreadStatus::Stopped => (
            "icons/circle-stop.svg",
            "已停止",
            rgba_alpha(t.text, 0.07),
            t.text_muted,
        ),
        ThreadStatus::Idle => (
            "icons/circle-check.svg",
            "已完成",
            rgba_alpha(t.success, 0.14),
            t.success,
        ),
    };
    div()
        .h(px(22.0))
        .pl(px(6.0))
        .pr(px(8.0))
        .rounded(px(999.0))
        .bg(bg)
        .text_color(fg)
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .gap(px(5.0))
        .flex_none()
        .child(svg().path(icon).size(px(12.0)).text_color(fg))
        .child(label)
        .into_any_element()
}

fn render_subagent_live_view(
    app: &mut TavcodeApp,
    child: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let dark = app.dark_mode;
    let cid_copy = child.id.clone();

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        // .live-title header
        .child(
            div()
                .flex_none()
                .border_b_1()
                .border_color(t.border)
                .px(px(12.0))
                .py(px(7.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(px(12.0))
                .child(
                    div()
                        .id("live-back-subagents")
                        .w(px(26.0))
                        .h(px(26.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_surface_kind(SurfaceTab::Subagents, cx);
                        }))
                        .child(
                            svg()
                                .path("icons/arrow-left.svg")
                                .size(px(15.0))
                                .text_color(t.text_muted),
                        ),
                )
                .child(
                    svg()
                        .path(driver_icon_path(child.provider_driver))
                        .size(px(15.0))
                        .text_color(driver_icon_color(child.provider_driver, dark)),
                )
                .child(
                    div()
                        .id("live-copy-id")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.0))
                        .text_color(t.text)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(cid_copy.clone()));
                            this.toast(format!("已複製對話 ID：{cid_copy}"), false);
                            cx.notify();
                        }))
                        .child(SharedString::from(child.title.clone())),
                )
                .child(render_thread_state_pill(child.status, t)),
        )
        // Compact TimelineView for the subagent thread
        .child(render_compact_timeline(app, child, t, cx))
        // Shared Composer (including mascot) via one clean call site into ui/composer.rs
        .child(crate::ui::composer::render_composer_zone(
            app,
            Some(child),
            t,
            cx,
        ))
        .into_any_element()
}

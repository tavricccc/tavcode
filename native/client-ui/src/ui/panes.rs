//! Side-by-side conversations: which chats are open, their widths and the drag targets.
//! The layout rules mirror `apps/web/src/lib/chatLayout.ts`.

use crate::theme::ThemeTokens;
use crate::ui::parts::{alpha, icon};
use crate::ui::{TavcodeApp, chat};
use gpui::{
    Context, DragMoveEvent, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px,
};

/// `None` is the single unsent new chat.
pub type PaneId = Option<String>;

pub const MIN_PANE_WIDTH: f32 = 420.0;
pub const MAX_PANES: usize = 4;

pub fn capacity(width: f32) -> usize {
    ((width / MIN_PANE_WIDTH) as usize).clamp(1, MAX_PANES)
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaneLayout {
    pub panes: Vec<PaneId>,
    /// Share of the workspace each pane takes; always sums to the number of panes.
    pub shares: Vec<f32>,
}

impl Default for PaneLayout {
    fn default() -> Self {
        Self { panes: vec![None], shares: vec![1.0] }
    }
}

impl PaneLayout {
    fn equalise(&mut self) {
        self.shares = vec![1.0; self.panes.len()];
    }

    pub fn index(&self, id: &PaneId) -> Option<usize> {
        self.panes.iter().position(|p| p == id)
    }

    /// Shows `id` in the pane that has focus, unless it is already open somewhere.
    pub fn select(&mut self, focused: &PaneId, id: &PaneId) {
        if self.index(id).is_none() {
            let at = self.index(focused).unwrap_or(0);
            self.panes[at] = id.clone();
        }
    }

    /// Opens or moves `id` next to `target`. `false` when there is no room for another pane.
    pub fn insert(&mut self, id: &PaneId, target: &PaneId, after: bool, limit: usize) -> bool {
        let known = self.index(id).is_some();
        if self.index(target).is_none() || (!known && self.panes.len() >= limit) {
            return false;
        }
        if target != id {
            self.panes.retain(|p| p != id);
            let at = self.index(target).unwrap_or(0) + after as usize;
            self.panes.insert(at, id.clone());
            self.equalise();
        }
        true
    }

    /// Drops panes and returns the one that should have focus.
    pub fn retain(&mut self, focused: &PaneId, keep: impl Fn(&PaneId) -> bool) -> PaneId {
        let was = self.index(focused).unwrap_or(0);
        let before = self.panes.len();
        self.panes.retain(|p| keep(p));
        if self.panes.is_empty() {
            self.panes.push(None);
        }
        if self.panes.len() != before {
            self.equalise();
        }
        match self.index(focused) {
            Some(_) => focused.clone(),
            None => self.panes[was.min(self.panes.len() - 1)].clone(),
        }
    }

    /// Moves the divider after `index` so the pane on its left ends at `x` within the visible slice.
    pub fn resize_visible(&mut self, first: usize, shown: usize, index: usize, x: f32, width: f32) {
        if shown < 2 || index < first || index + 1 >= first + shown || index + 1 >= self.shares.len() || width <= 0.0 {
            return;
        }
        let visible_total: f32 = self.shares[first..first + shown].iter().sum();
        if visible_total <= 0.0 {
            return;
        }
        let unit = width / visible_total;
        let min = MIN_PANE_WIDTH / unit;
        let start: f32 = self.shares[first..index].iter().sum();
        let pair = self.shares[index] + self.shares[index + 1];
        if pair >= min * 2.0 {
            self.shares[index] = (x / unit - start).clamp(min, pair - min);
            self.shares[index + 1] = pair - self.shares[index];
        }
    }

    /// Moves the divider after `index` so the pane on its left ends at `x`.
    pub fn resize(&mut self, index: usize, x: f32, width: f32) {
        let len = self.panes.len();
        self.resize_visible(0, len, index, x, width);
    }
}

/// First pane to show when the window only fits `capacity` of them.
pub fn first_visible(active: usize, count: usize, capacity: usize, start: usize) -> usize {
    (active + 1)
        .saturating_sub(capacity)
        .max(start.min(active).min(count.saturating_sub(capacity)))
}

/// A conversation dragged from the sidebar.
#[derive(Clone)]
pub struct ThreadDrag {
    pub id: String,
    pub title: SharedString,
    pub theme: ThemeTokens,
}

impl Render for ThreadDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        div()
            .max_w(px(240.0))
            .px(px(14.0))
            .py(px(8.0))
            .rounded(px(t.radius(18.0)))
            .bg(t.accent_surface)
            .text_color(t.accent_surface_foreground)
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .truncate()
            .child(self.title.clone())
    }
}

impl TavcodeApp {
    pub fn workspace_width(&self, window: &Window) -> f32 {
        let spec = self.responsive_spec(window);
        let mut width = crate::ui::responsive::effective_viewport_width(
            f32::from(window.viewport_size().width),
            self.dev_viewport,
        );
        if self.sidebar_open && !spec.sidebar_overlay {
            width -= self.sidebar_width_in(window);
        }
        if self.drawer_open && !spec.drawer_overlay {
            width -= self.drawer_width_in(window);
        }
        width.max(320.0)
    }

    pub fn open_beside(&mut self, id: PaneId, window: &Window, cx: &mut Context<Self>) {
        let target = self.active_thread_id.clone();
        self.drop_into_pane(id, target, true, window, cx);
    }

    pub fn drop_into_pane(&mut self, id: PaneId, target: PaneId, after: bool, window: &Window, cx: &mut Context<Self>) {
        let spec = self.responsive_spec(window);
        let limit = capacity(self.workspace_width(window)).min(spec.max_panes);
        if self.layout.insert(&id, &target, after, limit) {
            self.focus_pane(id, cx);
        } else {
            self.toast("視窗寬度不足，無法再分割", true);
        }
        cx.notify();
    }

    pub fn close_pane(&mut self, id: &PaneId, cx: &mut Context<Self>) {
        let focus = self.active_thread_id.clone();
        let next = self.layout.retain(&focus, |p| p != id);
        self.focus_pane(next, cx);
    }

    pub fn focus_neighbour(&mut self, forward: bool, cx: &mut Context<Self>) {
        let at = self.layout.index(&self.active_thread_id).unwrap_or(0);
        let next = if forward { at + 1 } else { at.wrapping_sub(1) };
        if let Some(id) = self.layout.panes.get(next).cloned() {
            self.focus_pane(id, cx);
        }
    }
}

pub fn render_workspace(app: &mut TavcodeApp, window: &mut Window, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
    let t = app.theme.clone();
    let spec = app.responsive_spec(window);
    let width = app.workspace_width(window);
    let count = app.layout.panes.len();
    let active = app.layout.index(&app.active_thread_id).unwrap_or(0);
    let shown = capacity(width).min(spec.max_panes).min(count).max(1);
    app.first_pane = first_visible(active, count, shown, app.first_pane);
    let first = app.first_pane;
    let visible = app.layout.panes[first..first + shown].to_vec();
    let total: f32 = app.layout.shares[first..first + shown].iter().sum();

    let mut row = div().id("workspace").flex_1().min_w_0().h_full().flex().flex_row();
    for (i, id) in visible.iter().enumerate() {
        let ix = first + i;
        let pane_width = width * app.layout.shares[ix] / total;
        let info = chat::PaneInfo {
            id: id.clone(),
            width: pane_width,
            focused: ix == active,
            last: i + 1 == shown,
            split: count > 1,
            hidden: count - shown,
        };
        let (focus_id, drop_id, move_id) = (id.clone(), id.clone(), id.clone());
        let over = app.pane_drop.clone().filter(|(p, _)| p == id).map(|(_, after)| after);
        let t2 = t.clone();
        row = row.child(
            div()
                .id(("pane", ix))
                .relative()
                .w(px(pane_width))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
                    if this.active_thread_id != focus_id {
                        this.focus_pane(focus_id.clone(), cx);
                    }
                }))
                .on_drag_move(cx.listener(move |this, ev: &DragMoveEvent<ThreadDrag>, _, cx| {
                    let inside = ev.bounds.contains(&ev.event.position);
                    let next = inside.then(|| (move_id.clone(), ev.event.position.x > ev.bounds.center().x));
                    let mine = this.pane_drop.as_ref().is_some_and(|(p, _)| *p == move_id);
                    if (inside || mine) && this.pane_drop != next {
                        this.pane_drop = next;
                        cx.notify();
                    }
                }))
                .on_drop(cx.listener(move |this, drag: &ThreadDrag, window, cx| {
                    let after = this.pane_drop.take().is_none_or(|(_, after)| after);
                    this.drop_into_pane(Some(drag.id.clone()), drop_id.clone(), after, window, cx);
                }))
                .child(chat::render_chat_pane(app, info, window, cx))
                .when_some(over.filter(|_| cx.has_active_drag()), |el, after| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(7.0))
                            .bottom(px(7.0))
                            .w(px(pane_width / 2.0 - 10.0))
                            .map(|s| if after { s.right(px(7.0)) } else { s.left(px(7.0)) })
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(20.0))
                            .border_2()
                            .border_color(t2.accent)
                            .bg(alpha(t2.accent, 0.1))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .px(px(16.0))
                                    .py(px(10.0))
                                    .rounded(px(24.0))
                                    .bg(t2.accent_surface)
                                    .text_color(t2.accent_surface_foreground)
                                    .child(icon("columns-2", 16.0, t2.accent_surface_foreground))
                                    .child(if after { "放在右側" } else { "放在左側" }),
                            ),
                    )
                })
                .when(i + 1 < shown, |el| {
                    let active = app.resizing_pane == Some(ix);
                    el.child(
                        div()
                            .id(("pane-divider", ix))
                            .group("divider")
                            .occlude()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right(px(-5.0))
                            .w(px(11.0))
                            .flex()
                            .justify_center()
                            .items_center()
                            .cursor_col_resize()
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                if ev.click_count == 2 {
                                    this.layout.equalise();
                                } else {
                                    this.resizing_pane = Some(ix);
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .absolute()
                                    .h_full()
                                    .w(px(1.0))
                                    .bg(if active { t.accent } else { t.border })
                                    .group_hover("divider", |s| s.bg(t.accent)),
                            )
                            .child(
                                div()
                                    .w(px(3.0))
                                    .h(px(32.0))
                                    .rounded(px(6.0))
                                    .bg(if active { t.accent.into() } else { alpha(t.text, 0.25) })
                                    .group_hover("divider", |s| s.bg(t.accent)),
                            ),
                    )
                }),
        );
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> PaneId {
        Some(s.to_string())
    }

    #[test]
    fn opens_moves_and_closes_panes() {
        let mut l = PaneLayout::default();
        l.select(&None, &id("a"));
        assert_eq!(l.panes, [id("a")]);
        assert!(l.insert(&id("b"), &id("a"), true, 3));
        assert!(l.insert(&id("c"), &id("a"), false, 3));
        assert_eq!(l.panes, [id("c"), id("a"), id("b")]);
        assert!(!l.insert(&id("d"), &id("a"), true, 3), "no room");
        assert!(l.insert(&id("c"), &id("b"), true, 3), "moving needs no room");
        assert_eq!(l.panes, [id("a"), id("b"), id("c")]);
        assert_eq!(l.retain(&id("c"), |p| *p != id("c")), id("b"));
        assert_eq!(l.retain(&id("b"), |_| false), None);
        assert_eq!(l.panes, [None]);
    }

    #[test]
    fn resizing_keeps_both_neighbours_usable() {
        let mut l = PaneLayout { panes: vec![id("a"), id("b")], shares: vec![1.0, 1.0] };
        l.resize(0, 700.0, 1200.0);
        assert!((l.shares[0] * 600.0 - 700.0).abs() < 0.01);
        l.resize(0, 100.0, 1200.0);
        assert!((l.shares[0] * 600.0 - MIN_PANE_WIDTH).abs() < 0.01);
        assert!((l.shares.iter().sum::<f32>() - 2.0).abs() < 0.001);
    }

    #[test]
    fn narrow_window_follows_the_focused_pane() {
        assert_eq!(first_visible(3, 4, 2, 0), 2);
        assert_eq!(first_visible(1, 4, 2, 0), 0);
        assert_eq!(first_visible(0, 4, 2, 2), 0);
    }

    #[test]
    fn resizing_visible_slice_keeps_shares_balanced() {
        let mut l = PaneLayout {
            panes: vec![id("a"), id("b"), id("c")],
            shares: vec![1.0, 1.0, 1.0],
        };
        l.resize_visible(1, 2, 1, 700.0, 1200.0);
        assert!((l.shares[0] - 1.0).abs() < 0.001);
        assert!((l.shares[1] + l.shares[2] - 2.0).abs() < 0.001);
        assert!((l.shares[1] * 600.0 - 700.0).abs() < 0.05);
    }
}

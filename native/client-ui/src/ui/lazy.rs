//! Lists that only build the rows on screen, however long they are.

use crate::ui::bounce::{Scrolled, bouncy};
use crate::ui::scroll::TimelineMotion;
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId, ListAlignment, ListOffset, ListState,
    Pixels, Style, Window, div, list, point, prelude::*, px, relative, size,
};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// Rows of one height, as tall as all of them together. Whatever it is in does the scrolling.
pub fn lazy_rows(count: usize, height: f32, row: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static) -> LazyRows {
    LazyRows { count, height, row: Box::new(row) }
}

type DrawRow = Box<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;

pub struct LazyRows {
    count: usize,
    height: f32,
    row: DrawRow,
}

/// The rows that reach into a part of the list.
fn rows_in(from: f32, to: f32, height: f32, count: usize) -> Range<usize> {
    if to <= from || to <= 0.0 {
        return 0..0;
    }
    let first = (from.max(0.0) / height).floor() as usize;
    let end = (to / height).ceil() as usize;
    first.min(count)..end.min(count)
}

impl Element for LazyRows {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style { flex_shrink: 0.0, ..Style::default() };
        style.size.width = relative(1.0).into();
        style.size.height = px(self.height * self.count as f32).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let seen = window.content_mask().bounds;
        let rows = rows_in((seen.top() - bounds.top()).into(), (seen.bottom() - bounds.top()).into(), self.height, self.count);
        let room = size(bounds.size.width, px(self.height)).map(Into::into);
        rows.map(|at| {
            let mut row = (self.row)(at, window, cx);
            row.layout_as_root(room, window, cx);
            row.prepaint_at(bounds.origin + point(px(0.0), px(self.height * at as f32)), window, cx);
            row
        })
        .collect()
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        rows: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for row in rows {
            row.paint(window, cx);
        }
    }
}

/// A list that scrolls by itself and whose rows can have any height.
#[derive(Clone)]
pub struct RowList {
    pub state: ListState,
    motion: Rc<RefCell<TimelineMotion>>,
}

impl RowList {
    /// `height` is what a row that was not drawn yet is likely to have.
    pub fn new(count: usize, height: f32) -> Self {
        let mut motion = TimelineMotion::default();
        // It starts at the top, where a conversation would start at its end.
        motion.manual();
        Self {
            state: ListState::new(count, ListAlignment::Top, px(360.0)).with_uniform_item_height(px(height)),
            motion: Rc::new(RefCell::new(motion)),
        }
    }

    /// Goes to a row, with a few of those before it.
    pub fn go_to(&self, row: usize) {
        self.motion.borrow_mut().manual();
        self.state.scroll_to(ListOffset { item_ix: row.saturating_sub(4), offset_in_item: px(0.0) });
    }

    /// `width` is that of the widest row when rows may reach over the side.
    pub fn draw(
        &self,
        id: &'static str,
        width: Option<f32>,
        padding: Range<f32>,
        row: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> AnyElement {
        let rows = list(self.state.clone(), row).flex_1().min_h_0().w_full().pt(px(padding.start)).pb(px(padding.end));
        let rows = bouncy((id, 0usize), Scrolled::List(self.state.clone(), self.motion.clone()), rows);
        let area = div().id(id).flex_1().min_h_0().w_full();
        match width {
            Some(width) => area
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .flex()
                .child(div().flex_none().h_full().w(px(width)).min_w_full().flex().flex_col().child(rows)),
            None => area.flex().flex_col().child(rows),
        }
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn only_rows_in_sight_are_built() {
        assert_eq!(rows_in(0.0, 100.0, 20.0, 1000), 0..5);
        assert_eq!(rows_in(50.0, 101.0, 20.0, 1000), 2..6);
        assert_eq!(rows_in(-500.0, 30.0, 20.0, 1000), 0..2);
        assert_eq!(rows_in(-500.0, -10.0, 20.0, 1000), 0..0);
        assert_eq!(rows_in(900.0, 1000.0, 20.0, 10), 10..10);
    }

    #[gpui::test]
    fn a_long_list_in_a_scrolling_area_builds_a_few_rows(cx: &mut gpui::TestAppContext) {
        struct Page(gpui::ScrollHandle, Rc<Cell<(usize, usize)>>);
        impl gpui::Render for Page {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let built = self.1.clone();
                built.set((usize::MAX, 0));
                div().id("page").track_scroll(&self.0).size_full().overflow_y_scroll().child(lazy_rows(10_000, 20.0, move |at, _, _| {
                    let (first, last) = built.get();
                    built.set((first.min(at), last.max(at)));
                    div().size_full().into_any_element()
                }))
            }
        }
        let scroll = gpui::ScrollHandle::new();
        let built = Rc::new(Cell::new((0, 0)));
        let page = Page(scroll.clone(), built.clone());
        let (page, cx) = cx.add_window_view(|_, _| page);
        cx.simulate_resize(size(px(300.0), px(200.0)));
        cx.run_until_parked();
        assert_eq!(built.get(), (0, 9));
        assert_eq!(scroll.max_offset().y, px(10_000.0 * 20.0 - 200.0));
        scroll.set_offset(point(px(0.0), px(-100_000.0)));
        page.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(built.get(), (5000, 5009));
    }

    #[gpui::test]
    fn a_list_goes_to_a_row_it_has_not_drawn(cx: &mut gpui::TestAppContext) {
        struct Page(RowList);
        impl gpui::Render for Page {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                div().size_full().flex().flex_col().child(self.0.draw("rows", Some(900.0), 0.0..0.0, |_, _, _| div().h(px(20.0)).into_any_element()))
            }
        }
        let rows = RowList::new(10_000, 20.0);
        let (page, cx) = cx.add_window_view(|_, _| Page(rows.clone()));
        cx.simulate_resize(size(px(300.0), px(200.0)));
        cx.run_until_parked();
        assert_eq!(rows.state.logical_scroll_top().item_ix, 0);
        rows.go_to(7000);
        page.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(rows.state.logical_scroll_top().item_ix, 6996);
        assert!(rows.state.bounds_for_item(7000).is_some());
    }
}

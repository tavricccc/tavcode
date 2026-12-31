//! Selecting message text by touch: hold a word, move without lifting to take more, then adjust
//! either end by its handle.

use super::TavcodeApp;
use super::messages::{SelectionEndpoint, TextSelectionState};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, Hsla, LongPressEvent, Pixels, Point, TouchDragEvent,
    TouchPhase, Window, canvas, fill, point, px, size,
};
use std::cell::RefCell;
use std::rc::Rc;

const KNOB: f32 = 12.0;
/// How far from a handle a finger may land and still take it.
const REACH: f32 = 26.0;

#[derive(Default)]
pub(super) struct TouchSelection {
    /// The selection came from a finger, so its ends get handles.
    active: bool,
    /// The held word, until the finger lifts.
    word: Option<(SelectionEndpoint, SelectionEndpoint)>,
    /// From the finger to the line it moves, while a handle is dragged.
    grab: Option<Point<Pixels>>,
}

impl TouchSelection {
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn is_moving(&self) -> bool {
        self.word.is_some() || self.grab.is_some()
    }
}

impl TextSelectionState {
    pub(super) fn select_word_by_touch(&mut self, scope: String, word: (SelectionEndpoint, SelectionEndpoint)) {
        self.clear();
        self.scope = Some(scope);
        (self.anchor, self.focus) = word;
        self.touch = TouchSelection { active: true, word: Some(word), grab: None };
        self.refresh_selected_text();
    }

    /// The same for a word that was tapped twice: no finger holds it any more.
    pub(super) fn select_tapped_word(&mut self, scope: String, word: (SelectionEndpoint, SelectionEndpoint)) {
        self.select_word_by_touch(scope, word);
        self.lift_finger();
    }

    /// The part of the window around the ends of the selection that are in view.
    pub(super) fn selected_area(&self) -> Option<Bounds<Pixels>> {
        let (start, end) = self.normalized()?;
        let (first, last) = (self.caret_at(start), self.caret_at(end));
        let (first, last) = (first.or(last)?, last.or(first)?);
        let mut area = first.union(&last);
        if first.top() != last.top() {
            // More than one line, which reach from side to side.
            let nodes = &self.scopes.get(self.scope.as_deref()?)?.painted_nodes;
            for node in nodes.iter().filter(|node| node.order == start.order || node.order == end.order) {
                let (left, right) = (area.left().min(node.bounds.left()), area.right().max(node.bounds.right()));
                area = Bounds::new(point(left, area.top()), size(right - left, area.size.height));
            }
        }
        Some(area)
    }

    /// The place in the text nearest to a finger, which may well be between two paragraphs.
    fn endpoint_at(&self, at: Point<Pixels>) -> Option<SelectionEndpoint> {
        let nodes = &self.scopes.get(self.scope.as_deref()?)?.painted_nodes;
        let gap = |b: &Bounds<Pixels>| {
            let y = f32::from((b.top() - at.y).max(at.y - b.bottom()).max(px(0.0)));
            let x = f32::from((b.left() - at.x).max(at.x - b.right()).max(px(0.0)));
            y * 1000.0 + x
        };
        let node = nodes.iter().min_by(|a, b| gap(&a.bounds).total_cmp(&gap(&b.bounds)))?;
        let at = point(at.x, at.y.max(node.bounds.top()).min(node.bounds.bottom() - px(1.0)));
        let (Ok(byte_idx) | Err(byte_idx)) = node.layout.index_for_position(at);
        Some(SelectionEndpoint { order: node.order, byte_idx: byte_idx.min(node.text_len) })
    }

    /// The left edge and the height of the line where one end of the selection is, if in view.
    fn caret_at(&self, end: SelectionEndpoint) -> Option<Bounds<Pixels>> {
        let nodes = &self.scopes.get(self.scope.as_deref()?)?.painted_nodes;
        let node = nodes.iter().find(|node| node.order == end.order)?;
        let at = node.layout.position_for_index(end.byte_idx)?;
        let line = Bounds::new(at, size(px(2.0), node.layout.line_height()));
        node.clip.contains(&line.center()).then_some(line)
    }

    /// The word stays selected whichever way the finger goes.
    fn extend_from_word(&mut self, to: SelectionEndpoint) {
        let Some((start, end)) = self.touch.word else { return };
        (self.anchor, self.focus) = if to < start { (end, to) } else { (start, to.max(end)) };
    }

    fn take_handle(&mut self, at: Point<Pixels>) -> bool {
        let Some((start, end)) = self.normalized() else { return false };
        let nearest = [(start, end), (end, start)].into_iter().filter_map(|(moved, kept)| {
            let line = self.caret_at(moved)?;
            // The start's knob is above its line, and the end's below.
            let knob = if moved == start { line.top() } else { line.bottom() };
            let away = f32::from(at.x - line.left()).hypot(f32::from(at.y - knob));
            (away <= REACH).then(|| (away, moved, kept, line.center() - at))
        });
        let Some((_, moved, kept, grab)) = nearest.min_by(|a, b| a.0.total_cmp(&b.0)) else { return false };
        (self.anchor, self.focus, self.touch.grab) = (kept, moved, Some(grab));
        true
    }

    fn drag_handle(&mut self, at: Point<Pixels>) {
        let Some(grab) = self.touch.grab else { return };
        // Never let the two ends meet: an empty selection would lose its handles.
        if let Some(to) = self.endpoint_at(at + grab).filter(|to| *to != self.anchor) {
            self.focus = to;
        }
    }

    fn lift_finger(&mut self) {
        self.touch.word = None;
        self.touch.grab = None;
        self.refresh_selected_text();
    }

    /// Keeps the menu beside the selected text while the page scrolls. Tells whether it moved.
    fn place_menu(&mut self) -> bool {
        if !self.touch.active {
            return false;
        }
        let at = (!self.touch.is_moving())
            .then(|| self.normalized())
            .flatten()
            .and_then(|(start, end)| self.caret_at(start).or_else(|| self.caret_at(end)))
            .map(|line| line.origin);
        std::mem::replace(&mut self.quote_at, at) != at
    }
}

/// Draws the handles over the page and follows the finger. Always there, because a drag has to
/// survive the text it began on being scrolled away.
pub(super) fn render_handles(app: &TavcodeApp, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let selection = app.timeline_state.selection.clone();
    let color: Hsla = app.theme.accent.into();
    let view = cx.entity().downgrade();
    let changed: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
        let _ = view.update(cx, |_, cx| cx.notify());
    });
    canvas(|_, _, _| (), move |_, _, window, _| {
        paint_handles(&selection.borrow(), color, window);
        if selection.borrow_mut().place_menu() {
            let changed = changed.clone();
            window.on_next_frame(move |_, cx| changed(cx));
        }
        listen(selection, changed, window);
    })
    .absolute()
    .size_full()
    .into_any_element()
}

fn paint_handles(selection: &TextSelectionState, color: Hsla, window: &mut Window) {
    if !selection.touch.active {
        return;
    }
    let Some((start, end)) = selection.normalized() else { return };
    for (at, above) in [(start, true), (end, false)] {
        let Some(line) = selection.caret_at(at) else { continue };
        let knob = px(KNOB);
        let y = if above { line.top() - knob } else { line.bottom() };
        window.paint_quad(fill(line, color));
        let knob = Bounds::new(point(line.center().x - knob * 0.5, y), size(knob, knob));
        window.paint_quad(fill(knob, color).corner_radii(px(KNOB * 0.5)));
    }
}

fn listen(selection: Rc<RefCell<TextSelectionState>>, changed: Rc<dyn Fn(&mut App)>, window: &mut Window) {
    let (held, notify) = (selection.clone(), changed.clone());
    window.on_mouse_event(move |event: &LongPressEvent, phase, _, cx| {
        let mut selection = held.borrow_mut();
        if phase != DispatchPhase::Capture || selection.touch.word.is_none() {
            return;
        }
        match event.phase {
            TouchPhase::Started => return,
            TouchPhase::Moved => {
                if let Some(to) = selection.endpoint_at(event.position) {
                    selection.extend_from_word(to);
                }
            }
            _ => selection.lift_finger(),
        }
        cx.stop_propagation();
        drop(selection);
        notify(cx);
    });
    window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let mut state = selection.borrow_mut();
        match event.phase {
            TouchPhase::Started => {
                if !state.touch.active || !state.take_handle(event.start_position) {
                    return;
                }
                window.prevent_default();
            }
            _ if state.touch.grab.is_none() => return,
            TouchPhase::Moved => state.drag_handle(event.position),
            _ => state.lift_finger(),
        }
        cx.stop_propagation();
        drop(state);
        changed(cx);
    });
}

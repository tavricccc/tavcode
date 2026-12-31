//! The knobs a finger drags to change which text is selected.

use gpui::{Bounds, Hsla, Pixels, Point, Window, fill, point, px, size};

pub(crate) const KNOB: f32 = 12.0;
/// How far from a knob a finger may land and still take it.
const REACH: f32 = 26.0;

/// How far a finger is from the knob of `line`, or `None` when it is out of reach.
/// The start's knob is above its line, and the end's below.
pub(crate) fn reach(line: &Bounds<Pixels>, is_start: bool, at: Point<Pixels>) -> Option<f32> {
    let knob = if is_start { line.top() } else { line.bottom() };
    let away = f32::from(at.x - line.left()).hypot(f32::from(at.y - knob));
    (away <= REACH).then_some(away)
}

pub(crate) fn paint(line: Bounds<Pixels>, is_start: bool, color: Hsla, window: &mut Window) {
    let knob = px(KNOB);
    let y = if is_start { line.top() - knob } else { line.bottom() };
    window.paint_quad(fill(line, color));
    let knob = Bounds::new(point(line.center().x - knob * 0.5, y), size(knob, knob));
    window.paint_quad(fill(knob, color).corner_radii(px(KNOB * 0.5)));
}

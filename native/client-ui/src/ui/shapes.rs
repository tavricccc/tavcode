//! Shapes GPUI has no style for: corners of continuous curvature, and the wavy line between two things.

use gpui::{Bounds, Canvas, Corners, Div, Hsla, PathBuilder, Pixels, Point, Window, canvas, point, prelude::*, px};

/// How much of a corner eases into the straight edges, as in Apple's `.continuous`.
const SMOOTHING: f32 = 0.6;

/// Height of a wavy line, and the length and stroke of its waves.
const WAVE_HEIGHT: f32 = 5.0;
const WAVE_LENGTH: f32 = 20.0;
const WAVE_SWING: f32 = 1.5;
const WAVE_STROKE: f32 = 1.25;

/// Lengths along one edge of a corner: where it starts, its three handles, and the arc in the middle.
struct Corner {
    reach: f32,
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    arc: f32,
}

impl Corner {
    /// `room` is what one corner may take of an edge. With no more than the radius it is a plain arc.
    fn new(radius: f32, room: f32) -> Self {
        let smoothing = (room / radius - 1.0).clamp(0.0, SMOOTHING);
        let reach = (1.0 + smoothing) * radius;
        let sweep = 90.0 * (1.0 - smoothing);
        let arc = (sweep / 2.0).to_radians().sin() * radius * std::f32::consts::SQRT_2;
        let handle = radius * ((90.0 - sweep) / 4.0).to_radians().tan();
        let turn = (45.0 * smoothing).to_radians();
        let c = handle * turn.cos();
        let d = c * turn.tan();
        let b = (reach - arc - c - d) / 3.0;
        Self { reach, a: 2.0 * b, b, c, d, arc }
    }
}

/// Outline of `bounds`, clockwise from the top left.
fn trace(path: &mut PathBuilder, bounds: Bounds<Pixels>, radii: Corners<Pixels>) {
    let room = f32::from(bounds.size.width.min(bounds.size.height)) / 2.0;
    // Each corner with the directions an outline takes into and out of it.
    let corners = [
        (bounds.origin, radii.top_left, (0.0, -1.0), (1.0, 0.0)),
        (bounds.top_right(), radii.top_right, (1.0, 0.0), (0.0, 1.0)),
        (bounds.bottom_right(), radii.bottom_right, (0.0, 1.0), (-1.0, 0.0)),
        (bounds.bottom_left(), radii.bottom_left, (-1.0, 0.0), (0.0, -1.0)),
    ];
    for (i, (tip, radius, into, out)) in corners.into_iter().enumerate() {
        let radius = f32::from(radius).min(room);
        // `along` runs from the start of the corner on its first edge, `down` on its second.
        let corner = if radius > 0.0 { Corner::new(radius, room) } else { Corner { reach: 0.0, a: 0.0, b: 0.0, c: 0.0, d: 0.0, arc: 0.0 } };
        let at = |along: f32, down: f32| -> Point<Pixels> {
            let along = along - corner.reach;
            tip + point(px(into.0 * along + out.0 * down), px(into.1 * along + out.1 * down))
        };
        if i == 0 { path.move_to(at(0.0, 0.0)) } else { path.line_to(at(0.0, 0.0)) }
        if radius <= 0.0 {
            continue;
        }
        let Corner { a, b, c, d, arc, .. } = corner;
        let (x, y) = (a + b + c, d);
        path.cubic_bezier_to(at(x, y), at(a, 0.0), at(a + b, 0.0));
        path.arc_to(point(px(radius), px(radius)), px(0.0), false, true, at(x + arc, y + arc));
        path.cubic_bezier_to(at(x + arc + d, y + arc + a + b + c), at(x + arc + d, y + arc + c), at(x + arc + d, y + arc + b + c));
    }
    path.close();
}

fn surface(radii: Corners<Pixels>, fill: Hsla, border: Option<Hsla>) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            if !in_sight(bounds, window) {
                return;
            }
            let mut path = PathBuilder::fill();
            trace(&mut path, bounds, radii);
            if let Ok(path) = path.build() {
                window.paint_path(path, fill);
            }
            if let Some(border) = border {
                let half = px(0.5);
                let mut path = PathBuilder::stroke(px(1.0));
                trace(&mut path, bounds.inset(half), radii.map(|r| (*r - half).max(px(0.0))));
                if let Ok(path) = path.build() {
                    window.paint_path(path, border);
                }
            }
        },
    )
    .absolute()
}

fn in_sight(bounds: Bounds<Pixels>, window: &Window) -> bool {
    bounds.intersects(&window.content_mask().bounds)
}

/// The surface of a card, panel or icon container. Takes the place of `rounded` and `bg` and has to
/// come before the children. Not for something that scrolls itself: the surface would scroll along.
pub trait Smooth: ParentElement + Styled + Sized {
    fn smooth(self, radius: f32, fill: impl Into<Hsla>) -> Self {
        self.smooth_corners(Corners::all(px(radius)), fill)
    }

    fn smooth_corners(self, radii: Corners<Pixels>, fill: impl Into<Hsla>) -> Self {
        // The style keeps the corners for the shadow.
        round(self, radii).child(surface(radii, fill.into(), None).inset_0())
    }

    /// With a line of one pixel around it.
    fn smooth_bordered(self, radius: f32, fill: impl Into<Hsla>, border: impl Into<Hsla>) -> Self {
        let radii = Corners::all(px(radius));
        // The border of the style only keeps its room.
        round(self, radii)
            .border_1()
            .border_color(gpui::transparent_black())
            .child(surface(radii, fill.into(), Some(border.into())).inset(px(-1.0)))
    }
}

impl<E: ParentElement + Styled> Smooth for E {}

fn round<E: Styled>(el: E, radii: Corners<Pixels>) -> E {
    el.rounded_tl(radii.top_left).rounded_tr(radii.top_right).rounded_bl(radii.bottom_left).rounded_br(radii.bottom_right)
}

/// Corners of row `at` of `count` stacked rows: `outer` around the group, `inner` between two rows.
pub fn group_corners(at: usize, count: usize, outer: f32, inner: f32) -> Corners<Pixels> {
    let (top, bottom) = (px(if at == 0 { outer } else { inner }), px(if at + 1 == count { outer } else { inner }));
    Corners { top_left: top, top_right: top, bottom_right: bottom, bottom_left: bottom }
}

fn wave(color: Hsla, upright: bool) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            if !in_sight(bounds, window) {
                return;
            }
            let (length, middle) = if upright {
                (bounds.size.height, bounds.size.width / 2.0)
            } else {
                (bounds.size.width, bounds.size.height / 2.0)
            };
            let length = f32::from(length);
            let at = |along: f32, off: f32| {
                let off = middle + px(off);
                bounds.origin + if upright { point(off, px(along)) } else { point(px(along), off) }
            };
            // Whole waves, so both ends rest on the middle.
            let half = length / (length / WAVE_LENGTH * 2.0).round().max(1.0);
            let mut path = PathBuilder::stroke(px(WAVE_STROKE));
            path.move_to(at(0.0, 0.0));
            for i in 0..(length / half).round() as usize {
                let from = i as f32 * half;
                let swing = if i % 2 == 0 { -WAVE_SWING } else { WAVE_SWING };
                // A curve reaches half as far as its control point.
                path.curve_to(at(from + half, 0.0), at(from + half / 2.0, swing * 2.0));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
}

/// The wavy line between two things below each other.
pub fn divider(color: impl Into<Hsla>) -> Canvas<()> {
    wave(color.into(), false).w_full().h(px(WAVE_HEIGHT)).flex_none()
}

/// The same between two things side by side.
pub fn upright_divider(color: impl Into<Hsla>) -> Canvas<()> {
    wave(color.into(), true).h_full().w(px(WAVE_HEIGHT)).flex_none()
}

/// Draws the line within an element, `inset` away from its sides, without taking room.
pub trait Divided: ParentElement + Sized {
    fn divided_above(self, inset: f32, color: impl Into<Hsla>) -> Self {
        self.child(divider(color).w_auto().absolute().top_0().left(px(inset)).right(px(inset)))
    }

    fn divided_below(self, inset: f32, color: impl Into<Hsla>) -> Self {
        self.child(divider(color).w_auto().absolute().bottom_0().left(px(inset)).right(px(inset)))
    }
}

impl Divided for Div {}
impl Divided for gpui::Stateful<Div> {}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn a_corner_ends_as_far_along_the_second_edge_as_it_starts_on_the_first() {
        for (radius, room) in [(16.0, 100.0), (24.0, 30.0), (10.0, 10.0)] {
            let Corner { reach, a, b, c, d, arc } = Corner::new(radius, room);
            assert!((a + b + c + arc + d - reach).abs() < 0.01, "{radius} in {room}");
            assert!(reach <= room + 0.01);
        }
        // Without room to ease it is a quarter of a circle.
        let plain = Corner::new(10.0, 10.0);
        assert!((plain.arc - 10.0).abs() < 0.01 && plain.a.abs() < 0.01);
    }

    #[test]
    fn an_outline_stays_within_its_bounds() {
        let bounds = Bounds::new(point(px(10.0), px(20.0)), size(px(200.0), px(60.0)));
        for radii in [Corners::all(px(24.0)), group_corners(0, 2, 16.0, 4.0), Corners::all(px(0.0)), Corners::all(px(99.0))] {
            let mut path = PathBuilder::fill();
            trace(&mut path, bounds, radii);
            assert!(path.build().is_ok());
        }
    }
}

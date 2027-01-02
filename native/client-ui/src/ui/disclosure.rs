//! The body of something that opens and closes. It grows and shrinks in height, and stays on screen until it has closed.

use super::TavcodeApp;
use super::slide::Slide;
use gpui::{AnyElement, App, Window, canvas, div, prelude::*, px};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

struct Entry {
    slide: Slide,
    /// Measured while drawing, because content decides it.
    height: Rc<Cell<f32>>,
}

/// How far everything that can open is open, by name.
#[derive(Default)]
pub struct Disclosures(RefCell<HashMap<String, Entry>>);

impl Disclosures {
    /// Draws it at once as it is when it is seen next, without opening or closing it slowly.
    pub fn forget(&self, id: &str) {
        self.0.borrow_mut().remove(id);
    }

    /// Whether the body is on screen: it is open, or still closing.
    pub fn shown(&self, id: &str, open: bool) -> bool {
        open || self.0.borrow().get(id).is_some_and(|e| e.slide.running() || e.slide.target() > 0.0)
    }
}

/// Draws the body of `id`. What is already open when it is first seen does not move, so this has
/// to be called while it is closed too. `body` is only called when there is something to show.
pub fn disclosure(
    app: &TavcodeApp,
    id: String,
    open: bool,
    cx: &mut gpui::Context<TavcodeApp>,
    body: impl FnOnce(&mut gpui::Context<TavcodeApp>) -> AnyElement,
) -> Option<AnyElement> {
    let how = &app.theme.motion().disclosure;
    let time = Duration::from_millis(how.duration.max(1).into());
    let still = cx.reduce_motion();
    // The borrow has to end before `body`, which may hold more of these.
    let (at, moving, height) = {
        let mut entries = app.timeline_state.disclosures.0.borrow_mut();
        let goal = f32::from(u8::from(open));
        let entry = entries
            .entry(id)
            .or_insert_with(|| Entry { slide: Slide::timed(goal, time, time), height: Rc::default() });
        if still {
            entry.slide.hold(goal);
        }
        let was_moving = entry.slide.running();
        let at = entry.slide.sample(open, Instant::now());
        // One more frame after the last step takes the closed body away.
        (at, was_moving || entry.slide.running(), entry.height.clone())
    };
    if !open && !moving {
        return None;
    }
    let measured = height.clone();
    let measure = canvas(move |bounds, _, _| measured.set(f32::from(bounds.size.height)), |_, _, _, _| ());
    Some(
        div()
            .w_full()
            .relative()
            .overflow_hidden()
            .flex()
            .flex_col()
            .when(moving, |el| {
                let shade = how.from_opacity + (1.0 - how.from_opacity) * (at * 1.3).min(1.0);
                el.h(px(height.get() * at)).opacity(shade).child(next_frame())
            })
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .relative()
                    .when(moving, |el| el.top(px(how.offset * (1.0 - at))))
                    .child(measure.absolute().size_full())
                    .child(body(cx)),
            )
            .into_any_element(),
    )
}

/// Asks for another frame while it is on screen.
fn next_frame() -> impl IntoElement {
    canvas(|_, window: &mut Window, _: &mut App| window.request_animation_frame(), |_, _, _, _| ()).absolute().size_0()
}

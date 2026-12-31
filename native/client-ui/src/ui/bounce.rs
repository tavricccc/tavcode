//! Lets a list follow the finger past its first and last row, and springs it back.
//! GPUI stops at the ends and leaves this to the container.

use gpui::{
    AnyElement, App, ElementId, Entity, Hitbox, HitboxBehavior, ListState, Pixels, ScrollEvent, ScrollHandle, ScrollSource,
    Stateful, TouchPhase, Window, canvas, div, prelude::*, px,
};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// How quickly the spring returns, per second. It settles in about half a second.
const STIFFNESS: f32 = 13.0;
/// Share of the finger's movement the content follows at first; it gets heavier further out.
const FOLLOW: f32 = 0.55;
const MAX_SPEED: f32 = 3000.0;

/// What is scrolled, to know when it is at an end.
#[derive(Clone)]
pub enum Scrolled {
    List(ListState),
    Area(ScrollHandle),
}

impl Scrolled {
    /// Whether it is at the top, and at the bottom.
    fn ends(&self) -> (bool, bool) {
        let (offset, max) = match self {
            Self::List(list) => (list.scroll_px_offset_for_scrollbar().y, list.max_offset_for_scrollbar().y),
            Self::Area(area) => (area.offset().y, area.max_offset().y),
        };
        (offset > px(-0.5), -offset > max - px(0.5))
    }
}

#[derive(Default)]
enum Pull {
    #[default]
    Rest,
    /// How far the finger moved past the end.
    Held(f32),
    Spring { from: f32, speed: f32, start: Instant },
}

#[derive(Default)]
struct Bounce {
    pull: Pull,
    finger_down: bool,
    /// This fling has already hit the end.
    spent: bool,
    last_step: Option<Instant>,
}

impl Bounce {
    fn offset(&self, height: f32, now: Instant) -> f32 {
        match self.pull {
            Pull::Rest => 0.0,
            Pull::Held(raw) => stretch(raw, height),
            Pull::Spring { from, speed, start } => {
                let time = now.duration_since(start).as_secs_f32();
                (from + (speed + STIFFNESS * from) * time) * (-STIFFNESS * time).exp()
            }
        }
    }

    /// Ends a spring that has come to rest; true while one runs.
    fn settle(&mut self, height: f32, now: Instant) -> bool {
        let Pull::Spring { start, .. } = self.pull else { return false };
        let done = now.duration_since(start) > Duration::from_millis(150) && self.offset(height, now).abs() < 0.3;
        if done {
            self.pull = Pull::Rest;
        }
        !done
    }

    /// Takes one step of a pan or fling. True when the content itself must not scroll by it.
    fn step(&mut self, delta: f32, phase: TouchPhase, (top, bottom): (bool, bool), height: f32, now: Instant) -> bool {
        let since = self.last_step.replace(now).map_or(1.0 / 60.0, |last| now.duration_since(last).as_secs_f32());
        if phase == TouchPhase::Started {
            self.finger_down = true;
            self.spent = false;
            if matches!(self.pull, Pull::Spring { .. }) {
                self.pull = Pull::Held(unstretch(self.offset(height, now), height));
            }
        }
        let outward = (top && delta > 0.0) || (bottom && delta < 0.0);
        let mut taken = false;
        if self.finger_down {
            let raw = if let Pull::Held(raw) = self.pull { raw } else { 0.0 };
            if raw != 0.0 {
                let next = raw + delta;
                // Back at the end, the content takes over with the next step.
                self.pull = if next * raw > 0.0 { Pull::Held(next) } else { Pull::Rest };
                taken = true;
            } else if outward {
                self.pull = Pull::Held(delta);
            }
        } else if outward && !self.spent && matches!(self.pull, Pull::Rest) {
            self.spent = true;
            let speed = (delta / since.max(1.0 / 240.0)).clamp(-MAX_SPEED, MAX_SPEED);
            self.pull = Pull::Spring { from: 0.0, speed, start: now };
        }
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.finger_down = false;
            self.last_step = None;
            if let Pull::Held(_) = self.pull {
                // What is left of the throw would push against the spring.
                self.spent = true;
                self.pull = Pull::Spring { from: self.offset(height, now), speed: 0.0, start: now };
            }
        }
        taken
    }
}

fn stretch(raw: f32, height: f32) -> f32 {
    let height = height.max(1.0);
    raw.signum() * height * (1.0 - 1.0 / (raw.abs() * FOLLOW / height + 1.0))
}

fn unstretch(offset: f32, height: f32) -> f32 {
    let height = height.max(1.0);
    let share = (offset.abs() / height).min(0.95);
    offset.signum() * (1.0 / (1.0 - share) - 1.0) * height / FOLLOW
}

/// Takes the space `child` would and lets it bounce at its ends under a finger.
pub fn bouncy(id: impl Into<ElementId>, scrolled: Scrolled, child: impl IntoElement) -> impl IntoElement {
    Bouncy { id: id.into(), scrolled: Some(scrolled), child: Child::Any(child.into_any_element()) }
}

/// The same for an area that scrolls by itself and has no handle yet.
pub fn bouncy_area(id: impl Into<ElementId>, area: Stateful<gpui::Div>) -> impl IntoElement {
    Bouncy { id: id.into(), scrolled: None, child: Child::Area(area) }
}

thread_local! {
    /// Areas that scroll by themselves inside a bouncing one. Each lives as long as its frame.
    static INNER: RefCell<Vec<Weak<(Hitbox, ScrollHandle)>>> = const { RefCell::new(Vec::new()) };
}

/// Whether a scroll here belongs to an area inside, which has something to scroll.
fn inner_takes(window: &Window) -> bool {
    INNER.with_borrow(|areas| {
        areas.iter().filter_map(Weak::upgrade).any(|area| area.1.max_offset().y > px(0.0) && area.0.should_handle_scroll(window))
    })
}

/// Put this before the content of an area with its own scrolling, in a relative parent. What is
/// around it then stays still while it scrolls, also at its ends (`overscroll-behavior: contain`).
pub fn contain_scroll(area: ScrollHandle) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let area = Rc::new((hitbox, area));
            INNER.with_borrow_mut(|areas| {
                areas.retain(|area| area.strong_count() > 0);
                areas.push(Rc::downgrade(&area));
            });
            window.on_mouse_event(move |_: &ScrollEvent, pass, window, cx| {
                if pass.bubble() && area.1.max_offset().y > px(0.0) && area.0.should_handle_scroll(window) {
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

enum Child {
    Any(AnyElement),
    Area(Stateful<gpui::Div>),
}

#[derive(IntoElement)]
struct Bouncy {
    id: ElementId,
    scrolled: Option<Scrolled>,
    child: Child,
}

impl RenderOnce for Bouncy {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id, cx, |_, _| (Bounce::default(), ScrollHandle::new(), px(0.0)));
        let own = state.read(cx).1.clone();
        let child = match self.child {
            Child::Any(child) => child,
            Child::Area(area) => area.track_scroll(&own).into_any_element(),
        };
        let scrolled = self.scrolled.unwrap_or(Scrolled::Area(own));
        let now = Instant::now();
        let (offset, moving) = state.update(cx, |(bounce, _, height), _| {
            let height = f32::from(*height);
            let moving = bounce.settle(height, now);
            (bounce.offset(height, now), moving)
        });
        if moving {
            window.request_animation_frame();
        }
        div()
            .relative()
            .size_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(watch(state, scrolled))
            .child(div().relative().top(px(offset)).size_full().flex().flex_col().child(child))
    }
}

fn watch(state: Entity<(Bounce, ScrollHandle, Pixels)>, scrolled: Scrolled) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            let height = bounds.size.height;
            state.update(cx, |state, _| state.2 = height);
            let view = window.current_view();
            window.on_mouse_event(move |event: &ScrollEvent, pass, window, cx| {
                if !pass.capture() || event.source != ScrollSource::Touch || !hitbox.should_handle_scroll(window) {
                    return;
                }
                if event.touch_phase == TouchPhase::Started {
                    // Reading on puts the keyboard away.
                    window.blur(cx);
                }
                if inner_takes(window) {
                    return;
                }
                let delta = f32::from(event.delta.pixel_delta(px(20.0)).y);
                let still = cx.reduce_motion();
                let (taken, moved) = state.update(cx, |(bounce, ..), _| {
                    if still {
                        *bounce = Bounce::default();
                        return (false, false);
                    }
                    let taken = bounce.step(delta, event.touch_phase, scrolled.ends(), height.into(), Instant::now());
                    (taken, !matches!(bounce.pull, Pull::Rest))
                });
                if taken {
                    cx.stop_propagation();
                }
                if taken || moved {
                    cx.notify(view);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEIGHT: f32 = 600.0;
    const TOP: (bool, bool) = (true, false);

    #[test]
    fn a_finger_pulls_past_the_end_and_letting_go_springs_back() {
        let mut bounce = Bounce::default();
        let now = Instant::now();
        assert!(!bounce.step(100.0, TouchPhase::Started, TOP, HEIGHT, now));
        let pulled = bounce.offset(HEIGHT, now);
        assert!(pulled > 30.0 && pulled < 100.0);
        // Coming back moves the content to its place before it scrolls.
        assert!(bounce.step(-40.0, TouchPhase::Moved, TOP, HEIGHT, now));
        assert!(bounce.offset(HEIGHT, now) < pulled);
        bounce.step(0.0, TouchPhase::Ended, TOP, HEIGHT, now);
        assert!(bounce.settle(HEIGHT, now));
        let later = now + Duration::from_secs(1);
        assert!(!bounce.settle(HEIGHT, later));
        assert_eq!(bounce.offset(HEIGHT, later), 0.0);
    }

    #[test]
    fn a_fling_bounces_once() {
        let mut bounce = Bounce::default();
        let now = Instant::now();
        let frame = Duration::from_millis(8);
        bounce.step(-20.0, TouchPhase::Moved, (false, false), HEIGHT, now);
        assert_eq!(bounce.offset(HEIGHT, now + frame), 0.0);
        bounce.step(-16.0, TouchPhase::Moved, (false, true), HEIGHT, now + frame);
        assert!(bounce.offset(HEIGHT, now + frame * 5) < -10.0);
        let later = now + Duration::from_secs(1);
        assert!(!bounce.settle(HEIGHT, later));
        bounce.step(-2.0, TouchPhase::Moved, (false, true), HEIGHT, later);
        assert_eq!(bounce.offset(HEIGHT, later + frame), 0.0);
    }

    #[test]
    fn catching_the_spring_keeps_its_place() {
        assert!((unstretch(stretch(-180.0, HEIGHT), HEIGHT) + 180.0).abs() < 0.1);
    }

    #[test]
    fn scrolling_in_the_middle_is_left_alone() {
        let mut bounce = Bounce::default();
        let now = Instant::now();
        assert!(!bounce.step(50.0, TouchPhase::Started, (false, false), HEIGHT, now));
        assert_eq!(bounce.offset(HEIGHT, now), 0.0);
    }
}

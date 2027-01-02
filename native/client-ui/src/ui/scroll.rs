//! Scroll in pixels between layouts. The list measures only the visible rows, so neither
//! the height of the conversation nor the location of a search result is fixed.

use gpui::{FollowMode, ListOffset, ListState, Pixels, px};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Distance to move in one frame, independent of the display refresh rate.
///
/// Moves by whole device pixels (`pixel` is the size of one). Each line of text is drawn on the
/// nearest pixel, so a fraction would shift some lines and not others, and the text would shiver.
fn advance(distance: f32, elapsed: f32, rate: f32, pixel: f32) -> f32 {
    let step = distance.abs() * (1.0 - (-rate * elapsed).exp());
    let step = (step / pixel).round().max(1.0) * pixel;
    if distance.abs() - step < pixel { distance } else { step.copysign(distance) }
}

/// Discrete wheel notches accumulate. A reversal discards the previous direction immediately.
#[derive(Default)]
pub(super) struct Wheel {
    remaining: f32,
    last: Option<Instant>,
}

impl Wheel {
    pub fn push(&mut self, delta: f32, now: Instant) {
        if self.remaining.signum() != delta.signum() {
            self.remaining = 0.0;
        }
        self.remaining += delta;
        self.last.get_or_insert(now);
    }

    pub fn step(&mut self, now: Instant, still: bool, top: f32, max: f32, pixel: f32) -> Option<f32> {
        let last = self.last?;
        let distance = (top + self.remaining).clamp(0.0, max) - top;
        let step = if still { distance } else { advance(distance, now.duration_since(last).as_secs_f32(), 32.0, pixel) };
        self.remaining = distance - step;
        self.last = (self.remaining != 0.0).then_some(now);
        Some(step)
    }
}

#[derive(Default, Clone, Copy)]
enum Target {
    /// Opening a conversation or replacing its history.
    #[default]
    Initial,
    Latest(Instant),
    Tail,
    Match(usize, Instant),
    /// Search, loading older history or dragging the turn rail.
    Paused,
    /// After manual input we may follow again when the user reaches the end.
    Manual,
}

#[derive(Default)]
pub(super) struct TimelineMotion {
    target: Target,
    last: Option<Instant>,
    wheel: Wheel,
    /// Where the match is drawn in the window. Its row may be much taller than the window.
    pub(super) found_at: Rc<Cell<Option<Pixels>>>,
}

impl TimelineMotion {
    fn aim(&mut self, target: Target) {
        *self = Self { target, found_at: self.found_at.clone(), ..Self::default() };
    }

    pub fn following(&self) -> bool {
        matches!(self.target, Target::Initial | Target::Latest(_) | Target::Tail)
    }

    pub fn follow(&mut self, follow: bool, instant: bool) {
        let target = if !follow { Target::Paused } else if instant { Target::Initial } else { Target::Latest(Instant::now()) };
        self.aim(target);
    }

    pub fn manual(&mut self) {
        self.aim(Target::Manual);
    }

    pub fn wheel(&mut self, delta: f32, now: Instant) {
        self.target = Target::Manual;
        self.last = None;
        self.wheel.push(delta, now);
    }

    pub fn wheeling(&self) -> bool {
        self.wheel.last.is_some()
    }

    /// Pause GPUI's automatic snap *before* layout, even when it re-engaged at the last row.
    pub fn prepare(&mut self, list: &ListState, found: Option<usize>, searching: bool, still: bool, now: Instant) {
        if let Some(row) = found {
            self.aim(Target::Match(row, now));
        } else if (!searching && matches!(self.target, Target::Match(..)))
            || (searching && matches!(self.target, Target::Tail))
        {
            self.follow(false, false);
        }
        // With a long unmeasured middle the estimated end can keep receding as we approach it.
        // Bound an explicit jump, but never impose a deadline on a continuous stream.
        let finish_jump = matches!(self.target, Target::Latest(start) if now.duration_since(start) >= Duration::from_millis(320));
        let first = matches!(self.target, Target::Initial) || list.viewport_bounds().size.height == px(0.0);
        if self.following() && (still || finish_jump || first) {
            self.target = Target::Tail;
            self.last = None;
            list.set_follow_mode(FollowMode::Tail);
        } else {
            list.pause_following_tail();
            if still && let Target::Match(row, _) = self.target {
                reveal(list, row);
            }
        }
    }

    /// Called after measurement. Adjust the anchor for the next frame, leaving this frame's
    /// hit testing and the user's scroll events tied to what was actually drawn.
    pub fn tick(&mut self, list: &ListState, now: Instant, still: bool, pixel: f32) -> bool {
        let height = f32::from(list.viewport_bounds().size.height);
        if height <= 0.0 { return false; }
        let top = -f32::from(list.scroll_px_offset_for_scrollbar().y);
        let max = f32::from(list.max_offset_for_scrollbar().y);
        if let Some(step) = self.wheel.step(now, still, top, max, pixel) {
            list.scroll_by(px(step));
            // Even a notch against the end must let the next layout restore following.
            return true;
        }
        let elapsed = self.last.replace(now).map_or(1.0 / 60.0, |last| now.duration_since(last).as_secs_f32());
        match self.target {
            Target::Tail | Target::Latest(_) => {
                let gap = max - top;
                if gap < 0.25 || still {
                    self.target = Target::Tail;
                    self.last = None;
                    return false;
                }
                // Skip the middle of very long jumps. Track new lines as they arrive without
                // restarting a fixed-duration animation for every token.
                let distance = gap.min(height * 1.5);
                list.scroll_by(px(gap - distance + advance(distance, elapsed, 22.0, pixel)));
                true
            }
            Target::Match(row, start) => {
                let time = now.duration_since(start);
                let found = self.found_at.get().map(|y| f32::from(y - list.viewport_bounds().top()));
                let from = list.logical_scroll_top();
                let distance = match found {
                    Some(at) if (height * 0.1..height * 0.8).contains(&at) => 0.0,
                    Some(at) => (top + at - height * 0.35).clamp(0.0, max) - top,
                    None => {
                        reveal(list, row);
                        -f32::from(list.scroll_px_offset_for_scrollbar().y) - top
                    }
                };
                if still || distance.abs() < 1.0 || time >= Duration::from_millis(300) {
                    if found.is_none() && time < Duration::from_millis(600) {
                        // The row is there. The match in it is drawn with the next frame.
                        return true;
                    }
                    if found.is_some() {
                        list.scroll_by(px(distance));
                    }
                    self.aim(Target::Paused);
                    return list.logical_scroll_top() != from;
                }
                list.scroll_to(from);
                let near = distance.clamp(-height, height);
                list.scroll_by(px(distance - near + advance(near, elapsed, 24.0, pixel)));
                true
            }
            Target::Manual if list.is_following_tail() => {
                self.target = Target::Tail;
                self.last = None;
                true
            }
            _ => false,
        }
    }
}

fn reveal(list: &ListState, row: usize) {
    let row = row.min(list.item_count().saturating_sub(1));
    if list.bounds_for_item(row).is_some() {
        list.scroll_to_reveal_item(row);
    } else {
        // An unmeasured row can have zero estimated height. Keep its index as the destination.
        list.scroll_to(ListOffset { item_ix: row, offset_in_item: px(0.0) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{ListAlignment, div, list, point, prelude::*, size};

    #[test]
    fn reversing_the_wheel_cancels_momentum_and_reduced_motion_finishes_it() {
        let now = Instant::now();
        let mut wheel = Wheel::default();
        wheel.push(60.0, now);
        wheel.push(60.0, now);
        let next = now + Duration::from_millis(16);
        let moved = wheel.step(next, false, 0.0, 500.0, 1.0).unwrap();
        assert!(moved > 0.0 && moved < 120.0);
        wheel.push(-20.0, next);
        assert_eq!(wheel.step(next, true, moved, 500.0, 1.0), Some(-20.0));
        assert_eq!(wheel.step(next, false, moved - 20.0, 500.0, 1.0), None);
        wheel.push(-60.0, next);
        assert_eq!(wheel.step(next, true, 10.0, 500.0, 1.0), Some(-10.0));
    }

    fn draw(cx: &mut gpui::VisualTestContext, state: &ListState, height: f32) {
        struct Conversation(ListState, f32);
        impl gpui::Render for Conversation {
            fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let height = self.1;
                list(self.0.clone(), move |ix, _, _| {
                    div().h(px(if ix == 9 { height } else { 20.0 })).w_full().into_any_element()
                }).size_full()
            }
        }
        cx.draw(point(px(0.0), px(0.0)), size(px(320.0), px(100.0)), |_, cx| {
            cx.new(|_| Conversation(state.clone(), height)).into_any_element()
        });
    }

    #[gpui::test]
    fn live_tail_respects_manual_scroll_and_motion_changes(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let state = ListState::new(10, ListAlignment::Top, px(360.0));
        let mut motion = TimelineMotion::default();
        let now = Instant::now();
        let top = || -f32::from(state.scroll_px_offset_for_scrollbar().y);
        motion.prepare(&state, None, false, false, now);
        draw(cx, &state, 20.0);
        assert_eq!(top(), 100.0);

        for (height, still) in [(60.0, false), (80.0, true), (120.0, false)] {
            let before = top();
            state.remeasure_items(9..10);
            motion.prepare(&state, None, false, still, now);
            draw(cx, &state, height);
            assert_eq!(motion.tick(&state, now, still, 1.0), !still);
            let bottom = 80.0 + height;
            if still {
                assert_eq!(top(), bottom);
            } else {
                assert!(before < top() && top() < bottom);
            }
        }
        motion.manual();
        state.scroll_by(px(-30.0));
        let reading = top();
        motion.prepare(&state, None, false, false, now);
        draw(cx, &state, 180.0);
        assert!(!motion.tick(&state, now, false, 1.0));
        assert_eq!(top(), reading);
        motion.follow(true, false);
        assert!(motion.tick(&state, now, false, 1.0));
        assert!(top() > reading && top() < 260.0);
        motion.prepare(&state, None, false, false, Instant::now() + Duration::from_millis(400));
        draw(cx, &state, 180.0);
        assert_eq!(top(), 260.0);
    }

    #[test]
    fn a_glide_moves_by_whole_pixels_and_arrives() {
        let pixel = 1.0 / 1.25;
        for distance in [24.3f32, -24.3] {
            let mut left = distance;
            for _ in 0..60 {
                let step = advance(left, 1.0 / 144.0, 22.0, pixel);
                assert!(step == left || ((step / pixel).round() - step / pixel).abs() < 1e-3);
                left -= step;
                if left == 0.0 { break; }
                assert_eq!(left.signum(), distance.signum());
            }
            assert_eq!(left, 0.0);
        }
    }

    #[gpui::test]
    fn a_new_paragraph_keeps_the_place_in_the_reply(cx: &mut gpui::TestAppContext) {
        use crate::ui::timeline_virtual::diff_row_keys;
        let cx = cx.add_empty_window();
        let state = ListState::new(9, ListAlignment::Top, px(360.0));
        let mut motion = TimelineMotion::default();
        let now = Instant::now();
        let top = || -f32::from(state.scroll_px_offset_for_scrollbar().y);
        motion.prepare(&state, None, false, false, now);
        draw(cx, &state, 20.0);
        assert_eq!(top(), 80.0);
        // Typing changes the key of every block of the reply, and here also adds a block.
        diff_row_keys(&[0, 1, 2, 3, 4, 5, 6, 7, 8], &[0, 11, 12, 13, 14, 15, 16, 17, 18, 19]).apply(&state);
        motion.prepare(&state, None, false, false, now);
        draw(cx, &state, 20.0);
        assert_eq!(top(), 80.0);
        assert!(motion.tick(&state, now, false, 1.0));
        assert!(top() > 80.0 && top() < 100.0);
    }

    #[gpui::test]
    fn find_glides_to_a_row_and_can_be_interrupted(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let state = ListState::new(10, ListAlignment::Top, px(360.0));
        let mut motion = TimelineMotion::default();
        let now = Instant::now();
        motion.prepare(&state, None, false, false, now);
        draw(cx, &state, 20.0);
        motion.prepare(&state, Some(0), true, false, now);
        assert!(motion.tick(&state, now, false, 1.0));
        let at = state.logical_scroll_top();
        assert!(at.item_ix > 0 && at.item_ix < 5);
        motion.manual();
        assert!(!motion.tick(&state, now, false, 1.0));
        assert_eq!(at, state.logical_scroll_top());
        motion.prepare(&state, Some(0), true, true, now);
        assert_eq!(state.logical_scroll_top().item_ix, 0);
        assert!(!motion.following());
    }
}

//! Pulls a row of a list aside with a finger to reach its most used actions, as in the mail app of a phone.

use crate::ui::parts::Tactile;
use crate::platform::{Haptic, feel};
use crate::theme::ThemeTokens;
use crate::ui::parts::{icon, mix};
use crate::ui::slide::Slide;
use gpui::{
    AnyElement, App, HitboxBehavior, Rgba, ScrollEvent, ScrollSource, SharedString, TouchPhase, Window, canvas, div,
    prelude::*, px, rgb,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

const ACTION_WIDTH: f32 = 78.0;
/// A last step at least this long decides the direction by itself.
const FLICK: f32 = 5.0;

struct Pulled {
    row: SharedString,
    /// How far the finger has moved the row, below 0 to the left.
    raw: f32,
    last: f32,
    held: bool,
    open: bool,
    slide: Slide,
}

/// The one row of a list that is pulled aside.
#[derive(Clone, Default)]
pub struct SwipeState(Rc<RefCell<Option<Pulled>>>);

impl SwipeState {
    /// Puts the open row back. `false` when none was open.
    pub fn close(&self) -> bool {
        self.0.borrow_mut().as_mut().is_some_and(|row| std::mem::take(&mut row.open))
    }

    /// Where `row` is in this frame, and whether it still moves by itself.
    fn sample(&self, row: &SharedString, width: f32, still: bool) -> (f32, bool) {
        let mut state = self.0.borrow_mut();
        let Some(pulled) = state.as_mut().filter(|pulled| pulled.row == *row) else { return (0.0, false) };
        if pulled.held {
            return (pulled.slide.target(), false);
        }
        let target = if pulled.open { -width } else { 0.0 };
        if still {
            pulled.slide.hold(target);
        }
        let at = pulled.slide.to(target, Instant::now());
        let moving = pulled.slide.running();
        if !pulled.open && !moving {
            *state = None;
        }
        (at, moving)
    }

    /// Follows one step of a pan that began on `row`. `None` when the pan is not for the row,
    /// otherwise whether it was just let go open.
    fn step(&self, row: &SharedString, event: &ScrollEvent, width: f32) -> Option<bool> {
        let delta = event.delta.pixel_delta(px(20.0));
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        let mut state = self.0.borrow_mut();
        if event.touch_phase == TouchPhase::Started {
            if dx == 0.0 || dy != 0.0 {
                // Scrolling the list puts an open row back.
                if dy != 0.0 && let Some(pulled) = state.as_mut() {
                    pulled.open = false;
                }
                return None;
            }
            let opened = state.as_ref().is_some_and(|pulled| pulled.row == *row && pulled.open);
            if !opened && dx > 0.0 {
                return None;
            }
            let raw = if opened { -width } else { 0.0 };
            *state = Some(Pulled { row: row.clone(), raw, last: 0.0, held: true, open: opened, slide: Slide::new(raw) });
        }
        let Some(pulled) = state.as_mut().filter(|pulled| pulled.held && pulled.row == *row) else { return None };
        pulled.raw += dx;
        if dx != 0.0 {
            pulled.last = dx;
        }
        let past = (-width - pulled.raw).max(0.0);
        pulled.slide.hold(pulled.raw.clamp(-width, 0.0) - past * 0.3);
        if matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            pulled.held = false;
            let open = if pulled.last.abs() > FLICK { pulled.last < 0.0 } else { pulled.raw < -width / 2.0 };
            return Some(!std::mem::replace(&mut pulled.open, open) && open);
        }
        Some(false)
    }
}

type Act = Box<dyn Fn(&mut Window, &mut App)>;

pub struct SwipeAction {
    pub icon: &'static str,
    pub label: SharedString,
    pub danger: bool,
    pub act: Act,
}

#[derive(IntoElement)]
pub struct SwipeRow {
    pub id: SharedString,
    pub state: SwipeState,
    pub row: AnyElement,
    pub actions: Vec<SwipeAction>,
    pub background: Rgba,
    pub theme: ThemeTokens,
}

impl RenderOnce for SwipeRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let width = ACTION_WIDTH * self.actions.len() as f32;
        let (at, moving) = self.state.sample(&self.id, width, cx.reduce_motion());
        if moving {
            window.request_animation_frame();
        }
        let (state, id) = (self.state.clone(), self.id.clone());
        let listener = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let view = window.current_view();
                window.on_mouse_event(move |event: &ScrollEvent, pass, window, cx| {
                    let starts_elsewhere = event.touch_phase == TouchPhase::Started && !hitbox.is_hovered(window);
                    if !pass.capture() || event.source != ScrollSource::Touch || starts_elsewhere {
                        return;
                    }
                    if let Some(opened) = state.step(&id, event, width) {
                        if opened {
                            feel(Haptic::Light);
                        }
                        cx.stop_propagation();
                        cx.notify(view);
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        let state = self.state;
        let actions = (at < 0.0).then(|| {
            div()
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .w(px((-at).max(width)))
                .flex()
                .children(self.actions.into_iter().enumerate().map(|(i, action)| {
                    let (background, color) =
                        if action.danger { (t.error, rgb(0xFFFFFF)) } else { (t.secondary, t.secondary_foreground) };
                    let (state, act) = (state.clone(), action.act);
                    div()
                        .id(SharedString::from(format!("{}-action-{i}", self.id)))
                        .flex_1()
                        .h_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(3.0))
                        .bg(background)
                        .active(|s| s.bg(mix(color, background, 0.16)))
                        .text_size(t.font(12.0))
                        .text_color(color)
                        .on_felt(Haptic::Medium, move |_, window, cx| {
                            state.close();
                            act(window, cx);
                            window.refresh();
                        })
                        .child(icon(action.icon, 20.0, color))
                        .child(action.label)
                }))
        });
        div()
            .relative()
            .w_full()
            .overflow_hidden()
            .child(listener)
            .children(actions)
            .child(div().relative().left(px(at)).w_full().when(at < 0.0, |s| s.bg(self.background)).child(self.row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{ScrollDelta, point};

    fn pan(phase: TouchPhase, x: f32, y: f32) -> ScrollEvent {
        ScrollEvent { delta: ScrollDelta::Pixels(point(px(x), px(y))), touch_phase: phase, ..Default::default() }
    }

    #[test]
    fn a_pull_to_the_left_opens_and_a_scroll_closes() {
        let (state, row) = (SwipeState::default(), SharedString::from("a"));
        assert_eq!(state.step(&row, &pan(TouchPhase::Started, -10.0, 0.0), 100.0), Some(false));
        assert_eq!(state.step(&row, &pan(TouchPhase::Moved, -60.0, 0.0), 100.0), Some(false));
        assert_eq!(state.sample(&row, 100.0, false), (-70.0, false));
        assert_eq!(state.step(&row, &pan(TouchPhase::Ended, 0.0, 0.0), 100.0), Some(true));
        assert_eq!(state.sample(&row, 100.0, true).0, -100.0);
        assert_eq!(state.step(&row, &pan(TouchPhase::Started, 0.0, 12.0), 100.0), None);
        assert!(!state.close());
        assert_eq!(state.sample(&row, 100.0, true).0, 0.0);
    }

    #[test]
    fn a_closed_row_leaves_pulls_to_the_right_alone() {
        let (state, row) = (SwipeState::default(), SharedString::from("a"));
        assert_eq!(state.step(&row, &pan(TouchPhase::Started, 10.0, 0.0), 100.0), None);
        assert_eq!(state.step(&row, &pan(TouchPhase::Moved, 10.0, 0.0), 100.0), None);
    }
}

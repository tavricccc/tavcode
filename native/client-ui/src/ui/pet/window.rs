//! The pet in a small window above all others. It follows every conversation at once.

use super::mind::{Body, Mind, Mood};
use super::{Alarm, BODY, PetMode, TavcodeApp, any_turn, is_far};
use crate::platform::platform;
use crate::ui::parts::{DragStep, follow_drag};
use gpui::{
    App, Bounds, Context, Entity, HitboxBehavior, IntoElement, Pixels, Point, Render, Styled, Subscription, TouchPhase,
    WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, canvas, point, prelude::*,
    px, size,
};
use std::rc::Rc;
use std::time::{Duration, Instant};

const UNIT: f32 = 6.0;
/// Room for what it holds, in its own pixels: from the middle to each side, above the ground and below.
const ROOM: (f32, f32, f32) = (19.0, 26.0, 2.0);
/// From the edges of the screen, the first time.
const MARGIN: f32 = 24.0;
const DOUBLE_TAP: Duration = Duration::from_millis(400);

/// Puts a point of the window, in device pixels, under the pointer.
type Follow = Rc<dyn Fn(Point<i32>)>;

pub struct PetWindow {
    app: WeakEntity<TavcodeApp>,
    mind: Mind,
    alarm: Alarm,
    /// Where it was pressed, and whether it has moved since.
    grip: Option<(Point<Pixels>, bool)>,
    last_tap: Option<Instant>,
    follow: Option<Follow>,
    _watch: [Subscription; 2],
}

fn window_size() -> gpui::Size<Pixels> {
    size(px(ROOM.0 * 2.0 * UNIT), px((ROOM.1 + ROOM.2) * UNIT))
}

/// Where the window was, unless that screen is gone. Otherwise the corner of the main screen.
fn place(saved: Option<(f32, f32)>, cx: &App) -> Bounds<Pixels> {
    let wanted = saved.map(|(x, y)| Bounds::new(point(px(x), px(y)), window_size()));
    let seen = wanted.filter(|window| cx.displays().iter().any(|screen| screen.bounds().contains(&window.center())));
    seen.unwrap_or_else(|| {
        let corner = cx.primary_display().map(|screen| screen.visible_bounds().bottom_right()).unwrap_or_default();
        Bounds::new(corner - point(window_size().width + px(MARGIN), window_size().height), window_size())
    })
}

impl TavcodeApp {
    /// Opens or closes the window to match the setting.
    pub(in crate::ui) fn sync_pet_window(&mut self, cx: &mut Context<Self>) {
        let wanted = self.modal_state.pet.mode() == PetMode::Desktop;
        if wanted == self.pet.window.is_some() {
            return;
        }
        if let Some(window) = self.pet.window.take() {
            cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.remove_window())));
            return;
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(place(self.modal_state.pet.window, cx))),
            titlebar: None,
            focus: false,
            kind: WindowKind::PopUp,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let app = cx.entity();
        let opening = cx.open_window(options, move |window, cx| cx.new(|cx| PetWindow::new(app, window, cx)));
        cx.spawn(async move |this, cx| {
            let window = match opening.await {
                Ok(window) => window,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.toast(format!("無法開啟桌寵：{error}"), true);
                        cx.notify();
                    });
                    return;
                }
            };
            // The setting may have changed back in the meantime.
            let kept = this.update(cx, |this, _| {
                let keep = this.modal_state.pet.mode() == PetMode::Desktop && this.pet.window.is_none();
                if keep {
                    this.pet.window = Some(window);
                }
                keep
            });
            if !kept.unwrap_or(false) {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        })
        .detach();
    }
}

impl PetWindow {
    fn new(app: Entity<TavcodeApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut mind = Mind::new(Instant::now(), any_turn());
        mind.watch(None, app.read(cx).pet_mood_overall(), 0, Instant::now());
        let watch = [
            cx.observe(&app, |this, app, cx| {
                let mood = app.read(cx).pet_mood_overall();
                if this.mind.mood() != mood {
                    this.mind.watch(None, mood, 0, Instant::now());
                    cx.notify();
                }
            }),
            cx.observe_release_in(&app, window, |_, _, window, _| window.remove_window()),
        ];
        Self {
            app: app.downgrade(),
            mind,
            alarm: Alarm::default(),
            grip: None,
            last_tap: None,
            follow: platform().float_window(window),
            _watch: watch,
        }
    }

    fn drag(&mut self, step: DragStep, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.mind.stir(now);
        match step.phase {
            TouchPhase::Started => self.grip = Some((step.position, false)),
            TouchPhase::Moved => {
                let Some((start, moved)) = self.grip.as_mut() else { return };
                *moved |= is_far(step.position, *start);
                if let Some(follow) = self.follow.clone().filter(|_| *moved) {
                    let at = start.map(|along| (f32::from(along) * window.scale_factor()).round() as i32);
                    // Moving a window tells it so at once, and it cannot listen while it handles this.
                    cx.spawn(async move |_, _| follow(at)).detach();
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => match self.grip.take() {
                Some((_, true)) => cx
                    .spawn_in(window, async move |this, cx| {
                        let _ = this.update_in(cx, |this, window, cx| {
                            let corner = window.bounds().origin;
                            let _ = this.app.update(cx, |app, cx| {
                                app.save_pet(|pet| pet.window = Some((corner.x.into(), corner.y.into())), cx);
                            });
                        });
                    })
                    .detach(),
                Some((_, false)) if step.phase == TouchPhase::Ended => self.tap(now, cx),
                _ => {}
            },
        }
        cx.notify();
    }

    /// Once to play, twice or while something waits for an answer to go to the app.
    fn tap(&mut self, now: Instant, cx: &mut Context<Self>) {
        let twice = self.last_tap.replace(now).is_some_and(|last| now.duration_since(last) < DOUBLE_TAP);
        if twice || self.mind.mood() == Mood::Waiting {
            self.last_tap = None;
            let app = self.app.clone();
            cx.defer(move |cx| drop(app.update(cx, |app, cx| app.show_main_window(cx))));
        } else {
            self.mind.greet(now);
        }
    }
}

impl Render for PetWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (this, painted) = (cx.weak_entity(), cx.weak_entity());
        canvas(
            |bounds, window, _| {
                // Never more than the window holds.
                let scale = window.scale_factor();
                let unit = px((UNIT * scale).floor().max(1.0) / scale);
                let feet = point(bounds.center().x, bounds.bottom() - unit * ROOM.2);
                let body = size(unit * (BODY.0 * 2.0), unit * BODY.1);
                let body = Bounds::new(point(feet.x - body.width / 2.0, feet.y - body.height), body);
                (window.insert_hitbox(body, HitboxBehavior::Normal), feet, unit)
            },
            move |_, (hitbox, feet, unit), window, cx| {
                follow_drag("pet-window".into(), hitbox, window, move |step, window, cx| {
                    let _ = this.update(cx, |this, cx| this.drag(step, window, cx));
                });
                let view = window.current_view();
                let _ = painted.update(cx, |this, cx| {
                    let now = Instant::now();
                    let held = this.grip.is_some_and(|(_, moved)| moved);
                    let shown = this.mind.show(if held { Body::Held } else { Body::Still }, now);
                    // The flag of the app also stops motion while its own window is hidden.
                    let still = platform().reduce_motion();
                    shown.scene().paint(if still { Duration::ZERO } else { shown.elapsed }, feet, unit, false, window);
                    if !still {
                        this.alarm.set(now + shown.pause(), view, cx);
                    }
                });
            },
        )
        .size_full()
    }
}

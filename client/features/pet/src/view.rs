//! In-app Clawd view and per-frame poll orchestration.

use std::time::{Duration, Instant};

use rune::{Cursor, El, Phase, Tx, canvas, el};

use crate::host::{PET_WAKE_KEY, PetHost};
use crate::scenes::{Act, unit};
use crate::stage::{
    BODY, CANVAS_ROOM, DragOutcome, PetMode, Point2, REACH, Rect, Spot, UNIT, UNIT_PHONE, target,
};

/// Polls Clawd's mind, walk animation, idle wake timer, and desktop window synchronization.
///
/// Returns `true` only when the in-app pet actually needs to redraw; when idle under Reduce
/// Motion or resting in an unfocused window, cancels its wake timer and returns `false`.
pub fn poll(host: &mut dyn PetHost, tx: &mut Tx) -> bool {
    if !host.pet_is_main_window() || host.is_headless() {
        tx.cancel_wake(PET_WAKE_KEY);
        return false;
    }
    if !host.pet_state().loaded {
        let saved = host.pet_storage_read();
        host.pet_state_mut().load_from_json(saved);
    }

    let mode = host.pet_mode().effective();
    let reduced = host.reduced_motion();
    let focused = host.pet_window_focused();

    #[cfg(not(target_arch = "wasm32"))]
    crate::desktop::sync_from_host(host, mode, reduced);

    if mode != PetMode::InApp || !host.pet_can_show_in_app() {
        tx.cancel_wake(PET_WAKE_KEY);
        return false;
    }

    let now = Instant::now();
    let now_ms = host.now_ms();
    let subject = host.pet_active_subject().map(str::to_owned);
    let mood = host.pet_active_mood();
    let activity = host.pet_typing_activity();
    let narrow = host.pet_narrow();

    let st = host.pet_state_mut();
    st.stage.mind.watch(subject.as_deref(), mood, activity, now);

    // Advance walk interpolation if we have recent geometry and are walking.
    let mut walking = false;
    if let (Some(pane), Some(composer)) = (st.last_pane.get(), st.last_composer.get()) {
        let spot = Spot::from_place(st.place, narrow);
        let u = if narrow { UNIT_PHONE } else { UNIT };
        let to = target(spot, pane, composer, u * BODY.0, u * BODY.1);
        st.stage.step(spot, to, reduced, now);
        walking = st.stage.walk.is_some();
    }

    let body = st.stage.body();
    let shown = st.stage.mind.show(body, now, now_ms);
    let wake = st.stage.next_wake(&shown, reduced, focused);

    let act_changed = st.last_act != Some(shown.act);
    let mood_changed = st.last_mood != mood;
    let reduced_changed = st.last_reduced != reduced;
    let focused_changed = st.last_focused != focused;
    let pause_elapsed = wake.is_some()
        && st.last_step_at.is_none_or(|prev| {
            let min_gap = if walking { Duration::from_millis(14) } else { shown.pause() };
            now.duration_since(prev) >= min_gap
        });

    st.last_act = Some(shown.act);
    st.last_mood = mood;
    st.last_reduced = reduced;
    st.last_focused = focused;

    match wake {
        Some(delay) => tx.wake_after_key(PET_WAKE_KEY, delay),
        None => tx.cancel_wake(PET_WAKE_KEY),
    }

    if act_changed || mood_changed || reduced_changed || focused_changed || walking || pause_elapsed {
        st.last_step_at = Some(now);
        st.frame_gen = st.frame_gen.wrapping_add(1);
        true
    } else {
        false
    }
}

/// Renders the in-app Clawd layer over the active conversation or draft pane, or `None` when
/// Clawd is off, on the desktop, or the pane/composer have not laid out yet.
///
/// The visual canvas is marked `.inert()` so pointer events pass through empty space around Clawd;
/// only Clawd's body hitbox intercepts drags and taps, preserving composer focus on press.
pub fn in_app_layer<H: PetHost + 'static>(
    host: &H,
    pane_key: &'static str,
    scale: f32,
) -> Option<El> {
    if !host.pet_is_main_window()
        || host.is_headless()
        || host.pet_mode().effective() != PetMode::InApp
        || !host.pet_can_show_in_app()
    {
        return None;
    }

    let pane = Rect::from_array(rune::memo::layout_with(pane_key, |r| r)?);
    let composer = Rect::from_array(rune::memo::layout_with("composer", |r| r)?);
    if !pane.is_valid() || !composer.is_valid() {
        return None;
    }

    let st = host.pet_state();
    st.last_pane.set(Some(pane));
    st.last_composer.set(Some(composer));

    let narrow = host.pet_narrow();
    let reduced = host.reduced_motion();
    let wanted = if narrow { UNIT_PHONE } else { UNIT };
    let u = unit(wanted, scale);
    let half = u * BODY.0;
    let height = u * BODY.1;
    let spot = Spot::from_place(st.place, narrow);
    let to = target(spot, pane, composer, half, height);

    let now = Instant::now();
    let feet = if st.stage.is_held() {
        st.stage.feet
    } else if !reduced
        && let Some(walk) = st.stage.walk
        && let Some(pos) = walk.at(to, now)
    {
        pos
    } else {
        to
    };
    let held = st.stage.is_held();
    let shown = st.current_shown(now);
    let turned = feet.x + u * REACH > pane.w && feet.x - u * REACH > 0.0;
    let mirrored = if shown.act == Act::Walk { st.stage.left } else { turned };
    let scene_elapsed = if reduced { Duration::ZERO } else { shown.elapsed };

    let canvas_w = (CANVAS_ROOM.0 * 2.0 * u).ceil();
    let canvas_h = ((CANVAS_ROOM.1 + CANVAS_ROOM.2) * u).ceil();
    let feet_in_canvas = [CANVAS_ROOM.0 * u, CANVAS_ROOM.1 * u];
    let canvas_left = feet.x - feet_in_canvas[0];
    let canvas_top = feet.y - feet_in_canvas[1];

    let shape = shown
        .scene()
        .to_shape(scene_elapsed, feet_in_canvas, [canvas_w, canvas_h], u, scale, mirrored);

    let body_w = half * 2.0;
    let body_h = height;
    let body_left = feet.x - half;
    let body_top = feet.y - height;

    let visual = canvas(shape)
        .key("pet-canvas")
        .absolute(canvas_left, canvas_top)
        .size(canvas_w, canvas_h)
        .paint_order(2)
        .inert()
        .a11y_hidden();

    let hitbox = el()
        .key("pet-hitbox")
        .absolute(body_left, body_top)
        .size(body_w, body_h)
        .paint_order(3)
        .cursor(if held { Cursor::Grabbing } else { Cursor::Grab })
        .preserve_focus_on_press(true)
        .focusable(false)
        .touch_drags_at_once()
        .on_drag(move |host: &mut H, d: &mut rune::Drag, tx: &mut Tx| {
            handle_in_app_drag(host, d, pane, composer, tx);
        });

    Some(
        el()
            .key("pet-layer")
            .absolute(0.0, 0.0)
            .size(0.0, 0.0)
            .paint_order(2)
            .child(visual)
            .child(hitbox),
    )
}

fn handle_in_app_drag(
    host: &mut dyn PetHost,
    d: &mut rune::Drag,
    pane: Rect,
    composer: Rect,
    tx: &mut Tx,
) {
    let now = Instant::now();
    let now_ms = host.now_ms();
    let narrow = host.pet_narrow();
    let reduced = host.reduced_motion();
    let focused = host.pet_window_focused();
    let [wx, wy] = d.window_point();
    let pt = Point2::new(wx, wy);

    let outcome = {
        let st = host.pet_state_mut();
        st.last_pane.set(Some(pane));
        st.last_composer.set(Some(composer));
        // Ensure feet is initialized on first press before any drag move.
        if d.phase == Phase::Down && !st.stage.is_held() && st.stage.walk.is_none() {
            let u = if narrow { UNIT_PHONE } else { UNIT };
            let spot = Spot::from_place(st.place, narrow);
            st.stage.feet = target(spot, pane, composer, u * BODY.0, u * BODY.1);
            st.stage.spot = Some(spot);
        }
        st.stage.handle_drag(d.phase, pt, d.cancelled(), pane, composer, narrow, now)
    };

    match outcome {
        DragOutcome::None => {
            tx.live_only();
        }
        DragOutcome::Updated => {
            let st = host.pet_state_mut();
            let shown = st.stage.mind.show(st.stage.body(), now, now_ms);
            st.last_act = Some(shown.act);
            st.last_step_at = Some(now);
            st.frame_gen = st.frame_gen.wrapping_add(1);
            if let Some(delay) = st.stage.next_wake(&shown, reduced, focused) {
                tx.wake_after_key(PET_WAKE_KEY, delay);
            }
            tx.instant();
        }
        DragOutcome::Greeted => {
            let st = host.pet_state_mut();
            let shown = st.stage.mind.show(st.stage.body(), now, now_ms);
            st.last_act = Some(shown.act);
            st.last_step_at = Some(now);
            st.frame_gen = st.frame_gen.wrapping_add(1);
            if let Some(delay) = st.stage.next_wake(&shown, reduced, focused) {
                tx.wake_after_key(PET_WAKE_KEY, delay);
            }
        }
        DragOutcome::Dropped(place) => {
            let mode = host.pet_mode();
            let json = {
                let st = host.pet_state_mut();
                st.place = place;
                let u = if narrow { UNIT_PHONE } else { UNIT };
                let spot = Spot::from_place(place, narrow);
                let to = target(spot, pane, composer, u * BODY.0, u * BODY.1);
                st.stage.step(spot, to, reduced, now);
                let shown = st.stage.mind.show(st.stage.body(), now, now_ms);
                st.last_act = Some(shown.act);
                st.last_step_at = Some(now);
                st.frame_gen = st.frame_gen.wrapping_add(1);
                if let Some(delay) = st.stage.next_wake(&shown, reduced, focused) {
                    tx.wake_after_key(PET_WAKE_KEY, delay);
                }
                st.to_json(mode)
            };
            host.pet_storage_write(&json);
        }
    }
}

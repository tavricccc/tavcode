//! Floating transparent, always-on-top, non-focus-stealing desktop pet window.
//!
//! Supported on Windows (`WS_EX_NOACTIVATE` + `WS_EX_TOOLWINDOW`) and macOS (non-activating
//! `NSPanel` with `KeyPolicy::None` and no rectangular shadow). On Linux, Rune's `WindowSpec`
//! does not expose a non-activating toplevel flag, so [`crate::supports_desktop_pet`] disables
//! floating desktop mode there instead of risking focus theft.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune::{
    AppHandle, AppSpec, Chrome, Cursor, Cx, Display, Drag, El, KeyPolicy, LinuxWindowOptions,
    MacWindowOptions, Phase, Tx, WakeKey, WindowHandle, WindowOptions, WindowSpec,
    WindowsWindowOptions, canvas, el,
};

use crate::host::PetHost;
use crate::mind::{Body, Mind, Mood};
use crate::scenes::unit_fit;
use crate::stage::{
    BODY, CANVAS_ROOM, PetMode, Point2, any_turn, is_far, supports_desktop_pet,
};

const DESKTOP_UNIT: f32 = 6.0;
const EDGE_MARGIN: f32 = 24.0;
const DOUBLE_TAP: Duration = Duration::from_millis(400);
const DESKTOP_WAKE_KEY: WakeKey = WakeKey::new(0x5045_545f_4445_534b);

/// Window size in logical desktop points (`228 × 168`).
pub const fn desktop_window_size() -> (f32, f32) {
    (
        CANVAS_ROOM.0 * 2.0 * DESKTOP_UNIT,
        (CANVAS_ROOM.1 + CANVAS_ROOM.2) * DESKTOP_UNIT,
    )
}

/// Computes the initial top-left logical position for the floating pet window.
///
/// Restores `saved` when its center falls inside any connected display; otherwise places the
/// window near the bottom-right corner of the primary display's usable work area.
pub fn place_window(saved: Option<(f32, f32)>, displays: &[Display]) -> (f64, f64) {
    let (w, h) = desktop_window_size();
    if let Some((x, y)) = saved
        && x.is_finite()
        && y.is_finite()
    {
        let cx = f64::from(x + w * 0.5);
        let cy = f64::from(y + h * 0.5);
        let on_screen = displays.iter().any(|d| {
            let scale = if d.scale.is_finite() && d.scale > 0.0 { d.scale } else { 1.0 };
            let dx = f64::from(d.position.0) / scale;
            let dy = f64::from(d.position.1) / scale;
            let dw = f64::from(d.size.0) / scale;
            let dh = f64::from(d.size.1) / scale;
            cx >= dx && cx <= dx + dw && cy >= dy && cy <= dy + dh
        });
        if on_screen {
            return (f64::from(x), f64::from(y));
        }
    }
    let primary = displays.iter().find(|d| d.primary).or_else(|| displays.first());
    if let Some(d) = primary {
        let scale = if d.scale.is_finite() && d.scale > 0.0 { d.scale } else { 1.0 };
        let ((wx, wy), (ww, wh)) = d.work_area();
        let right = (f64::from(wx) + f64::from(ww)) / scale;
        let bottom = (f64::from(wy) + f64::from(wh)) / scale;
        return (
            right - f64::from(w) - f64::from(EDGE_MARGIN),
            bottom - f64::from(h),
        );
    }
    (f64::from(EDGE_MARGIN), f64::from(EDGE_MARGIN))
}

/// Callbacks wired by `apps/desktop` so the desktop pet window can save its position and bring
/// the main app window forward without depending on `apps/desktop` types.
#[derive(Clone)]
pub struct DesktopCallbacks {
    pub save_window: Arc<dyn Fn(f32, f32) + Send + Sync>,
    pub show_main: Arc<dyn Fn() + Send + Sync>,
}

struct SharedBridge {
    overall_mood: Mood,
    reduced_motion: bool,
    callbacks: Option<DesktopCallbacks>,
    window_handle: Option<WindowHandle>,
    app_handle: Option<AppHandle<DesktopPetApp>>,
}

static BRIDGE: Mutex<SharedBridge> = Mutex::new(SharedBridge {
    overall_mood: Mood::Calm,
    reduced_motion: false,
    callbacks: None,
    window_handle: None,
    app_handle: None,
});

/// Installs process-wide callbacks for the floating desktop pet window.
pub fn configure_callbacks(callbacks: DesktopCallbacks) {
    let mut b = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
    b.callbacks = Some(callbacks);
}

/// Closes the floating desktop pet window if it is currently open (call on app quit / last
/// window close so the process exits cleanly).
pub fn close_desktop_window() {
    let handle = {
        let mut b = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
        b.app_handle = None;
        b.window_handle.take()
    };
    if let Some(h) = handle {
        h.close();
    }
}

/// Synchronizes the singleton floating desktop pet window with the host's current mode, overall
/// mood, and reduced-motion preference.
pub(crate) fn sync_from_host(host: &mut dyn PetHost, mode: PetMode, reduced: bool) {
    if !supports_desktop_pet() {
        return;
    }
    let want_open = mode == PetMode::Desktop;
    if !want_open {
        close_desktop_window();
        return;
    }

    let overall_mood = host.pet_overall_mood();
    let (needs_open, app_to_wake) = {
        let mut b = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
        let alive = b.window_handle.as_ref().is_some_and(|h| !h.is_closed());
        if !alive {
            b.window_handle = None;
            b.app_handle = None;
        }
        let changed = b.overall_mood != overall_mood || b.reduced_motion != reduced;
        b.overall_mood = overall_mood;
        b.reduced_motion = reduced;
        (!alive, (alive && changed).then(|| b.app_handle.clone()).flatten())
    };

    if let Some(app) = app_to_wake {
        app.wake();
    }
    if needs_open {
        let saved = host.pet_state().window_pos;
        let displays = host.pet_displays();
        let initial_pos = place_window(saved, &displays);
        open_desktop_window(initial_pos, overall_mood, reduced);
    }
}

struct DragSession {
    start_local: Point2,
    grab_px: (i32, i32),
    moved: bool,
}

struct DesktopPetApp {
    mind: Mind,
    reduced_motion: bool,
    grip: Option<DragSession>,
    last_tap: Option<Instant>,
    last_step_at: Option<Instant>,
    last_act: Option<crate::scenes::Act>,
    window: Arc<Mutex<Option<WindowHandle>>>,
}

impl Default for DesktopPetApp {
    fn default() -> Self {
        Self::new(Mood::Calm, false, Arc::new(Mutex::new(None)))
    }
}

impl DesktopPetApp {
    fn new(initial_mood: Mood, reduced_motion: bool, window: Arc<Mutex<Option<WindowHandle>>>) -> Self {
        let now = Instant::now();
        let mut mind = Mind::new(now, any_turn());
        mind.watch(None, initial_mood, 0, now);
        Self {
            mind,
            reduced_motion,
            grip: None,
            last_tap: None,
            last_step_at: None,
            last_act: None,
            window,
        }
    }

    fn body(&self) -> Body {
        if self.grip.as_ref().is_some_and(|g| g.moved) { Body::Held } else { Body::Still }
    }

    fn handle_tap(&mut self, now: Instant) -> bool {
        let twice = self
            .last_tap
            .replace(now)
            .is_some_and(|last| now.duration_since(last) < DOUBLE_TAP);
        if twice || self.mind.mood() == Mood::Waiting {
            self.last_tap = None;
            let show_main = BRIDGE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .callbacks
                .as_ref()
                .map(|c| c.show_main.clone());
            if let Some(show) = show_main {
                show();
            }
            false
        } else {
            self.mind.greet(now);
            true
        }
    }
}

fn poll_desktop(s: &mut DesktopPetApp, _t: f64, tx: &mut Tx) -> bool {
    let (mood, reduced) = {
        let b = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
        (b.overall_mood, b.reduced_motion)
    };
    let now = Instant::now();
    let now_ms = tx.unix_ms();
    let mood_changed = s.mind.mood() != mood;
    let reduced_changed = s.reduced_motion != reduced;
    s.reduced_motion = reduced;
    if mood_changed {
        s.mind.watch(None, mood, 0, now);
    }

    let shown = s.mind.show(s.body(), now, now_ms);
    let act_changed = s.last_act != Some(shown.act);
    let pause_elapsed = !reduced
        && s.last_step_at
            .is_none_or(|prev| now.duration_since(prev) >= shown.pause());

    s.last_act = Some(shown.act);
    if reduced {
        tx.cancel_wake(DESKTOP_WAKE_KEY);
    } else {
        tx.wake_after_key(DESKTOP_WAKE_KEY, shown.pause());
    }

    if mood_changed || reduced_changed || act_changed || pause_elapsed {
        s.last_step_at = Some(now);
        true
    } else {
        false
    }
}

fn view_desktop(s: &DesktopPetApp, cx: &mut Cx<DesktopPetApp>) -> El {
    let scale = cx.env().scale.max(1.0);
    let (w, h) = desktop_window_size();
    let u = unit_fit(DESKTOP_UNIT, scale);
    let feet = [w * 0.5, h - u * CANVAS_ROOM.2];
    let now = Instant::now();
    let shown = s.mind.current_shown(now);
    let elapsed = if s.reduced_motion { Duration::ZERO } else { shown.elapsed };
    let shape = shown.scene().to_shape(elapsed, feet, [w, h], u, scale, false);

    let body_w = u * BODY.0 * 2.0;
    let body_h = u * BODY.1;
    let body_left = feet[0] - body_w * 0.5;
    let body_top = feet[1] - body_h;
    let held = s.grip.as_ref().is_some_and(|g| g.moved);

    let visual = canvas(shape)
        .key("desktop-pet-canvas")
        .absolute(0.0, 0.0)
        .size(w, h)
        .inert()
        .a11y_hidden();

    let hitbox = el()
        .key("desktop-pet-hitbox")
        .absolute(body_left, body_top)
        .size(body_w, body_h)
        .cursor(if held { Cursor::Grabbing } else { Cursor::Grab })
        .preserve_focus_on_press(true)
        .focusable(false)
        .touch_drags_at_once()
        .on_drag(move |s: &mut DesktopPetApp, d: &mut Drag, tx: &mut Tx| {
            handle_desktop_drag(s, d, body_left, body_top, tx);
        });

    el().key("desktop-pet-root")
        .size(w, h)
        .child(visual)
        .child(hitbox)
}

fn handle_desktop_drag(
    s: &mut DesktopPetApp,
    d: &mut Drag,
    body_left: f32,
    body_top: f32,
    tx: &mut Tx,
) {
    let now = Instant::now();
    let now_ms = tx.unix_ms();
    s.mind.stir(now);
    let local_pt = Point2::new(body_left + d.x, body_top + d.y);
    let win = s.window.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let scale = win.as_ref().and_then(WindowHandle::scale).unwrap_or(1.0) as f32;

    match d.phase {
        Phase::Down => {
            let grab_px = (
                (local_pt.x * scale).round() as i32,
                (local_pt.y * scale).round() as i32,
            );
            s.grip = Some(DragSession { start_local: local_pt, grab_px, moved: false });
            tx.live_only();
        }
        Phase::Move => {
            let Some(grip) = s.grip.as_mut() else {
                tx.live_only();
                return;
            };
            let was_moved = grip.moved;
            if !grip.moved && is_far(local_pt, grip.start_local) {
                grip.moved = true;
            }
            if grip.moved {
                if let (Some(screen), Some(handle)) = (d.screen_point(), win.as_ref()) {
                    handle.set_position((screen.0 - grip.grab_px.0, screen.1 - grip.grab_px.1));
                }
                if !was_moved {
                    let shown = s.mind.show(Body::Held, now, now_ms);
                    s.last_act = Some(shown.act);
                    s.last_step_at = Some(now);
                    if !s.reduced_motion {
                        tx.wake_after_key(DESKTOP_WAKE_KEY, shown.pause());
                    }
                    tx.instant();
                } else {
                    tx.live_only();
                }
            } else {
                tx.live_only();
            }
        }
        Phase::Up => {
            let Some(grip) = s.grip.take() else {
                tx.live_only();
                return;
            };
            if grip.moved {
                if let Some(placement) = win.as_ref().and_then(WindowHandle::placement) {
                    let p_scale = if placement.scale.is_finite() && placement.scale > 0.0 {
                        placement.scale
                    } else {
                        1.0
                    };
                    let lx = (f64::from(placement.position.0) / p_scale) as f32;
                    let ly = (f64::from(placement.position.1) / p_scale) as f32;
                    let save = BRIDGE
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .callbacks
                        .as_ref()
                        .map(|c| c.save_window.clone());
                    if let Some(save) = save {
                        save(lx, ly);
                    }
                }
                let shown = s.mind.show(Body::Still, now, now_ms);
                s.last_act = Some(shown.act);
                s.last_step_at = Some(now);
                if !s.reduced_motion {
                    tx.wake_after_key(DESKTOP_WAKE_KEY, shown.pause());
                }
            } else if !d.cancelled() {
                if s.handle_tap(now) {
                    let shown = s.mind.show(Body::Still, now, now_ms);
                    s.last_act = Some(shown.act);
                    s.last_step_at = Some(now);
                    if !s.reduced_motion {
                        tx.wake_after_key(DESKTOP_WAKE_KEY, shown.pause());
                    }
                } else {
                    tx.live_only();
                }
            } else {
                tx.live_only();
            }
        }
    }
}

fn open_desktop_window(initial_pos: (f64, f64), initial_mood: Mood, reduced_motion: bool) {
    let size = desktop_window_size();
    let window_slot: Arc<Mutex<Option<WindowHandle>>> = Arc::new(Mutex::new(None));
    let init_slot = window_slot.clone();
    let app_spec = AppSpec {
        poll: Some(poll_desktop),
        ..AppSpec::new("Clawd", size, DesktopPetApp::default, view_desktop)
    };
    let rune_app = rune::App::new(app_spec)
        .init(move || DesktopPetApp::new(initial_mood, reduced_motion, init_slot))
        .chrome(Chrome {
            full_size_content: true,
            traffic_lights: None,
            drag_regions: false,
        })
        .on_close(|_, _| {
            let mut b = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
            b.window_handle = None;
            b.app_handle = None;
        });
    let app_handle = rune_app.handle();

    let mut options = WindowOptions::default()
        .transparent(true)
        .borderless(true)
        .always_on_top(true)
        .resizable(false)
        .min_size((0.0, 0.0))
        .windows(|w: WindowsWindowOptions| w.no_activate(true).tool_window(true))
        .macos(|m: MacWindowOptions| {
            m.nonactivating_panel(true)
                .key_policy(KeyPolicy::None)
                .shadow(false)
        })
        .linux(|l: LinuxWindowOptions| l.skip_taskbar(true));
    options.click_through = false;

    let created_slot = window_slot.clone();
    let spec = WindowSpec::from_app("clawd-pet", rune_app)
        .options(options)
        .inactive()
        .logical_position(initial_pos)
        .frame_latency(1)
        .on_created(move |native| {
            *created_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(native);
        });

    let handle = rune::open_window(spec);
    *window_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle.clone());
    let mut b = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
    b.window_handle = Some(handle);
    b.app_handle = Some(app_handle);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_display(x: i32, y: i32, w: u32, h: u32, scale: f64, primary: bool) -> Display {
        Display { id: None, name: None, position: (x, y), size: (w, h), scale, primary }
    }

    #[test]
    fn restores_saved_position_when_visible_and_falls_back_to_corner() {
        let displays = [test_display(0, 0, 1920, 1080, 1.0, true)];
        let (w, h) = desktop_window_size();
        assert_eq!(place_window(Some((300.0, 200.0)), &displays), (300.0, 200.0));
        assert_eq!(
            place_window(Some((5000.0, 200.0)), &displays),
            (1920.0 - f64::from(w) - f64::from(EDGE_MARGIN), 1080.0 - f64::from(h))
        );
        assert_eq!(
            place_window(None, &displays),
            (1920.0 - f64::from(w) - f64::from(EDGE_MARGIN), 1080.0 - f64::from(h))
        );
    }

    #[test]
    fn double_tap_or_waiting_tap_activates_main_window() {
        let now = Instant::now();
        let mut pet = DesktopPetApp::new(Mood::Calm, false, Arc::new(Mutex::new(None)));
        assert!(pet.handle_tap(now), "first tap greets");
        assert!(
            !pet.handle_tap(now + Duration::from_millis(150)),
            "second tap within double-tap window activates main window"
        );
        pet.mind.watch(None, Mood::Waiting, 0, now + Duration::from_secs(2));
        assert!(
            !pet.handle_tap(now + Duration::from_secs(2)),
            "single tap while waiting activates main window"
        );
    }
}

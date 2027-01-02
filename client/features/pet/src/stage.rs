//! In-app positioning, walking, dragging, snap-back, and persistence state for Clawd.

use std::cell::Cell;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::mind::{Body, Mind, Mood, Shown};

/// Size of one pixel of the scenes inside the main window.
pub const UNIT: f32 = 5.0;
/// Size of one pixel of the scenes in narrow/phone viewports.
pub const UNIT_PHONE: f32 = 4.0;
/// The part of a scene that the body fills: from the middle to each side, and above the ground.
pub const BODY: (f32, f32) = (7.5, 10.0);
/// How far most scenes reach to the right of the body, where the pet holds its things.
pub const REACH: f32 = 20.0;
/// Canvas extent above and below the feet in scene pixels (matches the desktop window room).
pub const CANVAS_ROOM: (f32, f32, f32) = (19.0, 26.0, 2.0);
/// Between the pet and the end of what it stands on.
pub const MARGIN: f32 = 12.0;
/// How near to the top of the reply box it has to be let go to climb on it again.
pub const SNAP: f32 = 44.0;
/// How high it can go at the side of a narrow viewport, as a share of the pane.
pub const HIGHEST: f32 = 0.25;
/// A press that moves less than this is a tap, and a way this short needs no walk.
pub const SLOP: f32 = 4.0;

/// Whether the current platform supports a transparent, always-on-top, non-focus-stealing desktop
/// pet window.
///
/// - **Windows**: `WS_EX_NOACTIVATE` + `WS_EX_TOOLWINDOW` + `transparent` + `always_on_top`.
/// - **macOS**: non-activating `NSPanel` with `KeyPolicy::None` + `transparent` + `always_on_top`.
/// - **Linux / wasm32**: `WindowSpec` has no non-activating toplevel flag (`LinuxWindowOptions`
///   exposes only `skip_taskbar`), so desktop mode is disabled rather than risking focus theft.
pub const fn supports_desktop_pet() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PetMode {
    Off,
    #[default]
    InApp,
    Desktop,
}

impl PetMode {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::InApp => "inApp",
            Self::Desktop => "desktop",
        }
    }

    pub fn from_id(id: &str) -> Self {
        [Self::Off, Self::Desktop]
            .into_iter()
            .find(|mode| mode.id() == id)
            .unwrap_or_default()
    }

    /// Resolves the effective runtime mode on this platform (falling back from `Desktop` to
    /// `InApp` when non-focus-stealing floating windows are unavailable).
    pub const fn effective(self) -> Self {
        match self {
            Self::Desktop if !supports_desktop_pet() => Self::InApp,
            other => other,
        }
    }
}

/// Where the user wants the pet inside the app.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    /// At the end of the reply box.
    #[default]
    Home,
    /// On the reply box, at this share of its width.
    Composer(f32),
    /// At a side of a narrow viewport, as shares of the conversation pane.
    Free(f32, f32),
}

impl Place {
    /// Constrains the place so the pet never covers message text.
    pub fn allowed(self, narrow: bool) -> Self {
        match self {
            Self::Free(x, y) if narrow => Self::Free(x.clamp(0.0, 1.0).round(), y.max(HIGHEST)),
            Self::Free(x, _) => Self::Composer(x.clamp(0.0, 1.0)),
            place => place,
        }
    }
}

/// Persisted pet placement state (`opencode.global.dat` / `"rune.pet"`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PetPreferences {
    pub mode: PetMode,
    pub place: Place,
    /// Top-left corner of the floating desktop window in logical desktop points.
    pub window: Option<(f32, f32)>,
}

impl PetPreferences {
    pub const fn effective_mode(&self) -> PetMode {
        self.mode.effective()
    }
}

/// 2D point in logical window points.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point2 {
    pub x: f32,
    pub y: f32,
}

impl Point2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Axis-aligned rectangle `[x, y, width, height]` in logical window points.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn from_array(r: [f32; 4]) -> Self {
        Self { x: r[0], y: r[1], w: r[2], h: r[3] }
    }

    pub const fn left(self) -> f32 {
        self.x
    }

    pub const fn top(self) -> f32 {
        self.y
    }

    pub const fn right(self) -> f32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.w.is_finite()
            && self.h.is_finite()
            && self.w > 0.0
            && self.h > 0.0
    }
}

/// What the pet stands on in this frame. A change makes it walk there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spot {
    OnComposer,
    Composer(f32),
    Free(f32, f32),
}

impl Spot {
    pub fn from_place(place: Place, narrow: bool) -> Self {
        match place.allowed(narrow) {
            Place::Home => Self::OnComposer,
            Place::Composer(share) => Self::Composer(share),
            Place::Free(x, y) => Self::Free(x, y),
        }
    }
}

/// The curve everything that moves follows (`--ios-spring`): `cubic-bezier(.32, .72, 0, 1)`.
pub fn curve(time: f32) -> f32 {
    let time = time.clamp(0.0, 1.0);
    let axis = |a: f32, b: f32, s: f32| {
        let rest = 1.0 - s;
        3.0 * rest * rest * s * a + 3.0 * rest * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..16 {
        let middle = (low + high) / 2.0;
        if axis(0.32, 0.0, middle) < time {
            low = middle;
        } else {
            high = middle;
        }
    }
    if time == 1.0 { 1.0 } else { axis(0.72, 1.0, (low + high) / 2.0) }
}

/// A pointer gesture holding the pet.
#[derive(Debug, Clone, Copy)]
pub struct Grip {
    pub start: Point2,
    /// From the feet (in window points) to the pointer.
    pub offset: Point2,
    pub moved: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Walk {
    from: Point2,
    start: Instant,
    time: Duration,
}

impl Walk {
    pub fn new(from: Point2, to: Point2, now: Instant) -> Self {
        let way = (to.x - from.x).hypot(to.y - from.y);
        Self {
            from,
            start: now,
            time: Duration::from_secs_f32((way / 420.0).clamp(0.25, 1.1)),
        }
    }

    /// Where it is on the way to `to`, or `None` once it is there.
    pub fn at(&self, to: Point2, now: Instant) -> Option<Point2> {
        let time = now.duration_since(self.start).as_secs_f32() / self.time.as_secs_f32();
        (time < 1.0).then(|| {
            // Steady feet, while the height follows the reply box as it moves.
            Point2::new(
                self.from.x + (to.x - self.from.x) * time,
                self.from.y + (to.y - self.from.y) * curve(time),
            )
        })
    }
}

pub fn is_far(a: Point2, b: Point2) -> bool {
    (a.x - b.x).hypot(a.y - b.y) > SLOP
}

/// A number that differs from start to start.
pub fn any_turn() -> usize {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as usize)
}

/// Where the feet go, relative to `pane`'s top-left. Both rects are in window points.
pub fn target(spot: Spot, pane: Rect, composer: Rect, half: f32, height: f32) -> Point2 {
    let end = composer.right() - MARGIN - half;
    let feet = match spot {
        Spot::OnComposer => Point2::new(end, composer.top()),
        Spot::Composer(share) => {
            let first = composer.left() + half;
            Point2::new(
                (composer.left() + composer.w * share).min(composer.right() - half).max(first),
                composer.top(),
            )
        }
        Spot::Free(x, y) => Point2::new(pane.x + pane.w * x, pane.y + pane.h * y),
    };
    let inside = |at: f32, low: f32, high: f32| {
        if low <= high { at.clamp(low, high) } else { low }
    };
    Point2::new(
        inside(feet.x, pane.left() + half, pane.right() - half) - pane.left(),
        inside(feet.y, pane.top() + height, pane.bottom()) - pane.top(),
    )
}

/// The place for a pet let go with its feet at `feet` (in window points).
/// Only a narrow viewport has places at its sides; wide viewports always snap back onto the
/// composer.
pub fn dropped(feet: Point2, pane: Rect, composer: Rect, narrow: bool) -> Place {
    let over = feet.x >= composer.left() && feet.x <= composer.right();
    if !narrow || (over && feet.y > composer.top() - SNAP) {
        let share = if composer.w > 0.0 {
            ((feet.x - composer.left()) / composer.w).clamp(0.0, 1.0)
        } else {
            1.0
        };
        return Place::Composer(share);
    }
    let x = if pane.w > 0.0 { (feet.x - pane.left()) / pane.w } else { 0.0 };
    let y = if pane.h > 0.0 { (feet.y - pane.top()) / pane.h } else { HIGHEST };
    Place::Free(x, y)
}

/// Outcome of handling one pointer phase on the in-app pet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragOutcome {
    None,
    Updated,
    Greeted,
    Dropped(Place),
}

/// What lasts from frame to frame. Positions of the feet are measured from the top-left of the
/// conversation/draft pane.
pub struct Stage {
    pub mind: Mind,
    pub spot: Option<Spot>,
    pub feet: Point2,
    pub walk: Option<Walk>,
    pub grip: Option<Grip>,
    pub left: bool,
}

impl Stage {
    pub fn new(now: Instant, turn: usize) -> Self {
        Self {
            mind: Mind::new(now, turn),
            spot: None,
            feet: Point2::default(),
            walk: None,
            grip: None,
            left: false,
        }
    }

    pub fn body(&self) -> Body {
        match (&self.grip, &self.walk) {
            (Some(grip), _) if grip.moved => Body::Held,
            (_, Some(_)) => Body::Walking,
            _ => Body::Still,
        }
    }

    pub fn is_held(&self) -> bool {
        self.grip.as_ref().is_some_and(|grip| grip.moved)
    }

    /// Moves towards `to` and returns where the feet are now (relative to `pane`).
    pub fn step(&mut self, spot: Spot, to: Point2, still: bool, now: Instant) -> Point2 {
        let before = self.spot.replace(spot);
        if self.is_held() {
            return self.feet;
        }
        // Without a change it follows at once, as when the window or the reply box gets another size.
        if before.is_some_and(|before| before != spot) && !still && is_far(self.feet, to) {
            self.left = to.x < self.feet.x;
            self.walk = Some(Walk::new(self.feet, to, now));
        }
        let on_the_way = self.walk.as_ref().filter(|_| !still).and_then(|walk| walk.at(to, now));
        if on_the_way.is_none() {
            self.walk = None;
        }
        self.feet = on_the_way.unwrap_or(to);
        self.feet
    }

    /// Returns when the next redraw should be scheduled, or `None` when the pet must stay idle
    /// to avoid wasting power (under Reduce Motion, or while resting in an unfocused window).
    pub fn next_wake(&self, shown: &Shown, still: bool, window_focused: bool) -> Option<Duration> {
        if still {
            return None;
        }
        if self.walk.is_some() {
            return Some(Duration::from_millis(16));
        }
        if window_focused || !self.mind.is_resting() {
            return Some(shown.pause());
        }
        None
    }

    /// Processes a drag lifecycle phase on the in-app pet hitbox.
    pub fn handle_drag(
        &mut self,
        phase: rune::Phase,
        window_pt: Point2,
        cancelled: bool,
        pane: Rect,
        composer: Rect,
        narrow: bool,
        now: Instant,
    ) -> DragOutcome {
        self.mind.stir(now);
        match phase {
            rune::Phase::Down => {
                let feet_win = Point2::new(pane.x + self.feet.x, pane.y + self.feet.y);
                self.grip = Some(Grip {
                    start: window_pt,
                    offset: Point2::new(window_pt.x - feet_win.x, window_pt.y - feet_win.y),
                    moved: false,
                });
                DragOutcome::None
            }
            rune::Phase::Move => {
                let Some(grip) = self.grip.as_mut() else {
                    return DragOutcome::None;
                };
                if !grip.moved && is_far(window_pt, grip.start) {
                    grip.moved = true;
                }
                if grip.moved {
                    let at_x = window_pt.x - grip.offset.x - pane.x;
                    let at_y = window_pt.y - grip.offset.y - pane.y;
                    self.feet = Point2::new(at_x.clamp(0.0, pane.w), at_y.clamp(0.0, pane.h));
                    self.walk = None;
                    return DragOutcome::Updated;
                }
                DragOutcome::None
            }
            rune::Phase::Up => {
                let Some(grip) = self.grip.take() else {
                    return DragOutcome::None;
                };
                if !grip.moved {
                    if !cancelled {
                        self.mind.greet(now);
                        return DragOutcome::Greeted;
                    }
                    return DragOutcome::None;
                }
                let feet_win = Point2::new(pane.x + self.feet.x, pane.y + self.feet.y);
                let place = dropped(feet_win, pane, composer, narrow);
                // The same place again would not count as a change, and it has to settle there too.
                self.spot = Some(Spot::Free(f32::NAN, f32::NAN));
                DragOutcome::Dropped(place)
            }
        }
    }
}

/// Per-window kernel slot state for Clawd.
pub struct PetState {
    pub stage: Stage,
    pub place: Place,
    pub window_pos: Option<(f32, f32)>,
    pub loaded: bool,
    pub last_pane: Cell<Option<Rect>>,
    pub last_composer: Cell<Option<Rect>>,
    pub last_step_at: Option<Instant>,
    pub last_act: Option<crate::scenes::Act>,
    pub last_mood: Mood,
    pub last_reduced: bool,
    pub last_focused: bool,
    pub frame_gen: u64,
}

impl Default for PetState {
    fn default() -> Self {
        Self {
            stage: Stage::new(Instant::now(), any_turn()),
            place: Place::default(),
            window_pos: None,
            loaded: false,
            last_pane: Cell::new(None),
            last_composer: Cell::new(None),
            last_step_at: None,
            last_act: None,
            last_mood: Mood::Calm,
            last_reduced: false,
            last_focused: true,
            frame_gen: 0,
        }
    }
}

impl PetState {
    pub fn current_shown(&self, now: Instant) -> Shown {
        self.stage.mind.current_shown(now)
    }

    pub fn load_from_json(&mut self, value: Option<serde_json::Value>) {
        if let Some(v) = value
            && let Ok(prefs) = serde_json::from_value::<PetPreferences>(v)
        {
            self.place = prefs.place;
            self.window_pos = prefs.window;
        }
        self.loaded = true;
    }

    pub fn to_json(&self, mode: PetMode) -> serde_json::Value {
        serde_json::to_value(PetPreferences {
            mode,
            place: self.place,
            window: self.window_pos,
        })
        .unwrap_or_else(|_| serde_json::json!({}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mind::Job;
    use crate::scenes::Act;

    fn area(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    const HALF: f32 = 40.0;
    const HEIGHT: f32 = 50.0;

    #[test]
    fn stands_on_the_reply_box() {
        let (pane, composer) = (area(300.0, 0.0, 1200.0, 900.0), area(540.0, 780.0, 720.0, 100.0));
        assert_eq!(target(Spot::OnComposer, pane, composer, HALF, HEIGHT), Point2::new(908.0, 780.0));
        assert_eq!(target(Spot::Composer(0.5), pane, composer, HALF, HEIGHT), Point2::new(600.0, 780.0));
    }

    #[test]
    fn stays_inside_when_the_window_gets_smaller() {
        let (pane, composer) = (area(0.0, 0.0, 390.0, 700.0), area(12.0, 640.0, 366.0, 50.0));
        assert_eq!(target(Spot::Free(1.0, 0.0), pane, composer, HALF, HEIGHT), Point2::new(350.0, 50.0));
        assert_eq!(target(Spot::Composer(0.0), pane, composer, HALF, HEIGHT).x, 52.0);
    }

    #[test]
    fn climbs_on_the_reply_box_when_let_go_near_it() {
        let (pane, composer) = (area(0.0, 0.0, 400.0, 800.0), area(20.0, 700.0, 360.0, 60.0));
        assert_eq!(dropped(Point2::new(200.0, 670.0), pane, composer, true), Place::Composer(0.5));
        assert_eq!(dropped(Point2::new(200.0, 740.0), pane, composer, true), Place::Composer(0.5));
        assert_eq!(dropped(Point2::new(200.0, 400.0), pane, composer, true), Place::Free(0.5, 0.5));
        assert_eq!(dropped(Point2::new(200.0, 400.0), pane, composer, false), Place::Composer(0.5));
    }

    #[test]
    fn it_stays_on_the_reply_box_or_at_a_side_of_a_phone() {
        assert_eq!(Place::Free(0.4, 0.5).allowed(true), Place::Free(0.0, 0.5));
        assert_eq!(Place::Free(0.6, 0.0).allowed(true), Place::Free(1.0, HIGHEST));
        assert_eq!(Place::Composer(0.3).allowed(true), Place::Composer(0.3));
        assert_eq!(Place::Home.allowed(true), Place::Home);
        assert_eq!(Place::Free(0.4, 0.5).allowed(false), Place::Composer(0.4));
    }

    #[test]
    fn walks_to_another_spot_but_follows_the_same_one_at_once() {
        let now = Instant::now();
        let mut stage = Stage::new(now, 0);
        let (a, b) = (Point2::new(0.0, 100.0), Point2::new(210.0, 100.0));
        assert_eq!(stage.step(Spot::OnComposer, a, false, now), a);
        assert_eq!(stage.step(Spot::OnComposer, b, false, now), b);
        assert_eq!(stage.step(Spot::Composer(0.5), a, false, now), b);
        assert!(stage.left);
        let middle = stage.step(Spot::Composer(0.5), a, false, now + Duration::from_millis(250));
        assert!(middle.x > a.x && middle.x < b.x);
        assert_eq!(stage.step(Spot::Composer(0.5), a, false, now + Duration::from_secs(2)), a);
        assert!(stage.walk.is_none());
        assert_eq!(stage.step(Spot::OnComposer, b, true, now), b, "no walking with reduced motion");
    }

    #[test]
    fn preferences_survive_a_restart_and_older_files() {
        let saved = PetPreferences {
            mode: PetMode::Desktop,
            place: Place::Free(0.2, 0.4),
            window: Some((10.0, 20.0)),
        };
        let text = serde_json::to_string(&saved).unwrap();
        assert_eq!(serde_json::from_str::<PetPreferences>(&text).unwrap(), saved);
        assert_eq!(serde_json::from_str::<PetPreferences>("{}").unwrap(), PetPreferences::default());
        for mode in [PetMode::Off, PetMode::InApp, PetMode::Desktop] {
            assert_eq!(PetMode::from_id(mode.id()), mode);
        }
    }

    #[test]
    fn idle_redraw_gating_respects_reduced_motion_and_focus() {
        let now = Instant::now();
        let mut stage = Stage::new(now, 0);
        let idle = stage.mind.show_on(Body::Still, now, (6, 15));
        assert_eq!(stage.next_wake(&idle, true, true), None, "no wake under reduced motion");
        assert_eq!(stage.next_wake(&idle, false, false), None, "no wake while resting unfocused");
        assert_eq!(
            stage.next_wake(&idle, false, true),
            Some(Duration::from_millis(125)),
            "calm cadence while focused"
        );

        stage.mind.watch(Some("s"), Mood::Busy(Job::Run), 0, now);
        let busy = stage.mind.show_on(Body::Still, now, (6, 15));
        assert_eq!(
            stage.next_wake(&busy, false, false),
            Some(Duration::from_millis(50)),
            "busy stays alive even unfocused"
        );
        assert_eq!(stage.next_wake(&busy, true, false), None, "reduced motion still pauses busy");
    }

    #[test]
    fn tap_greets_and_drag_snaps_back_onto_composer() {
        let now = Instant::now();
        let mut stage = Stage::new(now, 0);
        let pane = area(0.0, 0.0, 800.0, 600.0);
        let composer = area(100.0, 500.0, 600.0, 80.0);
        stage.feet = Point2::new(400.0, 500.0);

        // Tap (movement within SLOP) triggers greet.
        assert_eq!(
            stage.handle_drag(rune::Phase::Down, Point2::new(400.0, 480.0), false, pane, composer, false, now),
            DragOutcome::None
        );
        assert_eq!(
            stage.handle_drag(rune::Phase::Move, Point2::new(402.0, 481.0), false, pane, composer, false, now),
            DragOutcome::None
        );
        assert_eq!(
            stage.handle_drag(rune::Phase::Up, Point2::new(402.0, 481.0), false, pane, composer, false, now),
            DragOutcome::Greeted
        );
        assert_eq!(stage.mind.show_on(Body::Still, now, (6, 15)).act, Act::Greet);

        // Drag past SLOP switches to Held and drops onto composer share.
        let later = now + Duration::from_secs(5);
        stage.handle_drag(rune::Phase::Down, Point2::new(400.0, 480.0), false, pane, composer, false, later);
        assert_eq!(
            stage.handle_drag(rune::Phase::Move, Point2::new(250.0, 300.0), false, pane, composer, false, later),
            DragOutcome::Updated
        );
        assert_eq!(stage.body(), Body::Held);
        assert_eq!(
            stage.handle_drag(rune::Phase::Up, Point2::new(250.0, 300.0), false, pane, composer, false, later),
            DragOutcome::Dropped(Place::Composer(0.25))
        );
    }

    #[test]
    fn spring_curve_starts_at_zero_and_ends_at_one() {
        assert_eq!(curve(0.0), 0.0);
        assert_eq!(curve(1.0), 1.0);
        let mid = curve(0.5);
        assert!(mid > 0.5 && mid < 1.0, "ease-out curve leads linear: {mid}");
    }
}

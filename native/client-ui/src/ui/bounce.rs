//! Lets a list follow the finger past its first and last row, and springs it back.
//! GPUI stops at the ends and leaves this to the container.

use crate::platform::{Haptic, feel};
use crate::theme::ThemeTokens;
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, Entity, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, LayoutId,
    ListState, Pixels, ScrollEvent, ScrollHandle, ScrollSource, Stateful, StyleRefinement, TouchPhase, Window, canvas, div,
    point, prelude::*, px,
};
use crate::ui::controls::slide_to;
use crate::ui::parts::loader;
use crate::ui::scroll::{TimelineMotion, Wheel};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// How quickly the spring returns, per second. It settles in about half a second.
const STIFFNESS: f32 = 13.0;
/// Share of the finger's movement the content follows at first; it gets heavier further out.
const FOLLOW: f32 = 0.55;
const MAX_SPEED: f32 = 3000.0;
/// How far the content has to be pulled down to load it again, and where it waits meanwhile.
const REFRESH_AT: f32 = 68.0;
const REFRESH_ROOM: f32 = 50.0;

/// What is scrolled, to know when it is at an end.
#[derive(Clone)]
pub enum Scrolled {
    List(ListState, Rc<RefCell<TimelineMotion>>),
    Area(ScrollHandle),
}

impl Scrolled {
    /// Whether it is at the top, and at the bottom.
    fn ends(&self) -> (bool, bool) {
        let (offset, max) = match self {
            Self::List(list, _) => (list.scroll_px_offset_for_scrollbar().y, list.max_offset_for_scrollbar().y),
            Self::Area(area) => (area.offset().y, area.max_offset().y),
        };
        (offset > px(-0.5), -offset > max - px(0.5))
    }

    /// Whether there is more than fits.
    fn scrolls(&self) -> bool {
        match self {
            Self::List(list, _) => list.max_offset_for_scrollbar().y > px(0.0),
            Self::Area(area) => area.max_offset().y > px(0.0),
        }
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
    wheel: Wheel,
    pull: Pull,
    finger_down: bool,
    /// This fling has already hit the end.
    spent: bool,
    last_step: Option<Instant>,
    /// Pulled far enough to load again when let go.
    armed: bool,
}

impl Bounce {
    /// Follows a pull that can load the content again: whether it was just pulled far enough, and
    /// whether it was let go there. Call it before the step.
    fn pull_to_refresh(&mut self, delta: f32, phase: TouchPhase, height: f32) -> (bool, bool) {
        let Pull::Held(raw) = self.pull else {
            self.armed = false;
            return (false, false);
        };
        let was = self.armed;
        self.armed = stretch(raw + delta, height) >= REFRESH_AT;
        let let_go = phase == TouchPhase::Ended && self.armed;
        self.armed &= !matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled);
        (self.armed && !was, let_go)
    }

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
pub fn bouncy(id: impl Into<ElementId>, scrolled: Scrolled, child: impl IntoElement) -> Bouncy {
    Bouncy { id: id.into(), scrolled: Some(scrolled), child: Child::Any(child.into_any_element()), refresh: None }
}

/// The same for an area that scrolls by itself and has no handle yet.
pub fn bouncy_area(id: impl Into<ElementId>, area: Stateful<gpui::Div>) -> Bouncy {
    Bouncy { id: id.into(), scrolled: None, child: Child::Area(area), refresh: None }
}

/// For a menu, card or box: only what is in it moves, and only when there is more than fits.
/// Style `shell` first; what is added afterwards bounces.
pub fn bouncy_box(id: impl Into<ElementId>, shell: Stateful<gpui::Div>) -> BouncyBox {
    BouncyBox { id: id.into(), shell, scroll: None, children: Vec::new() }
}

type Area = Rc<(Hitbox, Scrolled)>;

thread_local! {
    /// What scrolls by itself, outer areas before the ones inside. Each lives as long as its frame.
    static AREAS: RefCell<Vec<Weak<(Hitbox, Scrolled)>>> = const { RefCell::new(Vec::new()) };
}

/// Call this while painting, before the content of the area.
fn add_area(hitbox: Hitbox, scrolled: Scrolled) -> Area {
    let area = Rc::new((hitbox, scrolled));
    AREAS.with_borrow_mut(|areas| {
        areas.retain(|area| area.strong_count() > 0);
        areas.push(Rc::downgrade(&area));
    });
    area
}

/// Whether a scroll here belongs to an area inside this one, which has something to scroll.
fn inner_takes(outer: &Area, window: &Window) -> bool {
    AREAS.with_borrow(|areas| {
        let mut areas = areas.iter().filter_map(Weak::upgrade).skip_while(|area| !Rc::ptr_eq(area, outer)).skip(1);
        areas.any(|area| area.1.scrolls() && area.0.should_handle_scroll(window))
    })
}

/// Put this before the content of an area with its own scrolling, in a relative parent. What is
/// around it then stays still while it scrolls, also at its ends (`overscroll-behavior: contain`).
pub fn contain_scroll(area: ScrollHandle) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let area = add_area(hitbox, Scrolled::Area(area));
            window.on_mouse_event(move |_: &ScrollEvent, pass, window, cx| {
                if pass.bubble() && area.1.scrolls() && area.0.should_handle_scroll(window) {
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
pub struct Bouncy {
    id: ElementId,
    scrolled: Option<Scrolled>,
    child: Child,
    refresh: Option<Refresh>,
}

struct Refresh {
    busy: bool,
    theme: ThemeTokens,
    start: OnRefresh,
}

type OnRefresh = Rc<dyn Fn(&mut Window, &mut App)>;

impl Bouncy {
    /// Pulling the top down calls `start`. The content stays a little lower while `busy`.
    pub fn refresh(mut self, busy: bool, t: &ThemeTokens, start: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.refresh = Some(Refresh { busy, theme: t.clone(), start: Rc::new(start) });
        self
    }

    /// Scrolls an area with this handle instead of its own.
    pub fn track(mut self, scroll: &ScrollHandle) -> Self {
        if let Child::Area(area) = self.child {
            self.child = Child::Any(area.track_scroll(scroll).into_any_element());
            self.scrolled = Some(Scrolled::Area(scroll.clone()));
        }
        self
    }
}

impl RenderOnce for Bouncy {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = bounce_state(self.id, window, cx);
        let own = state.read(cx).1.clone();
        let child = match self.child {
            Child::Any(child) => child,
            Child::Area(area) => area.track_scroll(&own).into_any_element(),
        };
        let scrolled = self.scrolled.unwrap_or(Scrolled::Area(own));
        let mut offset = current_offset(&state, window, cx);
        let mut start = None;
        let spinner = self.refresh.and_then(|refresh| {
            start = (!refresh.busy).then_some(refresh.start);
            let id = ("refresh-room", state.entity_id());
            offset += REFRESH_ROOM * slide_to(id.into(), f32::from(u8::from(refresh.busy)), window, cx);
            let shown = if refresh.busy { 1.0 } else { ((offset - 16.0) / (REFRESH_AT - 16.0)).clamp(0.0, 1.0) };
            (shown > 0.0).then(|| {
                div()
                    .absolute()
                    .top(px(offset / 2.0 - 11.0))
                    .w_full()
                    .flex()
                    .justify_center()
                    .opacity(shown)
                    .child(loader("refresh-loader", 22.0, refresh.theme.text_muted, &refresh.theme))
            })
        });
        div()
            .relative()
            .size_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(watch(state, scrolled, start))
            .children(spinner)
            .child(div().relative().top(px(offset)).size_full().flex().flex_col().child(child))
    }
}

/// How it bounces, a handle for an area without one, and the height of the area.
type BounceState = Entity<(Bounce, ScrollHandle, Pixels)>;

fn bounce_state(id: ElementId, window: &mut Window, cx: &mut App) -> BounceState {
    window.use_keyed_state(id, cx, |_, _| (Bounce::default(), ScrollHandle::new(), px(0.0)))
}

/// How far the content is from its place in this frame. Asks for the next one while it springs.
fn current_offset(state: &BounceState, window: &mut Window, cx: &mut App) -> f32 {
    let now = Instant::now();
    let (offset, moving) = state.update(cx, |(bounce, _, height), cx| {
        if cx.reduce_motion() {
            bounce.pull = Pull::Rest;
        }
        let height = f32::from(*height);
        let moving = bounce.settle(height, now);
        (bounce.offset(height, now), moving)
    });
    if moving {
        window.request_animation_frame();
    }
    offset
}

fn watch(state: BounceState, scrolled: Scrolled, refresh: Option<OnRefresh>) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, cx| listen(state, hitbox, scrolled, Kind::Page, refresh, window, cx),
    )
    .absolute()
    .inset_0()
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Bounces even when all of it fits, and puts the keyboard away.
    Page,
    Box,
}

/// The bounds of the scrollable content are known after layout, including wrapping and new rows.
fn advance_scroll(state: &BounceState, scrolled: &Scrolled, window: &Window, cx: &mut App) -> bool {
    let now = Instant::now();
    let pixel = 1.0 / window.scale_factor();
    match scrolled {
        Scrolled::List(list, motion) => motion.borrow_mut().tick(list, now, cx.reduce_motion(), pixel),
        Scrolled::Area(scroll) => state.update(cx, |(bounce, ..), cx| {
            let mut offset = scroll.offset();
            let top = -f32::from(offset.y);
            let max = f32::from(scroll.max_offset().y);
            let Some(step) = bounce.wheel.step(now, cx.reduce_motion(), top, max, pixel) else { return false };
            offset.y -= px(step);
            scroll.set_offset(offset);
            true
        }),
    }
}

/// Follows the finger on an area. Call this while painting, before its content.
fn listen(
    state: BounceState,
    hitbox: Hitbox,
    scrolled: Scrolled,
    kind: Kind,
    refresh: Option<OnRefresh>,
    window: &mut Window,
    cx: &mut App,
) {
    let height = hitbox.bounds.size.height;
    state.update(cx, |state, _| state.2 = height);
    if advance_scroll(&state, &scrolled, window, cx) {
        window.request_animation_frame();
    }
    let view = window.current_view();
    let area = add_area(hitbox, scrolled);
    window.on_mouse_event(move |event: &ScrollEvent, pass, window, cx| {
        if !pass.capture() || !area.0.should_handle_scroll(window) {
            return;
        }
        if kind == Kind::Page && event.source == ScrollSource::Touch && event.touch_phase == TouchPhase::Started {
            // Reading on puts the keyboard away.
            window.blur(cx);
        }
        if (kind == Kind::Box && !area.1.scrolls()) || inner_takes(&area, window) {
            return;
        }
        let delta = f32::from(event.delta.pixel_delta(px(20.0)).y);
        let still = cx.reduce_motion();
        // A trackpad already delivers its own curve in pixels. Let those events, modified
        // wheel gestures and touch pans go through GPUI's normal event path.
        if event.source == ScrollSource::Pointer && !still && !event.modifiers.modified()
            && matches!(event.delta, gpui::ScrollDelta::Lines(lines) if lines.x == 0.0 && lines.y != 0.0)
            && area.1.scrolls()
        {
            let now = Instant::now();
            match &area.1 {
                Scrolled::List(_, motion) => motion.borrow_mut().wheel(-delta, now),
                Scrolled::Area(_) => state.update(cx, |(bounce, ..), _| bounce.wheel.push(-delta, now)),
            }
            cx.stop_propagation();
            cx.notify(view);
            return;
        }
        state.update(cx, |(bounce, ..), _| bounce.wheel = Wheel::default());
        if event.source != ScrollSource::Touch {
            return;
        }
        let (taken, moved, (armed, let_go)) = state.update(cx, |(bounce, ..), _| {
            if still {
                *bounce = Bounce::default();
                return (false, false, (false, false));
            }
            let pull = match &refresh {
                Some(_) => bounce.pull_to_refresh(delta, event.touch_phase, height.into()),
                None => (false, false),
            };
            let taken = bounce.step(delta, event.touch_phase, area.1.ends(), height.into(), Instant::now());
            (taken, !matches!(bounce.pull, Pull::Rest), pull)
        });
        if armed {
            feel(Haptic::Light);
        }
        if let Some(refresh) = refresh.as_ref().filter(|_| let_go) {
            refresh(window, cx);
        }
        if taken {
            cx.stop_propagation();
        }
        if taken || moved {
            cx.notify(view);
        }
    });
}

/// See [`bouncy_box`].
#[derive(IntoElement)]
pub struct BouncyBox {
    id: ElementId,
    shell: Stateful<gpui::Div>,
    scroll: Option<ScrollHandle>,
    children: Vec<AnyElement>,
}

impl BouncyBox {
    /// Uses this handle, as `track_scroll` does. Do not set one on the shell itself.
    pub fn track(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }
}

impl Styled for BouncyBox {
    fn style(&mut self) -> &mut StyleRefinement {
        self.shell.style()
    }
}

impl ParentElement for BouncyBox {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for BouncyBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = bounce_state(self.id, window, cx);
        let scroll = self.scroll.unwrap_or_else(|| state.read(cx).1.clone());
        let offset = px(current_offset(&state, window, cx));
        // The first child listens for all of them: it is painted inside the shell, before the rest.
        let mut listener = Some((state, scroll.clone()));
        self.shell.track_scroll(&scroll).children(self.children.into_iter().map(move |child| Shifted {
            child,
            offset,
            listener: listener.take(),
        }))
    }
}

/// Draws `child` away from its place. The layout does not know, so sizes and scrolling stay right.
struct Shifted {
    child: AnyElement,
    offset: Pixels,
    listener: Option<(BounceState, ScrollHandle)>,
}

impl Element for Shifted {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        // The shell has already told the handle where it is in this frame.
        let hitbox =
            self.listener.as_ref().map(|(_, scroll)| window.insert_hitbox(scroll.bounds(), HitboxBehavior::Normal));
        window.with_element_offset(point(px(0.0), self.offset), |window| self.child.prepaint(window, cx));
        hitbox
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let (Some((state, scroll)), Some(hitbox)) = (self.listener.take(), hitbox.take()) {
            listen(state, hitbox, Scrolled::Area(scroll), Kind::Box, None, window, cx);
        }
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEIGHT: f32 = 600.0;
    const TOP: (bool, bool) = (true, false);

    #[test]
    fn a_long_pull_loads_again_when_let_go() {
        let mut bounce = Bounce::default();
        let now = Instant::now();
        let mut step = |delta, phase| {
            let pull = bounce.pull_to_refresh(delta, phase, HEIGHT);
            bounce.step(delta, phase, TOP, HEIGHT, now);
            pull
        };
        assert_eq!(step(20.0, TouchPhase::Started), (false, false));
        assert_eq!(step(200.0, TouchPhase::Moved), (true, false));
        assert_eq!(step(5.0, TouchPhase::Moved), (false, false));
        assert_eq!(step(0.0, TouchPhase::Ended), (false, true));
    }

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

    struct Nested(ScrollHandle, ScrollHandle);
    impl gpui::Render for Nested {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let row = |name: &'static str| div().debug_selector(move || name.into()).h(px(200.0)).flex_none();
            let inner = bouncy_box("inner-bounce", div().id("inner").h(px(100.0)).flex_none().overflow_y_scroll().p(px(10.0)))
                .track(&self.1)
                .child(row("inner-row"));
            let inner = div().relative().flex_none().child(contain_scroll(self.1.clone())).child(inner);
            let page = div().id("page").size_full().overflow_y_scroll().flex().flex_col();
            let page = page.track_scroll(&self.0).child(inner).child(row("page-row")).child(row("last"));
            div().size(px(300.0)).flex().flex_col().child(bouncy("page-bounce", Scrolled::Area(self.0.clone()), page))
        }
    }

    fn pan(cx: &mut gpui::VisualTestContext, y: f32, delta: f32, touch_phase: TouchPhase) {
        cx.simulate_event(ScrollEvent {
            position: point(px(50.0), px(y)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(delta))),
            touch_phase,
            source: ScrollSource::Touch,
            ..Default::default()
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn only_the_area_under_the_finger_bounces(cx: &mut gpui::TestAppContext) {
        let (page, inner) = (ScrollHandle::new(), ScrollHandle::new());
        let handles = (page.clone(), inner.clone());
        let (_, cx) = cx.add_window_view(|_, _| Nested(handles.0, handles.1));
        cx.run_until_parked();
        let top = |cx: &mut gpui::VisualTestContext, name| f32::from(cx.debug_bounds(name).unwrap().origin.y);
        assert_eq!((top(cx, "inner-row"), top(cx, "page-row")), (10.0, 100.0));
        assert_eq!(inner.max_offset().y, px(120.0));

        pan(cx, 50.0, 40.0, TouchPhase::Started);
        assert!(top(cx, "inner-row") > 20.0);
        assert_eq!(top(cx, "page-row"), 100.0);
        // Neither the size of the content nor the shell changes while it is pulled.
        assert_eq!((inner.max_offset().y, inner.bounds().origin.y), (px(120.0), px(0.0)));
        pan(cx, 50.0, -60.0, TouchPhase::Moved);
        assert_eq!(top(cx, "inner-row"), 10.0);
        pan(cx, 50.0, -30.0, TouchPhase::Moved);
        assert_eq!(inner.offset().y, px(-30.0));
        assert_eq!(page.offset().y, px(0.0));

        pan(cx, 200.0, 40.0, TouchPhase::Started);
        assert!(top(cx, "page-row") > 110.0);
        assert_eq!(page.offset().y, px(0.0));
    }
}

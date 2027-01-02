//! Clawd, a small companion that shows what the agents are doing. It lives on the reply box of the
//! conversation in front, or in a window of its own above all others.

mod mind;
mod scenes;
mod window;

use crate::platform::{Feature, Haptic, feel, supports};
use crate::protocol::{Thread, ThreadStatus};
use crate::theme::ThemeTokens;
use crate::ui::parts::{DragStep, follow_drag};
use crate::ui::slide::curve;
use crate::ui::{TavcodeApp, composer_key};
use gpui::{
    App, Bounds, Context, EntityId, HitboxBehavior, IntoElement, Pixels, Point, Styled, Task, TouchPhase, WeakEntity,
    Window, WindowHandle, canvas, point, px, size,
};
use mind::{Body, Job, Mind, Mood};
use serde::{Deserialize, Serialize};
use scenes::{Act, unit};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Size of one pixel of the scenes.
const UNIT: f32 = 5.0;
const UNIT_PHONE: f32 = 4.0;
/// The part of a scene that the body fills: from the middle to each side, and above the ground.
const BODY: (f32, f32) = (7.5, 10.0);
/// How far most scenes reach to the right of the body, where the pet holds its things.
const REACH: f32 = 20.0;
/// Between the pet and the end of what it stands on.
const MARGIN: f32 = 12.0;
/// How near to the top of the reply box it has to be let go to climb on it again.
const SNAP: f32 = 44.0;
/// How high it can go at the side of a phone, as a share of the conversation, to stay below the title.
const HIGHEST: f32 = 0.25;
/// A press that moves less than this is a tap, and a way this short needs no walk.
const SLOP: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PetMode {
    Off,
    #[default]
    InApp,
    Desktop,
}

impl PetMode {
    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::InApp => "inApp",
            Self::Desktop => "desktop",
        }
    }

    pub fn from_id(id: &str) -> Self {
        [Self::Off, Self::Desktop].into_iter().find(|mode| mode.id() == id).unwrap_or_default()
    }
}

/// Where the user wants it inside of the app.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    /// At the end of the reply box.
    #[default]
    Home,
    /// On the reply box, at this share of its width.
    Composer(f32),
    /// At a side of a phone, as shares of the conversation.
    Free(f32, f32),
}

/// Kept on this device.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PetPreferences {
    pub mode: PetMode,
    pub place: Place,
    /// Corner of the window above all others.
    pub window: Option<(f32, f32)>,
}

impl PetPreferences {
    /// The mode that applies: a phone has no windows to put it in.
    pub fn mode(&self) -> PetMode {
        if self.mode == PetMode::Desktop && !supports(Feature::FloatingPet) { PetMode::InApp } else { self.mode }
    }
}

/// What the pet stands on in this frame. A change makes it walk there.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Spot {
    OnComposer,
    Composer(f32),
    Free(f32, f32),
}

/// A finger or the mouse that holds the pet.
struct Grip {
    start: Point<Pixels>,
    /// From the feet to the pointer.
    offset: Point<Pixels>,
    moved: bool,
}

struct Walk {
    from: Point<Pixels>,
    start: Instant,
    time: Duration,
}

impl Walk {
    fn new(from: Point<Pixels>, to: Point<Pixels>, now: Instant) -> Self {
        let way = f32::from(to.x - from.x).hypot(f32::from(to.y - from.y));
        Self { from, start: now, time: Duration::from_secs_f32((way / 420.0).clamp(0.25, 1.1)) }
    }

    /// Where it is on the way to `to`, or `None` once it is there.
    fn at(&self, to: Point<Pixels>, now: Instant) -> Option<Point<Pixels>> {
        let time = now.duration_since(self.start).as_secs_f32() / self.time.as_secs_f32();
        (time < 1.0).then(|| {
            // Steady feet, while the height follows the reply box as it moves.
            point(self.from.x + (to.x - self.from.x) * time, self.from.y + (to.y - self.from.y) * curve(time))
        })
    }
}

/// Wakes a view up for the next picture.
#[derive(Default)]
struct Alarm(Option<(Instant, Task<()>)>);

impl Alarm {
    fn set(&mut self, at: Instant, view: EntityId, cx: &mut App) {
        let now = Instant::now();
        if self.0.as_ref().is_some_and(|(set, _)| *set > now && *set <= at) {
            return;
        }
        let task = cx.spawn(async move |cx| {
            cx.background_executor().timer(at.saturating_duration_since(now)).await;
            cx.update(|cx| cx.notify(view));
        });
        self.0 = Some((at, task));
    }
}

/// What lasts from frame to frame. Positions of the feet are measured from the corner of the conversation.
struct Stage {
    mind: Mind,
    spot: Option<Spot>,
    feet: Point<Pixels>,
    walk: Option<Walk>,
    grip: Option<Grip>,
    left: bool,
    alarm: Alarm,
}

/// The reply boxes of this frame, by the key of their draft.
type Composers = Rc<RefCell<HashMap<String, Bounds<Pixels>>>>;

pub struct Pet {
    stage: Rc<RefCell<Stage>>,
    composers: Composers,
    /// The conversation that needs room below its last message, and how much.
    room: Option<(String, f32)>,
    window: Option<WindowHandle<window::PetWindow>>,
}

impl Default for Pet {
    fn default() -> Self {
        let stage = Stage {
            mind: Mind::new(Instant::now(), any_turn()),
            spot: None,
            feet: Point::default(),
            walk: None,
            grip: None,
            left: false,
            alarm: Alarm::default(),
        };
        Self { stage: Rc::new(RefCell::new(stage)), composers: Composers::default(), room: None, window: None }
    }
}

/// A number that differs from start to start.
fn any_turn() -> usize {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_secs() as usize)
}

impl Pet {
    /// Whether it has a window of its own.
    pub fn is_on_desktop(&self) -> bool {
        self.window.is_some()
    }

    /// Goes into a reply box and tells where it is.
    pub fn composer_marker(&self, key: String) -> impl IntoElement + use<> {
        let composers = self.composers.clone();
        let note = move |bounds, _: &mut Window, _: &mut App| {
            composers.borrow_mut().insert(key, bounds);
        };
        canvas(note, |_, _, _, _| ()).absolute().inset_0()
    }

    /// Room to leave below the last message of a conversation, so that the pet never covers it.
    pub fn room_below(&self, thread_id: &str) -> f32 {
        self.room.as_ref().filter(|(id, _)| id == thread_id).map_or(0.0, |(_, room)| *room)
    }
}

/// Where the feet go, within `pane`. Both bounds are in the window.
fn target(spot: Spot, pane: Bounds<Pixels>, composer: Bounds<Pixels>, half: Pixels, height: Pixels) -> Point<Pixels> {
    let end = composer.right() - px(MARGIN) - half;
    let feet = match spot {
        Spot::OnComposer => point(end, composer.top()),
        Spot::Composer(share) => {
            let first = composer.left() + half;
            point((composer.left() + composer.size.width * share).min(composer.right() - half).max(first), composer.top())
        }
        Spot::Free(x, y) => pane.origin + point(pane.size.width * x, pane.size.height * y),
    };
    let inside = |at: Pixels, low: Pixels, high: Pixels| at.min(high).max(low);
    point(
        inside(feet.x, pane.left() + half, pane.right() - half) - pane.left(),
        inside(feet.y, pane.top() + height, pane.bottom()) - pane.top(),
    )
}

/// The place for a pet let go with its feet at `feet`, in the window. Only a phone has places at its sides.
fn dropped(feet: Point<Pixels>, pane: Bounds<Pixels>, composer: Bounds<Pixels>, phone: bool) -> Place {
    let over = feet.x >= composer.left() && feet.x <= composer.right();
    if !phone || (over && feet.y > composer.top() - px(SNAP)) {
        return Place::Composer(((feet.x - composer.left()) / composer.size.width).clamp(0.0, 1.0));
    }
    Place::Free((feet.x - pane.left()) / pane.size.width, (feet.y - pane.top()) / pane.size.height)
}

impl Place {
    /// Where it may be, so that it never covers the text: older versions let it go anywhere.
    fn allowed(self, phone: bool) -> Self {
        match self {
            Self::Free(x, y) if phone => Self::Free(x.clamp(0.0, 1.0).round(), y.max(HIGHEST)),
            Self::Free(x, _) => Self::Composer(x.clamp(0.0, 1.0)),
            place => place,
        }
    }
}

impl TavcodeApp {
    /// Where the user wants it, as far as this screen allows.
    fn pet_place(&self) -> Place {
        self.modal_state.pet.place.allowed(self.phone.active())
    }

    fn pet_size(&self) -> f32 {
        if self.phone.active() { UNIT_PHONE } else { UNIT }
    }

    fn pet_mood(&self, thread_id: Option<&str>) -> Mood {
        let sending = self.sending.contains_key(&composer_key(thread_id));
        let thread = thread_id.and_then(|id| self.threads.iter().find(|thread| thread.id == id));
        match thread {
            Some(thread) if thread.status != ThreadStatus::Running && sending => Mood::Busy(Job::Other),
            Some(thread) => self.or_offline(self.mood_of(thread)),
            None if sending => Mood::Busy(Job::Other),
            None => self.or_offline(Mood::Calm),
        }
    }

    fn mood_of(&self, thread: &Thread) -> Mood {
        if thread.asks {
            return Mood::Waiting;
        }
        Mood::of(thread.status, self.events_by_thread.get(&thread.id).map_or(&[], |events| &events[..]))
    }

    fn or_offline(&self, mood: Mood) -> Mood {
        if mood == Mood::Calm && self.offline.active() { Mood::Offline } else { mood }
    }

    /// The mood for all conversations together, most urgent first.
    fn pet_mood_overall(&self) -> Mood {
        let newest = |wanted: &[ThreadStatus]| {
            let wanted = self.threads.iter().filter(|thread| wanted.is_empty() || wanted.contains(&thread.status));
            wanted.max_by(|a, b| a.updated_at.cmp(&b.updated_at))
        };
        let asking = self.threads.iter().filter(|thread| thread.asks).max_by(|a, b| a.updated_at.cmp(&b.updated_at));
        let thread = asking
            .or_else(|| newest(&[ThreadStatus::NeedsApproval]))
            .or_else(|| newest(&[ThreadStatus::Running, ThreadStatus::WaitingSubagent]))
            .or_else(|| newest(&[]));
        self.or_offline(thread.map_or(Mood::Calm, |thread| self.mood_of(thread)))
    }

    /// Whether the pet stands on the reply box of a new conversation, where the buttons above leave it room.
    pub(super) fn pet_on_draft(&self) -> bool {
        self.modal_state.pet.mode() == PetMode::InApp && !matches!(self.pet_place(), Place::Free(..))
    }

    /// Room the pet needs at the side of a new conversation.
    pub(super) fn pet_width(&self) -> f32 {
        BODY.0 * 2.0 * self.pet_size() + MARGIN
    }

    /// Decides where the pet goes in this frame, before the messages that make room for it are drawn.
    fn pet_spot(&mut self, thread_id: Option<&str>) -> Spot {
        let spot = match self.pet_place() {
            Place::Home => Spot::OnComposer,
            Place::Composer(share) => Spot::Composer(share),
            Place::Free(x, y) => Spot::Free(x, y),
        };
        let room = matches!(spot, Spot::OnComposer | Spot::Composer(_)).then(|| BODY.1 * self.pet_size());
        self.pet.room = thread_id.map(str::to_owned).zip(room);
        spot
    }

    /// The pet over a conversation. `None` when it is somewhere else. Comes before the messages are
    /// built, and has to be painted after the reply box.
    pub(super) fn render_pet(&mut self, thread_id: Option<&str>, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.modal_state.pet.mode() != PetMode::InApp {
            self.pet.room = None;
            return None;
        }
        let spot = self.pet_spot(thread_id);
        let key = composer_key(thread_id);
        let typed = self.composer_input_existing(thread_id).map_or(0, |input| input.read(cx).text().len());
        self.pet.stage.borrow_mut().mind.watch(thread_id, self.pet_mood(thread_id), typed, Instant::now());

        let (stage, composers) = (self.pet.stage.clone(), self.pet.composers.clone());
        let (wanted, phone, app) = (self.pet_size(), self.phone.active(), cx.weak_entity());
        let painted = stage.clone();
        Some(
            canvas(
                move |pane, window, cx| {
                    // Only the reply box of this very frame counts.
                    let composer = composers.borrow_mut().remove(&key)?;
                    let unit = unit(wanted, window.scale_factor());
                    let (half, height) = (unit * BODY.0, unit * BODY.1);
                    let to = target(spot, pane, composer, half, height);
                    let feet = pane.origin + stage.borrow_mut().step(spot, to, cx.reduce_motion(), Instant::now());
                    let body = Bounds::new(point(feet.x - half, feet.y - height), size(half * 2.0, height));
                    Some((window.insert_hitbox(body, HitboxBehavior::BlockMouse), feet, unit, composer))
                },
                move |pane, shown, window, cx| {
                    let Some((hitbox, feet, unit, composer)) = shown else { return };
                    let view = window.current_view();
                    let held = painted.clone();
                    follow_drag("pet".into(), hitbox, window, move |step, _, cx| {
                        drag(&held, &app, step, feet, pane, composer, phone, cx);
                        cx.notify(view);
                    });
                    // What it holds goes to the side with room for it.
                    let turned = feet.x + unit * REACH > pane.right() && feet.x - unit * REACH > pane.left();
                    painted.borrow_mut().paint(feet, unit, turned, window, cx);
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    fn save_pet(&mut self, change: impl FnOnce(&mut PetPreferences), cx: &mut Context<Self>) {
        let before = self.modal_state.pet;
        change(&mut self.modal_state.pet);
        if let Err(err) = self.modal_state.save_preferences() {
            self.modal_state.pet = before;
            self.toast(format!("設定儲存失敗：{err}"), true);
        }
        self.sync_pet_window(cx);
        cx.notify();
    }

    pub(super) fn set_pet_mode(&mut self, mode: PetMode, cx: &mut Context<Self>) {
        self.save_pet(|pet| pet.mode = mode, cx);
    }
}

impl Stage {
    /// Moves towards `to` and returns where the feet are now.
    fn step(&mut self, spot: Spot, to: Point<Pixels>, still: bool, now: Instant) -> Point<Pixels> {
        let before = self.spot.replace(spot);
        if self.grip.as_ref().is_some_and(|grip| grip.moved) {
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

    fn paint(&mut self, feet: Point<Pixels>, unit: Pixels, turned: bool, window: &mut Window, cx: &mut App) {
        let now = Instant::now();
        let body = match (&self.grip, &self.walk) {
            (Some(grip), _) if grip.moved => Body::Held,
            (_, Some(_)) => Body::Walking,
            _ => Body::Still,
        };
        let shown = self.mind.show(body, now);
        let still = cx.reduce_motion();
        let mirrored = if shown.act == Act::Walk { self.left } else { turned };
        shown.scene().paint(if still { Duration::ZERO } else { shown.elapsed }, feet, unit, mirrored, window);
        if self.walk.is_some() {
            window.request_animation_frame();
            return;
        }
        // Nobody watches it rest in a window behind others, so save the power.
        if !still && (window.is_window_active() || !self.mind.is_resting()) {
            self.alarm.set(now + shown.pause(), window.current_view(), cx);
        }
    }
}

fn drag(
    stage: &Rc<RefCell<Stage>>, app: &WeakEntity<TavcodeApp>, step: DragStep, feet: Point<Pixels>, pane: Bounds<Pixels>,
    composer: Bounds<Pixels>, phone: bool, cx: &mut App,
) {
    let now = Instant::now();
    let mut stage = stage.borrow_mut();
    stage.mind.stir(now);
    match step.phase {
        TouchPhase::Started => {
            stage.grip = Some(Grip { start: step.position, offset: step.position - feet, moved: false });
        }
        TouchPhase::Moved => {
            let Some(grip) = stage.grip.as_mut() else { return };
            if !grip.moved && is_far(step.position, grip.start) {
                grip.moved = true;
                feel(Haptic::Light);
            }
            if grip.moved {
                let at = step.position - grip.offset - pane.origin;
                stage.feet = point(at.x.max(px(0.0)).min(pane.size.width), at.y.max(px(0.0)).min(pane.size.height));
                stage.walk = None;
            }
        }
        TouchPhase::Ended | TouchPhase::Cancelled => {
            let Some(grip) = stage.grip.take() else { return };
            if !grip.moved {
                if step.phase == TouchPhase::Ended {
                    stage.mind.greet(now);
                    feel(Haptic::Light);
                }
                return;
            }
            let place = dropped(pane.origin + stage.feet, pane, composer, phone);
            // The same place again would not count as a change, and it has to settle there too.
            stage.spot = Some(Spot::Free(f32::NAN, f32::NAN));
            drop(stage);
            if matches!(place, Place::Composer(_)) {
                feel(Haptic::Medium);
            }
            let _ = app.update(cx, |app, cx| app.save_pet(|pet| pet.place = place, cx));
        }
    }
}

fn is_far(a: Point<Pixels>, b: Point<Pixels>) -> bool {
    f32::from(a.x - b.x).hypot(f32::from(a.y - b.y)) > SLOP
}

/// Names for the setting.
pub fn mode_options() -> Vec<(&'static str, gpui::SharedString)> {
    let mut options = vec![(PetMode::Off.id(), "關閉".into())];
    if supports(Feature::FloatingPet) {
        options.extend([(PetMode::InApp.id(), "對話中".into()), (PetMode::Desktop.id(), "桌面".into())]);
    } else {
        options.push((PetMode::InApp.id(), "顯示".into()));
    }
    options
}

/// The setting that says where the pet lives.
pub fn render_mode_setting(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> gpui::AnyElement {
    let active = app.modal_state.pet.mode().id();
    crate::ui::modals::settings::render_segments("pet-mode".into(), mode_options(), active, None, t, cx, |this, id, cx| {
        this.set_pet_mode(PetMode::from_id(id), cx);
    })
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    const HALF: Pixels = px(40.0);
    const HEIGHT: Pixels = px(50.0);

    #[test]
    fn stands_on_the_reply_box() {
        let (pane, composer) = (area(300.0, 0.0, 1200.0, 900.0), area(540.0, 780.0, 720.0, 100.0));
        assert_eq!(target(Spot::OnComposer, pane, composer, HALF, HEIGHT), point(px(908.0), px(780.0)));
        assert_eq!(target(Spot::Composer(0.5), pane, composer, HALF, HEIGHT), point(px(600.0), px(780.0)));
    }

    #[test]
    fn stays_inside_when_the_window_gets_smaller() {
        let (pane, composer) = (area(0.0, 0.0, 390.0, 700.0), area(12.0, 640.0, 366.0, 50.0));
        assert_eq!(target(Spot::Free(1.0, 0.0), pane, composer, HALF, HEIGHT), point(px(350.0), px(50.0)));
        assert_eq!(target(Spot::Composer(0.0), pane, composer, HALF, HEIGHT).x, px(52.0));
    }

    #[test]
    fn climbs_on_the_reply_box_when_let_go_near_it() {
        let (pane, composer) = (area(0.0, 0.0, 400.0, 800.0), area(20.0, 700.0, 360.0, 60.0));
        assert_eq!(dropped(point(px(200.0), px(670.0)), pane, composer, true), Place::Composer(0.5));
        assert_eq!(dropped(point(px(200.0), px(740.0)), pane, composer, true), Place::Composer(0.5));
        assert_eq!(dropped(point(px(200.0), px(400.0)), pane, composer, true), Place::Free(0.5, 0.5));
        assert_eq!(dropped(point(px(200.0), px(400.0)), pane, composer, false), Place::Composer(0.5));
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
        let pet = Pet::default();
        let mut stage = pet.stage.borrow_mut();
        let (now, a, b) = (Instant::now(), point(px(0.0), px(100.0)), point(px(210.0), px(100.0)));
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
        let saved = PetPreferences { mode: PetMode::Desktop, place: Place::Free(0.2, 0.4), window: Some((10.0, 20.0)) };
        let text = serde_json::to_string(&saved).unwrap();
        assert_eq!(serde_json::from_str::<PetPreferences>(&text).unwrap(), saved);
        assert_eq!(serde_json::from_str::<PetPreferences>("{}").unwrap(), PetPreferences::default());
        for mode in [PetMode::Off, PetMode::InApp, PetMode::Desktop] {
            assert_eq!(PetMode::from_id(mode.id()), mode);
        }
    }
}

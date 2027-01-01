//! Small building blocks shared by every screen: icons, buttons, marks, chips and the window buttons.

use crate::ui::bounce::bouncy_box;
use crate::format::format_short_countdown;
use crate::platform::{Feature, Haptic, feel, supports};
use crate::theme::monogram_tone;
use crate::icons::driver_mark_image;
use crate::protocol::{DriverKind, Thread, ThreadAutoResume, ThreadStatus};
use crate::theme::ThemeTokens;
use crate::ui::TavcodeApp;
use crate::ui::loader_shapes::SHAPES;
use crate::ui::shapes::Smooth;
use crate::ui::slide::Slide;
use crate::ui::phone::sheet::{Sheet, SheetHandle, sheet_rows};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId,
    FontWeight, Hsla, MouseButton, PathBuilder, Pixels, Rgba, SharedString, Stateful, Svg, Transformation,
    Window, WindowControlArea, canvas, deferred, div, img, percentage, point, prelude::*, px, rgb, svg,
};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use tavcode_ui_bundle::{Entrance, ShadowToken};

/// Height of every top bar; the first 40px of the window double as its title bar.
pub const BAR_HEIGHT: f32 = 40.0;
/// Room the top-right bar leaves for the window buttons.
pub fn caption_space() -> f32 {
    if supports(Feature::WindowControls) { 142.0 } else { 0.0 }
}
const CAPTION_BUTTON: f32 = 46.0;
/// Space around the cards that hold the conversations and the drawer.
pub const CARD_GAP: f32 = 8.0;

pub fn alpha(color: Rgba, a: f32) -> Hsla {
    let mut c: Hsla = color.into();
    c.a = a;
    c
}

/// CSS `color-mix(in srgb, a <share>, b)`.
pub fn mix(a: Rgba, b: Rgba, share: f32) -> Rgba {
    let m = |x: f32, y: f32| x * share + y * (1.0 - share);
    Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: m(a.a, b.a) }
}

pub fn icon(name: &str, size: f32, color: impl Into<Hsla>) -> Svg {
    svg()
        .path(crate::icons::svg_path(&format!("icons/{name}.svg")))
        .size(px(size))
        .flex_none()
        .text_color(color.into())
}

struct Tooltip {
    text: SharedString,
    theme: ThemeTokens,
}

/// Hints in the bundle and the file viewer use both styles of parentheses.
pub fn shortcut_hint(text: &str) -> Option<(&str, &str)> {
    let (label, keys) = text.strip_suffix(')').and_then(|s| s.rsplit_once(" ("))
        .or_else(|| text.strip_suffix('）')?.rsplit_once('（'))?;
    (keys.starts_with("Ctrl+") && !label.is_empty()).then_some((label, keys))
}

#[test]
fn shortcut_hints_preserve_other_parentheses() {
    assert_eq!(shortcut_hint("搜尋 (Ctrl+F)"), Some(("搜尋", "Ctrl+F")));
    assert_eq!(shortcut_hint("複製（Ctrl+C）"), Some(("複製", "Ctrl+C")));
    assert_eq!(shortcut_hint("語音輸入（Gemini）"), None);
    assert_eq!(shortcut_hint("report (1).pdf"), None);
}

impl gpui::Render for Tooltip {
    fn render(&mut self, window: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let style = t.controls();
        let width = style.tooltip_max_width.min((usable_width(window) - 24.0).max(0.0));
        let (bg, fg) = if t.dark { (t.surface_overlay, t.text) } else { (t.text, t.canvas) };
        let (label, keys) = match shortcut_hint(&self.text) {
            Some((label, keys)) => (SharedString::from(label.to_owned()), Some(keys.to_owned())),
            None => (self.text.clone(), None),
        };
        div().pt(px(6.0)).px(px(4.0)).child(
            div()
                .max_w(px(width))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(t.radius(style.tooltip_radius)))
                .bg(bg)
                .border_1()
                .border_color(alpha(fg, if t.dark { 0.14 } else { 0.05 }))
                .shadow(t.shadow(ShadowToken::FindBar))
                .font(crate::theme::font_sans())
                .text_color(fg)
                .text_size(px(style.tooltip_font_size))
                .line_height(px(style.tooltip_font_size + 5.0))
                .flex()
                .items_center()
                .gap(px(9.0))
                .child(div().min_w_0().whitespace_normal().child(label))
                .when_some(keys, |el, keys| {
                    el.child(div()
                        .flex_none()
                        .px(px(5.0))
                        .rounded(px(t.nested_radius(t.radius(style.tooltip_radius), 5.0)))
                        .bg(alpha(fg, 0.13))
                        .text_size(px(style.tooltip_font_size - 1.0))
                        .child(keys))
                }),
        )
    }
}

pub trait TooltipExt: StatefulInteractiveElement + Sized {
    fn tip(self, text: impl Into<SharedString>, t: &ThemeTokens) -> Self {
        let (text, theme) = (text.into(), t.clone());
        self.tooltip(move |_, cx: &mut App| {
            cx.new(|_| Tooltip { text: text.clone(), theme: theme.clone() }).into()
        })
    }
}
impl<E: StatefulInteractiveElement> TooltipExt for E {}

/// Clicks that can be felt on a phone. `on_click` stays for areas that only close or shield something.
pub trait Tactile: StatefulInteractiveElement + Sized {
    /// Does something or opens something.
    fn on_tap(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_felt(Haptic::Light, act)
    }

    /// Moves to another choice.
    fn on_pick(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_felt(Haptic::Selection, act)
    }

    fn on_felt(self, haptic: Haptic, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click(move |event, window, cx| {
            act(event, window, cx);
            feel(haptic);
        })
    }
}
impl<E: StatefulInteractiveElement> Tactile for E {}

/// Tallest fill a small button shows. A finger may hit more than that.
const FACE: f32 = 30.0;
/// The nearest element of this group answers for a [`face`].
pub const FACE_GROUP: &str = "face";

/// What a button in a taller touch target shows: under the pointer, pressed, or all the time with `fill`.
/// First child of an element of the group [`FACE_GROUP`]. `width` is there for square buttons.
pub fn face(height: f32, width: Option<f32>, radius: f32, fill: Option<Rgba>, t: &ThemeTokens) -> impl IntoElement {
    let inset = |size: f32| px(((size - FACE) / 2.0).max(0.0));
    div()
        .id("face")
        .absolute()
        .top(inset(height))
        .bottom(inset(height))
        .left(width.map_or(px(0.0), inset))
        .right(width.map_or(px(0.0), inset))
        .rounded(px(radius))
        .map(|s| match fill {
            Some(fill) => s.bg(fill),
            None => s.group_hover(FACE_GROUP, |s| s.bg(t.hover_overlay())),
        })
        .group_active(FACE_GROUP, |s| s.bg(t.press_overlay()))
}

/// `occlude` keeps a button clickable where a bar is also the window's drag area.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: &str,
    tip: impl Into<SharedString>,
    size: f32,
    pressed: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    rounded_icon_button(id, name, tip, size, t.control_radius(), pressed, t, on_click)
}

/// An [`icon_button`] close to the corner of something, with corners that follow it.
#[allow(clippy::too_many_arguments)]
pub fn rounded_icon_button(
    id: impl Into<ElementId>,
    name: &str,
    tip: impl Into<SharedString>,
    size: f32,
    radius: f32,
    pressed: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    bare_icon_button(id, name, tip, size, radius, pressed, t, on_click).occlude()
}

/// An [`icon_button`] that a row shows while the pointer is over it. It does not `occlude`, which
/// would end the hover of the row, and with it the button, as soon as the pointer reaches it.
pub fn hover_icon_button(
    id: impl Into<ElementId>,
    name: &str,
    tip: impl Into<SharedString>,
    size: f32,
    t: &ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    bare_icon_button(id, name, tip, size, t.control_radius(), false, t, on_click)
}

#[allow(clippy::too_many_arguments)]
fn bare_icon_button(
    id: impl Into<ElementId>,
    name: &str,
    tip: impl Into<SharedString>,
    size: f32,
    radius: f32,
    pressed: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .group(FACE_GROUP)
        .relative()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .on_tap(on_click)
        .tip(tip, t)
        .child(face(size, Some(size), radius, pressed.then_some(t.accent_surface), t))
        .child(icon(name, 16.0, if pressed { t.accent_surface_foreground } else { t.text_muted }))
}

/// 40px bar that moves the window when dragged and maximises it on double-click.
pub fn title_bar() -> Div {
    div()
        .h(px(BAR_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .window_control_area(WindowControlArea::Drag)
}

/// The sheet below a title bar that holds a conversation or the drawer. The window shows around it.
pub fn content_card(focused: bool, t: &ThemeTokens) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .mr(px(CARD_GAP))
        .mb(px(CARD_GAP))
        .flex()
        .flex_col()
        .relative()
        .bg(t.canvas)
        .border_1()
        .border_color(if focused { t.accent } else { t.border })
        .rounded(px(t.radius(t.ui.components.workspace.get(t.size).radius)))
}

/// The whole corner reacts, and the face of an ordinary button shows it.
fn caption_button(id: &'static str, symbol: &'static str, area: WindowControlArea, t: &ThemeTokens) -> impl IntoElement {
    let close = area == WindowControlArea::Close;
    let color = rgb(if t.dark { 0xEEEAF5 } else { 0x433F50 });
    let (hovered, pressed): (Hsla, Hsla) = if close {
        (rgb(0xC42B1C).into(), rgb(0xA52519).into())
    } else {
        (alpha(color, 0.1), alpha(color, 0.17))
    };
    div()
        .id(id)
        .group(id)
        .occlude()
        .w(px(CAPTION_BUTTON))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .window_control_area(area)
        .child(
            div()
                .id("caption-face")
                .size(px(FACE))
                .rounded(px(t.pill_radius(FACE)))
                .flex()
                .items_center()
                .justify_center()
                .group_hover(id, move |s| s.bg(hovered))
                .group_active(id, move |s| s.bg(pressed))
                .child(icon(symbol, 16.0, color).when(close, |el| el.group_hover(id, |s| s.text_color(rgb(0xFFFFFF))))),
        )
}

fn caption_bar() -> Div {
    div().absolute().top_0().right_0().h(px(BAR_HEIGHT)).flex()
}

/// Minimise, maximise/restore and close, drawn over the top-right corner like Electron's overlay.
pub fn caption_buttons(window: &Window, t: &ThemeTokens) -> impl IntoElement {
    let max = if window.is_maximized() { "window-restore" } else { "window-maximize" };
    caption_bar()
        .child(caption_button("window-min", "window-minimize", WindowControlArea::Min, t))
        .child(caption_button("window-max", max, WindowControlArea::Max, t))
        .child(close_symbol(t))
}

/// Only the close button, for a window with a fixed size.
pub fn close_button(t: &ThemeTokens) -> impl IntoElement {
    caption_bar().child(close_symbol(t))
}

fn close_symbol(t: &ThemeTokens) -> impl IntoElement {
    caption_button("window-close", "x", WindowControlArea::Close, t)
}

/// Two-letter project badge, or a dashed bubble for a chat without a project.
pub fn project_mark(thread: &Thread, t: &ThemeTokens, fallback_size: f32) -> AnyElement {
    let mark: String = thread
        .project_monogram
        .as_deref()
        .filter(|m| !m.is_empty())
        .or(thread.project_name.as_deref())
        .unwrap_or("")
        .chars()
        .take(2)
        .collect::<String>()
        .to_uppercase();
    if mark.is_empty() {
        return icon("message-square-dashed", fallback_size, t.text_muted).into_any_element();
    }
    let (bg, tone) = monogram_tone(&mark);
    div()
        .size(px(15.0))
        .flex_none()
        .smooth(4.0, bg)
        .text_color(if t.dark { mix(tone, rgb(0xFFFFFF), 0.45) } else { tone })
        .text_size(px(8.0))
        .line_height(px(15.0))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(mark)
        .into_any_element()
}

pub fn driver_mark(driver: DriverKind, size: f32, t: &ThemeTokens) -> impl IntoElement {
    img(driver_mark_image(driver, t.dark)).size(px(size)).flex_none()
}

impl TavcodeApp {
    /// What tells the account apart from others of its provider; a single account has nothing.
    pub fn account_badge(&self, env_id: Option<&str>, driver: DriverKind, badge: &str) -> Option<String> {
        let many = self.instances_for(env_id).iter().filter(|i| i.driver == driver).nth(1).is_some();
        (many && !badge.is_empty()).then(|| badge.chars().take(3).collect())
    }

    /// Provider logo with the badge of its account.
    pub fn provider_mark(&self, env_id: Option<&str>, driver: DriverKind, badge: &str, size: f32) -> Div {
        let t = &self.theme;
        let badge = self.account_badge(env_id, driver, badge);
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .when(badge.is_some(), |s| s.mr(px(19.0)))
            .child(driver_mark(driver, size, t))
            .when_some(badge, |s, b| s.child(badge_pill(b, t).absolute().left(px(size * 0.68)).bottom(px(-4.0))))
    }

    /// Whether a conversation that waits for its quota will not go on by itself.
    fn resume_paused(&self, thread: &Thread, resume: &ThreadAutoResume) -> bool {
        resume.provider_instance_id != thread.provider_instance_id
            || (resume.reason != "manual" && !resume.automatic.unwrap_or_else(|| self.auto_resume_for(Some(&thread.environment_id))))
    }

    /// Whether a conversation is at work, waits for an answer or has one that was not read yet.
    pub fn needs_attention(&self, thread: &Thread) -> bool {
        (thread.unread && !thread.settled)
            || matches!(thread.status, ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval)
            || thread.awaits_background()
            || thread.auto_resume.as_ref().is_some_and(|resume| !self.resume_paused(thread, resume))
    }

    /// Status chip of a thread; `None` for a finished chat that was already read.
    pub fn thread_state(&self, thread: &Thread, show_idle: bool) -> Option<Div> {
        let (symbol, label, tone) = self.thread_status(thread, show_idle)?;
        Some(tone.chip(&self.theme, |size, fg| Some(status_symbol(symbol, thread, size, fg, &self.theme))).child(label))
    }

    /// The same without a background, for a list.
    pub fn thread_state_text(&self, thread: &Thread, show_idle: bool) -> Option<Div> {
        let (symbol, label, tone) = self.thread_status(thread, show_idle)?;
        let color = tone.on_page(&self.theme);
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .text_color(color)
                .whitespace_nowrap()
                .child(status_symbol(symbol, thread, 12.0, color, &self.theme))
                .child(label),
        )
    }

    /// Symbol, words and tone of the status; without a symbol it is at work.
    fn thread_status(&self, thread: &Thread, show_idle: bool) -> Option<(Option<&'static str>, String, Tone)> {
        if let Some(ar) = &thread.auto_resume {
            if self.resume_paused(thread, ar) {
                return Some((Some("clock-3"), "已暫停".into(), Tone::Muted));
            }
            if ar.resume_at.is_empty() {
                return Some((Some("clock-3"), "等待重試".into(), Tone::Muted));
            }
            let label = format_short_countdown(&ar.resume_at, ar.reason != "limit_reached");
            return Some((Some("clock-3"), label, Tone::Accent));
        }
        let (symbol, label, tone) = match thread.status {
            ThreadStatus::Running => (None, "執行中", Tone::Accent),
            ThreadStatus::WaitingSubagent => (Some("clock-3"), "等待中", Tone::Muted),
            ThreadStatus::NeedsApproval => (Some("shield-question"), "待核准", Tone::Warning),
            ThreadStatus::Error => (Some("circle-alert"), "錯誤", Tone::Error),
            ThreadStatus::Idle if thread.awaits_background() => (Some("clock-3"), "等待中", Tone::Muted),
            ThreadStatus::Idle if !show_idle => return None,
            ThreadStatus::Idle => (Some("circle-check"), "已完成", Tone::Success),
            ThreadStatus::Stopped => (Some("circle-stop"), "已停止", Tone::Muted),
        };
        Some((symbol, label.into(), tone))
    }
}

fn status_symbol(name: Option<&str>, thread: &Thread, size: f32, color: Rgba, t: &ThemeTokens) -> AnyElement {
    match name {
        Some(name) => icon(name, size, color).into_any_element(),
        None => loader(SharedString::from(format!("loader-{}", thread.id)), size, color, t).into_any_element(),
    }
}

/// The small label of an account, for the corner of its provider's logo.
pub fn badge_pill(badge: String, t: &ThemeTokens) -> Div {
    div()
        .px(px(3.0))
        .rounded(px(t.pill_radius(13.0)))
        .bg(t.secondary)
        .border_1()
        .border_color(t.surface)
        .text_color(t.text)
        .text_size(px(9.0))
        .line_height(px(11.0))
        .whitespace_nowrap()
        .child(badge)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Accent,
    Success,
    Warning,
    Error,
    Muted,
}

impl Tone {
    /// Readable on the page itself.
    fn on_page(self, t: &ThemeTokens) -> Rgba {
        let deep = |color| mix(color, t.text, if t.dark { 0.9 } else { 0.72 });
        match self {
            Tone::Accent => t.accent,
            Tone::Success => deep(t.success),
            Tone::Warning => deep(t.warning),
            Tone::Error => deep(t.error),
            Tone::Muted => t.text_muted,
        }
    }

    /// A small status label, with space for a symbol or a live progress indicator.
    pub fn chip(self, t: &ThemeTokens, symbol: impl FnOnce(f32, Rgba) -> Option<AnyElement>) -> Div {
        let c = t.controls();
        let tinted = |color| (alpha(color, 0.10), self.on_page(t));
        let (bg, fg) = match self {
            Tone::Accent => (t.accent_surface.into(), t.accent_surface_foreground),
            Tone::Success => tinted(t.success),
            Tone::Warning => tinted(t.warning),
            Tone::Error => tinted(t.error),
            Tone::Muted => (alpha(t.text, 0.07), t.text_muted),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(c.chip_gap))
            .h(px(c.chip_height))
            .px(px(5.0))
            .rounded(px(t.pill_radius(c.chip_height)))
            .bg(bg)
            .text_color(fg)
            .text_size(px(c.chip_font_size))
            .line_height(px(c.chip_font_size + 2.0))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .children(symbol(c.chip_icon_size, fg))
    }
}

/// Align decorative loops to the same 50 ms boundaries. GPUI can then paint
/// a spinner, a waiting dot and the composer in one frame even on 144 Hz displays.
pub(super) fn activity_animation(period: Duration) -> Animation {
    let steps = (period.as_millis() / 50).max(1) as usize;
    Animation::new(period).repeat_synced().with_steps(steps)
}

/// Turns while something runs: a morphing Material 3 Expressive shape, or a ring in a plain theme.
pub fn loader(id: impl Into<ElementId>, size: f32, color: impl Into<Hsla>, t: &ThemeTokens) -> impl IntoElement {
    let color: Hsla = color.into();
    let plain = t.style.plain_shapes;
    let period = Duration::from_millis(if plain { 1200 } else { 2800 });
    div().size(px(size)).flex_none().with_animation(id, activity_animation(period), move |el, delta| {
        let paint = move |bounds: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
            if plain { paint_ring(bounds, delta, color, window) } else { paint_morph(bounds, delta, color, window) }
        };
        el.child(canvas(|_, _, _| (), paint).size_full())
    })
}

/// A faint ring with a quarter of it in full color, `turn` (0 to 1) of the way around.
fn paint_ring(bounds: Bounds<Pixels>, turn: f32, color: Hsla, window: &mut Window) {
    const STEPS: usize = 48;
    let center = bounds.center();
    let size = f32::from(bounds.size.width);
    let stroke = (size * 0.12).clamp(1.5, 3.0);
    let radius = (size - stroke) / 2.0;
    for (steps, color) in [(STEPS, color.opacity(0.2)), (STEPS / 4, color)] {
        let mut path = PathBuilder::stroke(px(stroke));
        for i in 0..=steps {
            let (sin, cos) = ((turn + i as f32 / STEPS as f32) * std::f32::consts::TAU).sin_cos();
            let at = center + point(px(cos * radius), px(sin * radius));
            if i == 0 { path.move_to(at) } else { path.line_to(at) }
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

fn paint_morph(bounds: Bounds<Pixels>, delta: f32, color: Hsla, window: &mut Window) {
    let phase = (delta * SHAPES.len() as f32) % SHAPES.len() as f32;
    let a = (phase.floor() as usize) % SHAPES.len();
    let b = (a + 1) % SHAPES.len();
    // Smooth ease inside each morph quarter
    let raw_t = phase.fract();
    let t = raw_t * raw_t * (3.0 - 2.0 * raw_t);
    let pulse = 1.0 - 0.06 * (delta * 8.0 * std::f32::consts::PI).sin().abs();
    let center = bounds.center();
    let w = f32::from(bounds.size.width) * pulse;
    let h = f32::from(bounds.size.height) * pulse;
    let (sin, cos) = (delta * std::f32::consts::TAU).sin_cos();
    let mut path = PathBuilder::fill();
    for (i, ((ax, ay), (bx, by))) in SHAPES[a].into_iter().zip(SHAPES[b]).enumerate() {
        let nx = (ax + (bx - ax) * t) / 100.0 - 0.5;
        let ny = (ay + (by - ay) * t) / 100.0 - 0.5;
        let at = center + point(px((nx * cos - ny * sin) * w), px((nx * sin + ny * cos) * h));
        if i == 0 { path.move_to(at) } else { path.line_to(at) }
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// Ease-out cubic curve matching MD3 Expressive spatial deceleration.
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Fades an element in while it moves down (or up) into place.
pub fn enter<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>, how: &Entrance) -> AnyElement {
    let how = how.clone();
    el.with_animation(id, Animation::new(Duration::from_millis(how.duration.max(1).into())), move |el, progress| {
        let (opacity, offset) = how.at(progress);
        // Both margins, so it also works for elements placed from the bottom.
        el.opacity(opacity).mt(px(offset)).mb(px(-offset))
    })
    .into_any_element()
}

/// Full size of the reply dot, and how long one breath takes (`.stream-dot`).
pub const REPLY_DOT: f32 = 10.0;
pub const REPLY_DOT_PULSE: Duration = Duration::from_millis(1400);

/// Size of the reply dot at `phase` (0 to 1) of its breath.
pub fn reply_dot_size(phase: f32) -> f32 {
    let wave = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
    REPLY_DOT * (0.82 + 0.18 * wave)
}

/// The breathing dot shown while a reply is awaited.
pub fn reply_dot(id: impl Into<ElementId>, color: impl Into<Hsla>) -> AnyElement {
    div()
        .size(px(REPLY_DOT))
        .flex()
        .items_center()
        .justify_center()
        .child(div().flex_none().rounded_full().bg(color.into()).with_animation(
            id,
            activity_animation(REPLY_DOT_PULSE),
            |el, phase| el.size(px(reply_dot_size(phase))),
        ))
        .into_any_element()
}

/// Three staggered bouncing dots shown inside the typing bubble while the assistant is working.
pub fn typing_dots(id: impl AsRef<str>, color: impl Into<Hsla>, reduce_motion: bool) -> AnyElement {
    const DOT_SIZE: f32 = 6.5;
    const DOT_GAP: f32 = 5.0;
    const PERIOD: Duration = Duration::from_millis(1200);
    let color: Hsla = color.into();
    let base_id = id.as_ref();
    let mut row = div().flex().items_center().gap(px(DOT_GAP)).h(px(16.0));
    for (idx, offset) in [0.0_f32, 0.18, 0.36].into_iter().enumerate() {
        let dot = div().flex_none().size(px(DOT_SIZE)).rounded_full().bg(color);
        if reduce_motion {
            row = row.child(dot.opacity(0.55));
        } else {
            row = row.child(dot.relative().with_animation(
                SharedString::from(format!("{base_id}-{idx}")),
                activity_animation(PERIOD),
                move |el, phase| {
                    let local = (phase - offset).rem_euclid(1.0);
                    // Smooth pulse over the first half of the cycle, resting for the second half.
                    let lift = if local < 0.5 {
                        (local * 2.0 * std::f32::consts::PI).sin()
                    } else {
                        0.0
                    };
                    el.top(px(-3.5 * lift)).opacity(0.35 + 0.6 * lift)
                },
            ));
        }
    }
    row.into_any_element()
}

/// Chevron of something that opens. It turns from right to down when `open` changes.
#[derive(IntoElement)]
pub struct Chevron {
    id: ElementId,
    open: bool,
    size: f32,
    color: Hsla,
}

impl Chevron {
    const TURN: Duration = Duration::from_millis(220);
}

pub fn chevron_icon(id: impl Into<ElementId>, open: bool, size: f32, color: impl Into<Hsla>) -> Chevron {
    Chevron { id: id.into(), open, size, color: color.into() }
}

impl RenderOnce for Chevron {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = self.open;
        let still = cx.reduce_motion();
        let slide = window.use_keyed_state(self.id, cx, |_, _| Slide::timed(f32::from(u8::from(open)), Self::TURN, Self::TURN));
        let (turned, moving) = slide.update(cx, |slide, _| {
            if still {
                slide.hold(f32::from(u8::from(open)));
            }
            (slide.sample(open, Instant::now()), slide.running())
        });
        if moving {
            window.request_animation_frame();
        }
        icon("chevron-right", self.size, self.color)
            .with_transformation(Transformation::rotate(percentage(0.25 * turned)))
    }
}

/// Fades in something that has just appeared.
pub fn fade_in<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>) -> AnyElement {
    el.with_animation(id, Animation::new(Duration::from_millis(200)), |el, progress| el.opacity(progress)).into_any_element()
}

/// A finger or the mouse button that went down on a [`drag_area`].
pub struct DragStep {
    pub phase: gpui::TouchPhase,
    pub position: gpui::Point<gpui::Pixels>,
}

thread_local! {
    /// The [`drag_area`] being dragged. It keeps the drag when the pointer leaves it.
    static DRAGGED: RefCell<Option<SharedString>> = const { RefCell::new(None) };
}

/// Covers its parent and follows a finger or the mouse from where it went down until it is let go.
pub fn drag_area(id: SharedString, on_drag: impl Fn(DragStep, &mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
        move |_, hitbox, window, _| follow_drag(id, hitbox, window, on_drag),
    )
    .absolute()
    .inset_0()
}

/// What a [`drag_area`] does, for a hitbox anywhere. Call it while painting.
pub fn follow_drag(
    id: SharedString,
    hitbox: gpui::Hitbox,
    window: &mut Window,
    on_drag: impl Fn(DragStep, &mut Window, &mut App) + 'static,
) {
    use gpui::TouchPhase;
    let step = std::rc::Rc::new(move |phase, position, pass: gpui::DispatchPhase, window: &mut Window, cx: &mut App| {
        if phase == TouchPhase::Started {
            if !pass.bubble() || !hitbox.is_hovered(window) {
                return;
            }
            DRAGGED.set(Some(id.clone()));
        } else if !pass.capture() || DRAGGED.with_borrow(|dragged| dragged.as_ref() != Some(&id)) {
            return;
        }
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            DRAGGED.set(None);
        }
        on_drag(DragStep { phase, position }, window, cx);
        window.prevent_default();
        cx.stop_propagation();
    });
    let touch = step.clone();
    window.on_mouse_event(move |event: &gpui::TouchDragEvent, pass, window, cx| {
        touch(event.phase, event.position, pass, window, cx);
    });
    let down = step.clone();
    window.on_mouse_event(move |event: &gpui::MouseDownEvent, pass, window, cx| {
        if event.button == MouseButton::Left {
            down(TouchPhase::Started, event.position, pass, window, cx);
        }
    });
    let moved = step.clone();
    window.on_mouse_event(move |event: &gpui::MouseMoveEvent, pass, window, cx| {
        let phase = if event.dragging() { TouchPhase::Moved } else { TouchPhase::Cancelled };
        moved(phase, event.position, pass, window, cx);
    });
    window.on_mouse_event(move |event: &gpui::MouseUpEvent, pass, window, cx| {
        if event.button == MouseButton::Left {
            step(TouchPhase::Ended, event.position, pass, window, cx);
        }
    });
}

/// Covers its parent and reports a finger held still on it. Taps and scrolling pass through.
pub fn long_press_area(on_press: impl Fn(gpui::Point<gpui::Pixels>, &mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &gpui::LongPressEvent, phase, window, cx| {
                if phase.bubble() && event.phase == gpui::TouchPhase::Started && hitbox.is_hovered(window) {
                    window.prevent_default();
                    cx.stop_propagation();
                    on_press(event.start_position, window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// How wide the content can be: the window without a notch or rounded corners at its sides.
pub(super) fn usable_width(window: &Window) -> f32 {
    let insets = window.insets().effective();
    f32::from(window.viewport_size().width - insets.left - insets.right)
}

thread_local! {
    /// Where a finger came down while a list was still gliding.
    static CAUGHT: Cell<Option<gpui::Point<gpui::Pixels>>> = const { Cell::new(None) };
}

/// Lets a bar react to a tap while a list beside it still glides. GPUI only stops the list then, which
/// is right for a tap on the list itself. Has to be the last child, so it lies over the buttons.
pub fn tap_while_gliding() -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &gpui::ScrollEvent, phase, window, cx| {
                if !phase.capture() || !hitbox.is_hovered(window) {
                    return;
                }
                let still = event.delta.pixel_delta(px(1.0)) == gpui::Point::default();
                match event.touch_phase {
                    // An ordinary pan starts with the distance it has already gone.
                    gpui::TouchPhase::Started if still => CAUGHT.set(Some(event.position)),
                    gpui::TouchPhase::Ended if CAUGHT.take() == Some(event.position) => {
                        let (button, position) = (MouseButton::Left, event.position);
                        window.defer(cx, move |window, cx| {
                            let down = gpui::MouseDownEvent { button, position, click_count: 1, ..Default::default() };
                            window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
                            let up = gpui::MouseUpEvent { button, position, click_count: 1, ..Default::default() };
                            window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
                        });
                    }
                    _ => CAUGHT.set(None),
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// Floating menu surface (`.popup`).
pub fn popup(id: impl Into<ElementId>, t: &ThemeTokens) -> Stateful<Div> {
    let menu = t.menu();
    div()
        .id(id)
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .p(px(menu.padding))
        .flex()
        .flex_col()
        .gap(px(menu.gap))
        .rounded(px(t.radius(menu.radius)))
        .bg(t.color(menu.background))
        .border_1()
        .border_color(alpha(t.text, if t.dark { 0.12 } else { 0.07 }))
        .text_color(t.text)
        .text_size(px(menu.font_size))
        .shadow(t.shadow(menu.shadow))
}

/// Menus and bottom sheets show the same selection under the pointer or a finger.
pub(super) fn choice_state(row: Stateful<Div>, picked: bool, t: &ThemeTokens) -> Stateful<Div> {
    if picked {
        row.bg(t.accent_surface)
            .text_color(t.accent_surface_foreground)
            .hover(|s| s.bg(mix(t.accent, t.accent_surface, 0.07)))
            .active(|s| s.bg(mix(t.accent, t.accent_surface, 0.14)))
    } else {
        row.hover(|s| s.bg(t.hover_overlay())).active(|s| s.bg(t.press_overlay()))
    }
}

/// One row of a [`popup`].
pub fn popup_row(
    id: impl Into<ElementId>,
    pressed: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let menu = t.menu();
    div()
        .id(id)
        .w_full()
        .px(px(menu.row_padding_x))
        .py(px(menu.row_padding_y))
        .flex()
        .items_center()
        .gap(px(menu.row_gap))
        .rounded(px(t.radius(menu.row_radius)))
        .line_height(px(menu.row_line_height))
        .whitespace_nowrap()
        .map(|row| choice_state(row, pressed, t))
        .on_pick(on_click)
}

/// Rows to choose from: a menu beside its button, or a sheet on a phone. `close` drops the state that
/// shows it, and rows that end the choice call [`TavcodeApp::dismiss`].
#[allow(clippy::too_many_arguments)]
pub fn dropdown(
    app: &TavcodeApp,
    id: &'static str,
    title: impl Into<SharedString>,
    sheet: SheetHandle,
    close: fn(&mut TavcodeApp),
    place: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    rows: Vec<AnyElement>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    if app.phone.active() {
        let clear = cx.listener(move |this: &mut TavcodeApp, _: &(), _, cx| {
            close(this);
            cx.notify();
        });
        return Sheet::new(id, sheet, t, move |window, cx| clear(&(), window, cx))
            .title(title)
            .child(sheet_rows(rows))
            .into_any_element();
    }
    let menu = place(popup(id, t)).on_mouse_down_out(cx.listener(move |this, _, _, cx| {
        close(this);
        this.dropdown_closed_at = Some(Instant::now());
        cx.notify();
    }));
    let menu = bouncy_box(SharedString::from(format!("{id}-bounce")), menu).children(rows);
    deferred(enter(menu, SharedString::from(format!("{id}-in")), &t.motion().context_card))
    .with_priority(3)
    .into_any_element()
}

impl TavcodeApp {
    /// Whether a click on the button of a menu should open it, and not only end the press that closed it.
    pub(super) fn may_open_dropdown(&mut self) -> bool {
        self.dropdown_closed_at.take().is_none_or(|at| at.elapsed() > Duration::from_millis(400))
    }

    /// Closes a [`dropdown`] from one of its rows.
    pub fn dismiss(&mut self, sheet: &SheetHandle, close: fn(&mut Self), window: &mut Window) {
        if self.phone.active() {
            sheet.close(window);
        } else {
            close(self);
        }
    }
}

/// Thin quota bar filled to `percent`.
pub fn quota_track(percent: f64, height: f32, t: &ThemeTokens) -> Div {
    div().w_full().h(px(height)).rounded(px(4.0)).bg(alpha(t.text, 0.09)).child(
        div()
            .h_full()
            .rounded(px(4.0))
            .w(gpui::relative((percent / 100.0).clamp(0.0, 1.0) as f32))
            .bg(mix(t.accent, t.muted, 0.8)),
    )
}

/// Makes a child of a scrolling column as wide as its content. Scrolling only counts how far the
/// direct children reach, and a column would otherwise squeeze them to its own width.
pub fn full_width_of_content<E: gpui::Styled>(child: E) -> E {
    child.flex_none().self_start().min_w_full()
}

#[gpui::test]
fn wide_content_scrolls_sideways(cx: &mut gpui::TestAppContext) {
    struct Wide(gpui::ScrollHandle);
    impl gpui::Render for Wide {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let cells = div().flex().children((0..10).map(|_| div().w(px(100.0)).h(px(20.0)).flex_none()));
            div()
                .id("wide")
                .track_scroll(&self.0)
                .w(px(300.0))
                .h(px(100.0))
                .overflow_scroll()
                .flex()
                .flex_col()
                .child(full_width_of_content(div()).child(cells))
        }
    }
    let scroll = gpui::ScrollHandle::new();
    let (_, cx) = cx.add_window_view(|_, _| Wide(scroll.clone()));
    cx.run_until_parked();
    assert_eq!(scroll.max_offset().x, px(700.0));
}

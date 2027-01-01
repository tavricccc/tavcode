//! Buttons, switches and the pill of side-by-side options, with the states every screen shares.

use crate::platform::Haptic;
use crate::theme::ThemeTokens;
use crate::ui::parts::{Tactile, alpha, loader, mix};
use crate::ui::slide::Slide;
use gpui::{
    App, Bounds, ClickEvent, Div, ElementId, FontWeight, Hsla, Pixels, Rgba, SharedString, Stateful, Window,
    canvas, div, fill, point, prelude::*, px, rgb, size, svg,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtnVariant {
    Secondary,
    Filled,
    Tonal,
    Danger,
    DangerFilled,
    Text,
}

impl BtnVariant {
    fn colors(self, t: &ThemeTokens) -> (Hsla, Rgba) {
        match self {
            Self::Secondary => (t.secondary.into(), t.secondary_foreground),
            Self::Filled => (t.accent.into(), t.accent_foreground),
            Self::Tonal => (t.accent_surface.into(), t.accent_surface_foreground),
            Self::Danger => (alpha(t.error, 0.14), t.error),
            Self::DangerFilled => (t.error.into(), rgb(0xFFFFFF)),
            Self::Text => (gpui::transparent_black(), t.accent),
        }
    }
}

impl BtnVariant {
    fn haptic(self) -> Haptic {
        match self {
            Self::Filled => Haptic::Medium,
            Self::Danger | Self::DangerFilled => Haptic::Warning,
            Self::Secondary | Self::Tonal | Self::Text => Haptic::Light,
        }
    }
}

/// `background` with some of the text colour over it, for a button under the pointer or a finger.
fn tinted(background: Hsla, text: Rgba, share: f32) -> Hsla {
    if background.a == 0.0 { alpha(text, share) } else { mix(text, background.into(), share).into() }
}

type Click = dyn Fn(&ClickEvent, &mut Window, &mut App);

fn shell(id: SharedString, variant: BtnVariant, disabled: bool, t: &ThemeTokens, on_click: Box<Click>) -> Stateful<Div> {
    let (background, text) = variant.colors(t);
    let (hover, pressed) = (tinted(background, text, 0.08), tinted(background, text, 0.18));
    div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .bg(background)
        .text_color(text)
        .map(|s| {
            if disabled {
                s.opacity(0.45)
            } else {
                s.hover(move |h| h.bg(hover)).active(move |a| a.bg(pressed)).on_felt(variant.haptic(), on_click)
            }
        })
}

/// A labelled button. While `busy` it keeps its width, turns and takes no taps.
#[allow(clippy::too_many_arguments)]
pub fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    icon: Option<&str>,
    variant: BtnVariant,
    small: bool,
    disabled: bool,
    busy: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = t.controls();
    let id = id.into();
    let (_, text) = variant.colors(t);
    let (height, padding, font) = if small {
        (c.small_button_height, c.small_button_padding_x, c.small_button_font_size)
    } else {
        (c.button_height, c.button_padding_x, c.button_font_size)
    };
    let spinner = SharedString::from(format!("{id}-busy"));
    shell(id, variant, disabled || busy, t, Box::new(on_click))
        .rounded(px(t.control_radius()))
        .when(busy, |s| s.opacity(0.8))
        .h(px(height))
        .px(px(padding))
        .text_size(px(font))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(c.button_gap))
                .when(busy, |s| s.opacity(0.0))
                .when_some(icon, |el, path| {
                    el.child(svg().path(crate::icons::svg_path(path)).size(px(c.button_icon_size)).flex_none().text_color(text))
                })
                .child(label.into()),
        )
        .when(busy, |s| {
            s.child(div().absolute().inset_0().flex().items_center().justify_center().child(loader(spinner, c.icon_size, text, t)))
        })
}

/// A button with only an icon, round unless the theme is plain.
pub fn icon_only(
    id: impl Into<SharedString>,
    icon: &'static str,
    variant: BtnVariant,
    small: bool,
    disabled: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = t.controls();
    let (_, text) = variant.colors(t);
    let size = if small { c.small_button_height } else { c.button_height };
    shell(id.into(), variant, disabled, t, Box::new(on_click))
        .size(px(size))
        .rounded(px(t.pill_radius(size)))
        .child(svg().path(crate::icons::svg_path(icon)).size(px(c.icon_size)).flex_none().text_color(text))
}

/// A switch whose thumb slides.
#[derive(IntoElement)]
pub struct Switch {
    id: SharedString,
    on: bool,
    disabled: bool,
    theme: ThemeTokens,
    on_click: Box<Click>,
}

pub fn switch(
    id: impl Into<SharedString>,
    on: bool,
    disabled: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Switch {
    Switch { id: id.into(), on, disabled, theme: t.clone(), on_click: Box::new(on_click) }
}

/// Where a slide kept under `id` is on its way to `target`. Asks for frames while it moves.
pub(super) fn slide_to(id: ElementId, target: f32, window: &mut Window, cx: &mut App) -> f32 {
    const MOVE: Duration = Duration::from_millis(240);
    let still = cx.reduce_motion();
    let slide = window.use_keyed_state(id, cx, |_, _| Slide::timed(target, MOVE, MOVE));
    let (at, moving) = slide.update(cx, |slide, _| {
        if still {
            slide.hold(target);
        }
        (slide.to(target, Instant::now()), slide.running())
    });
    if moving {
        window.request_animation_frame();
    }
    at
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let c = t.controls();
        let slide = ElementId::from(SharedString::from(format!("{}-slide", self.id)));
        let at = slide_to(slide, f32::from(u8::from(self.on)), window, cx);
        let travel = c.switch_width - c.switch_thumb_size - c.switch_inset * 2.0;
        let on_click = self.on_click;
        div()
            .id(self.id)
            .relative()
            .flex_none()
            .w(px(c.switch_width))
            .h(px(c.switch_height))
            .rounded_full()
            .bg(mix(t.accent, t.input, at))
            .map(|s| {
                if self.disabled {
                    return s.opacity(0.45);
                }
                s.active(|s| s.opacity(0.8)).on_tap(on_click)
            })
            .child(
                div()
                    .absolute()
                    .top(px((c.switch_height - c.switch_thumb_size) / 2.0))
                    .left(px(c.switch_inset + travel * at))
                    .size(px(c.switch_thumb_size))
                    .rounded_full()
                    // Phones have a white thumb either way.
                    .bg(if t.is_compact() { rgb(0xFFFFFF) } else { mix(t.accent_foreground, rgb(0xFFFFFF), at) }),
            )
    }
}

/// Where each of the options stands, measured in the frame that draws the pill.
pub type SegmentBounds = Rc<RefCell<Vec<Bounds<Pixels>>>>;

/// Put this in option `at`, which has to be `relative`.
pub fn measure_segment(bounds: SegmentBounds, at: usize) -> impl IntoElement {
    canvas(
        move |place, _, _| {
            if let Some(slot) = bounds.borrow_mut().get_mut(at) {
                *slot = place;
            }
        },
        |_, _, _, _| (),
    )
    .absolute()
    .inset_0()
}

/// The filled pill behind the active option. It slides when another becomes active.
/// Has to come before the options in a `relative` parent.
#[derive(IntoElement)]
pub struct SegmentPill {
    pub id: ElementId,
    pub at: usize,
    pub bounds: SegmentBounds,
    pub color: Rgba,
    pub radius: f32,
}

impl RenderOnce for SegmentPill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let at = slide_to(self.id, self.at as f32, window, cx);
        let (bounds, color, radius) = (self.bounds, self.color, px(self.radius));
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let bounds = bounds.borrow();
                let last = bounds.len().saturating_sub(1);
                let (from, to) = ((at.floor().max(0.0) as usize).min(last), (at.ceil().max(0.0) as usize).min(last));
                let (Some(from), Some(to)) = (bounds.get(from), bounds.get(to)) else { return };
                let share = at.fract();
                let between = |a: Pixels, b: Pixels| a + (b - a) * share;
                let pill = Bounds::new(
                    point(between(from.origin.x, to.origin.x), from.origin.y),
                    size(between(from.size.width, to.size.width), from.size.height),
                );
                window.paint_quad(fill(pill, color).corner_radii(radius.min(pill.size.height / 2.0)));
            },
        )
        .absolute()
        .inset_0()
    }
}

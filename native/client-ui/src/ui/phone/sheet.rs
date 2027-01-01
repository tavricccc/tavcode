//! Panel that comes up from the bottom of the screen (`BottomSheet.tsx`). A tap beside it, the back
//! gesture or a pull down closes it, and it slides away before its content goes.

use crate::ui::shapes::Smooth;
use crate::ui::parts::Tactile;
use crate::theme::ThemeTokens;
use crate::ui::parts::{alpha, choice_state, icon, icon_button};
use crate::ui::slide::Slide;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla, HitboxBehavior, MouseButton, Pixels, Point,
    SharedString, Stateful, TouchDragEvent, TouchPhase, Window, anchored, canvas, deferred, div, point,
    prelude::*, px,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Above menus and dialogs, so a sheet opened from one covers it.
const PRIORITY: usize = 70;
/// How far a pull has to go to close, or how far and fast.
const PULL_TO_CLOSE: f32 = 84.0;
const FLICK_TO_CLOSE: (f32, f32) = (24.0, 550.0);

thread_local! {
    /// Sheets of the frame being drawn, the topmost last.
    static OPEN: RefCell<Vec<SheetHandle>> = const { RefCell::new(Vec::new()) };
}

/// Starts a frame. Every sheet still open adds itself while it is drawn.
pub fn begin_frame() {
    OPEN.with_borrow_mut(Vec::clear);
}

/// Closes the topmost sheet. `false` when none is open.
pub fn close_top(window: &mut Window) -> bool {
    let top = OPEN.with_borrow(|open| open.last().cloned());
    top.inspect(|sheet| sheet.close(window)).is_some()
}

/// Lets the content of a sheet close it.
#[derive(Clone, Default)]
pub struct SheetHandle(Rc<Cell<bool>>);

impl SheetHandle {
    pub fn close(&self, window: &mut Window) {
        self.0.set(true);
        window.refresh();
    }
}

#[derive(Clone, Copy)]
pub enum SheetHeight {
    /// As tall as its content.
    Content,
    Fixed(f32),
    /// Up to the status bar.
    Full,
}

type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Sheet {
    id: SharedString,
    handle: SheetHandle,
    title: Option<SharedString>,
    actions: Vec<AnyElement>,
    height: SheetHeight,
    theme: ThemeTokens,
    /// Runs after the sheet has slid away and has to drop the state that shows it.
    on_close: OnClose,
    body: Vec<AnyElement>,
}

impl Sheet {
    pub fn new(
        id: impl Into<SharedString>,
        handle: SheetHandle,
        t: &ThemeTokens,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            handle,
            title: None,
            actions: Vec::new(),
            height: SheetHeight::Content,
            theme: t.clone(),
            on_close: Rc::new(on_close),
            body: Vec::new(),
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Buttons in front of the close button. Only shown with a title.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    pub fn height(mut self, height: SheetHeight) -> Self {
        self.height = height;
        self
    }
}

impl ParentElement for Sheet {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.body.extend(elements);
    }
}

struct Motion {
    handle: SheetHandle,
    shown: Slide,
    pulled: Slide,
    drag: Option<(Point<Pixels>, Instant)>,
    /// Whether the last frame found it open. The keyboard goes away when this changes.
    open: bool,
    closing: bool,
    closed: bool,
    /// Measured while drawing, because content decides it.
    height: Rc<Cell<f32>>,
}

impl RenderOnce for Sheet {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let style = &t.ui.components.phone;
        let handle = self.handle;
        OPEN.with_borrow_mut(|open| open.push(handle.clone()));

        let motion = window.use_keyed_state(self.id.clone(), cx, |_, _| Motion {
            handle: handle.clone(),
            shown: Slide::timed(0.0, Duration::from_millis(360), Duration::from_millis(240)),
            pulled: Slide::new(0.0),
            drag: None,
            open: false,
            closing: false,
            closed: false,
            height: Rc::default(),
        });
        let still = cx.reduce_motion();
        let now = Instant::now();
        let (shown, pulled, moving, measured, done, turned) = motion.update(cx, |m, _| {
            // Buttons of the last frame hold the handle of the last frame.
            let asked = std::mem::replace(&mut m.handle, handle.clone());
            m.closing |= asked.0.get();
            let turned = std::mem::replace(&mut m.open, !m.closing) == m.closing;
            if still {
                m.shown.hold(if m.closing { 0.0 } else { 1.0 });
            }
            let shown = m.shown.sample(!m.closing, now);
            let resting = if m.drag.is_some() || m.closing { m.pulled.target() } else { 0.0 };
            let pulled = m.pulled.to(resting, now);
            let done = m.closing && shown <= 0.0 && !m.closed;
            m.closed |= done;
            (shown, pulled, m.shown.running() || m.pulled.running(), m.height.clone(), done, turned)
        });
        if turned {
            window.defer(cx, |window, cx| window.blur(cx));
        }
        if done {
            let close = self.on_close;
            window.defer(cx, move |window, cx| {
                close(window, cx);
                window.refresh();
            });
        } else if moving {
            window.request_animation_frame();
        }

        let (view, insets) = (window.viewport_size(), window.insets().effective());
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let room = view_h - f32::from(insets.top).max(12.0) - 8.0;
        let width = view_w.min(style.sheet_max_width);
        let height = match self.height {
            SheetHeight::Content => None,
            SheetHeight::Fixed(height) => Some((height + f32::from(insets.bottom)).min(room)),
            SheetHeight::Full => Some(room),
        };
        let tall = height.unwrap_or(if measured.get() > 0.0 { measured.get() } else { room });
        let shade = style.sheet_shade * shown * (1.0 - pulled / 360.0).clamp(0.15, 1.0);
        let beside = handle.clone();
        let button = handle.clone();
        let titled = self.title.is_some();
        let radius = px(t.radius(style.sheet_radius));
        let corners = gpui::Corners { top_left: radius, top_right: radius, ..Default::default() };

        let head = div()
            .relative()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div().flex_none().pt(px(7.0)).pb(px(if titled { 3.0 } else { 8.0 })).flex().justify_center().child(
                    div().w(px(34.0)).h(px(3.5)).rounded_full().bg(alpha(t.text_muted, 0.38)),
                ),
            )
            .when_some(self.title, |el, title| {
                el.child(
                    div()
                        .min_h(px(style.top_button_size))
                        .pl(px(16.0))
                        .pr(px(6.0))
                        .border_b_1()
                        .border_color(alpha(t.text, 0.07))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(style.sheet_title_font_size))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        // Keeps the buttons free of the drag area below.
                        .child(div().w(px(style.top_button_size * (1 + self.actions.len()) as f32))),
                )
            })
            .child(pull_area(motion.clone()))
            .when(titled, |el| {
                el.child(
                    div()
                        .absolute()
                        .right(px(6.0))
                        .bottom_0()
                        .h(px(style.top_button_size))
                        .flex()
                        .items_center()
                        .children(self.actions)
                        .child(icon_button("sheet-close", "x", "關閉", style.top_button_size, false, &t, move |_, window, _| {
                            button.close(window);
                        })),
                )
            });

        let panel = div()
            .id("sheet")
            .occlude()
            .absolute()
            .left(px((view_w - width) / 2.0))
            .bottom(px(-(pulled + (1.0 - shown) * tall)))
            .w(px(width))
            .map(|el| match height {
                Some(height) => el.h(px(height)),
                None => el.max_h(px(room)),
            })
            .pb(insets.bottom)
            .smooth_corners(corners, t.canvas)
            .text_color(t.text)
            .shadow(t.shadow(tavcode_ui_bundle::ShadowToken::Dialog))
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                super::blur_beside_input(window, cx);
                cx.stop_propagation();
            })
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(canvas(move |bounds, _, _| measured.set(bounds.size.height.into()), |_, _, _, _| ()).absolute().inset_0())
            .child(head)
            .map(|el| match height {
                Some(_) => el.child(div().flex_1().min_h_0().w_full().flex().flex_col().children(self.body)),
                None => el.child(
                    crate::ui::bounce::bouncy_box("sheet-body-bounce", div().id("sheet-body").min_h_0().w_full().overflow_y_scroll().flex().flex_col()).children(self.body),
                ),
            });

        deferred(
            anchored().position(point(px(0.0), px(0.0))).child(
                div()
                    .id(self.id)
                    .occlude()
                    .relative()
                    .w(view.width)
                    .h(view.height)
                    .overflow_hidden()
                    .bg(Hsla { h: 0.0, s: 0.0, l: 0.0, a: shade })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        beside.close(window);
                    })
                    .child(panel),
            ),
        )
        .with_priority(PRIORITY)
    }
}

/// The top of a sheet follows the finger. A tap on the handle itself closes.
fn pull_area(motion: gpui::Entity<Motion>) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                if !phase.bubble() {
                    return;
                }
                let started = event.phase == TouchPhase::Started;
                // The sheet moves away under the finger, so only the start has to be on it.
                if !(if started { hitbox.is_hovered(window) } else { motion.read(cx).drag.is_some() }) {
                    return;
                }
                let on_handle = event.start_position.y < bounds.top() + px(16.0);
                motion.update(cx, |m, _| {
                    let Some((from, since)) = m.drag.filter(|_| !started) else {
                        m.drag = Some((event.start_position, Instant::now()));
                        return;
                    };
                    let pulled = f32::from(event.position.y - from.y);
                    m.pulled.hold(pulled.max(0.0));
                    if matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                        m.drag = None;
                        let speed = pulled / since.elapsed().as_secs_f32().max(0.001);
                        let flicked = pulled > FLICK_TO_CLOSE.0 && speed > FLICK_TO_CLOSE.1;
                        let tapped = on_handle && pulled.abs() < 6.0;
                        m.closing |= event.phase == TouchPhase::Ended && (pulled > PULL_TO_CLOSE || flicked || tapped);
                    }
                });
                window.prevent_default();
                cx.stop_propagation();
                window.refresh();
            });
        },
    )
    .absolute()
    .inset_0()
}

/// Space around the rows of a sheet.
pub fn sheet_rows(rows: impl IntoIterator<Item = AnyElement>) -> impl IntoElement {
    div().w_full().flex_none().px(px(10.0)).pt(px(8.0)).pb(px(14.0)).flex().flex_col().gap(px(2.0)).children(rows)
}

/// One choice of a sheet (`.bs-option`).
pub fn sheet_row(
    id: impl Into<ElementId>,
    symbol: Option<&str>,
    picked: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<gpui::Div> {
    let style = &t.ui.components.phone;
    let color = if picked { t.accent_surface_foreground } else { t.text };
    div()
        .id(id)
        .w_full()
        .min_h(px(style.sheet_row_height))
        .px(px(style.sheet_row_padding_x))
        .py(px(8.0))
        .rounded(px(t.radius(style.sheet_row_radius)))
        .flex()
        .items_center()
        .gap(px(12.0))
        .text_size(px(style.sheet_font_size))
        .text_color(color)
        .map(|row| choice_state(row, picked, t))
        .when(picked, |s| s.font_weight(FontWeight::MEDIUM))
        .on_pick(on_click)
        .children(symbol.map(|name| icon(name, 18.0, if picked { color } else { t.text_muted })))
}

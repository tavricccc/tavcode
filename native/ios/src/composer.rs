//! Lays out a UIKit text editor as a GPUI element.

use futures_util::StreamExt;
use gpui::{Context, EventEmitter, Rgba, Task, Window, canvas, prelude::*};
use tavcode_ios_system::text_view::{TextView, TextViewEvent, TextViewOptions, TextViewStyle};

use crate::theme::Theme;

pub struct NativeInput {
    view: TextView,
    style: TextViewStyle,
    _events: Task<()>,
}

impl EventEmitter<TextViewEvent> for NativeInput {}

impl NativeInput {
    pub fn new(
        label: &str,
        font_size: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> tavcode_ios_system::Result<Self> {
        let style = style(&Theme::of(window), font_size);
        let (view, mut events) = TextView::new(&TextViewOptions {
            style: style.clone(),
            autocorrect: true,
            label: label.to_owned(),
        })?;
        let events = cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                let updated = this.update(cx, |_, cx| {
                    cx.emit(event);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            view,
            style,
            _events: events,
        })
    }

    pub fn view(&self) -> &TextView {
        &self.view
    }
}

impl Render for NativeInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = style(&Theme::of(window), self.style.font_size);
        if style != self.style {
            self.view.set_style(&style);
            self.style = style;
        }
        let this = cx.entity();
        canvas(
            |_, _, _| {},
            move |bounds, _, _, cx| {
                this.read(cx).view.set_frame(
                    bounds.origin.x.into(),
                    bounds.origin.y.into(),
                    bounds.size.width.into(),
                    bounds.size.height.into(),
                )
            },
        )
        .size_full()
    }
}

fn style(theme: &Theme, font_size: f32) -> TextViewStyle {
    let components = |color: Rgba| [color.r, color.g, color.b, color.a];
    TextViewStyle {
        font_size,
        text: components(theme.text),
        accent: components(theme.accent),
    }
}

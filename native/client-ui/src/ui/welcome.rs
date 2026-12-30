//! First launch on clients that need a remote computer.
use super::TavcodeApp;
use crate::{icons::brand_logo_image, theme::font_sans};
use gpui::{Context, Div, Edges, FontWeight, Pixels, Stateful, div, img, prelude::*, px};

impl TavcodeApp {
    pub(super) fn render_welcome(
        &self,
        insets: Edges<Pixels>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = &self.theme;
        let help = self.show_pairing_help;
        let content = div().w_full().flex().flex_col().items_center();
        let content = if help {
            content
                .child(
                    div()
                        .text_size(px(23.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("在電腦上取得配對碼"),
                )
                .child(
                    div()
                        .mt(px(20.0))
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .children(
                            ["開啟 tavcode 設定", "選擇「裝置與連線」", "點選「產生配對碼」"]
                                .into_iter()
                                .enumerate()
                                .map(|(i, step)| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(12.0))
                                        .child(
                                            div()
                                                .size(px(28.0))
                                                .rounded_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .bg(t.accent_surface)
                                                .text_color(t.accent_surface_foreground)
                                                .child((i + 1).to_string()),
                                        )
                                        .child(step)
                                }),
                        ),
                )
        } else {
            content
                .child(img(brand_logo_image()).size(px(68.0)))
                .child(
                    div()
                        .mt(px(16.0))
                        .text_size(px(30.0))
                        .line_height(px(36.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("tavcode"),
                )
                .child(
                    div()
                        .mt(px(8.0))
                        .line_height(px(24.0))
                        .text_color(t.text_muted)
                        .child("與電腦配對，繼續你的對話"),
                )
        };
        div()
            .id("welcome")
            .size_full()
            .bg(t.canvas)
            .text_color(t.text)
            .font(font_sans())
            .text_size(px(16.0))
            .pt(insets.top)
            .pb(insets.bottom)
            .pl(insets.left + px(20.0))
            .pr(insets.right + px(20.0))
            .flex()
            .flex_col()
            .items_center()
            .overflow_y_scroll()
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .max_w(px(320.0))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .py(px(16.0))
                    .child(content)
                    .child(
                        div()
                            .id("pairing-help")
                            .mt(px(24.0))
                            .h(px(48.0))
                            .w_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(t.radius(24.0)))
                            .bg(t.accent)
                            .text_color(t.accent_foreground)
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .active(|s| s.opacity(0.8))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_pairing_help = !app.show_pairing_help;
                                cx.notify();
                            }))
                            .child(if help { "返回" } else { "如何取得配對碼？" }),
                    ),
            )
    }
}

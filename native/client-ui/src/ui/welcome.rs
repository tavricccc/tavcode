//! First launch on clients that need a remote computer.
use crate::ui::parts::Tactile;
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
        let help = self.remote.help;
        let saved = self.paired_hosts.group_id.as_deref();
        let busy = self.remote.busy;
        if saved.is_some() {
            return div().id("group-launch").size_full().relative().bg(t.canvas)
                .flex().items_center().justify_center()
                .child(img(brand_logo_image()).size(px(52.0)))
                .when(self.remote.retry || self.remote.confirm_forget, |el| el.child(
                    div().absolute().bottom(insets.bottom + px(24.0)).flex().gap(px(24.0))
                        .text_color(t.text_muted)
                        .child(quiet_action("retry-group", "重試", t)
                            .on_tap(cx.listener(|app, _, _, cx| app.pair(cx))))
                        .child(quiet_action("leave-group", if self.remote.confirm_forget { "確認離開群組" } else { "離開群組" }, t)
                            .on_tap(cx.listener(|app, _, _, cx| app.forget_pairing(cx))))
                ));
        }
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
                    div().mt(px(20.0)).flex().flex_col().gap(px(12.0)).children(
                        [
                            "開啟 tavcode 設定",
                            "選擇「裝置與連線」",
                            "點選「產生配對碼」",
                        ]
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
                .child(img(brand_logo_image()).size(px(52.0)))
                .when(self.remote.manual, |el| {
                    el.children(
                        [
                            ("電腦網址", &self.peer_url_input),
                            ("8 碼配對碼", &self.peer_code_input),
                        ]
                        .into_iter()
                        .map(|(label, input)| {
                            div()
                                .w_full()
                                .mt(px(16.0))
                                .text_size(t.font(14.0))
                                .child(label)
                                .child(
                                    div()
                                        .mt(px(6.0))
                                        .w_full()
                                        .h(px(46.0))
                                        .px(px(14.0))
                                        .flex()
                                        .items_center()
                                        .overflow_hidden()
                                        .rounded(px(t.control_radius()))
                                        .border_1()
                                        .border_color(t.border)
                                        .text_size(px(16.0))
                                        .child(input.clone()),
                                )
                        }),
                    )
                })
                .when(saved.is_none() && !busy, |el| {
                    el.child(quiet_action("scan-pair", "掃描配對 QR Code", t).mt(px(8.0)).text_color(t.accent)
                        .on_tap(cx.listener(|_, _, window, cx| {
                            window.blur(cx);
                            let Some(scan) = crate::platform::platform().pairing_scanner() else { return };
                            cx.spawn(async move |this, cx| {
                                let result = scan.await.and_then(|raw| {
                                    raw.map(|s| crate::pairing::parse_remote_pairing(&s, "")).transpose()
                                });
                                let _ = this.update(cx, |app, cx| {
                                    match result {
                                        Ok(Some(pair)) => {
                                            // Show the destination for confirmation before redeeming.
                                            app.peer_url_input.update(cx, |i, cx| i.set_text(pair.host_urls[0].clone(), cx));
                                            app.peer_code_input.update(cx, |i, cx| i.set_text(pair.pairing_code, cx));
                                            app.remote.manual = true;
                                            app.remote.error = None;
                                        }
                                        Ok(None) => return,
                                        Err(e) => app.remote.error = Some(format!("無法掃描：{e}")),
                                    }
                                    cx.notify();
                                });
                            }).detach();
                        })))
                })
                .when_some(self.remote.error.clone(), |el, error| {
                    el.child(div().mt(px(12.0)).text_size(t.font(14.0)).child(error))
                })
                .when(!self.remote.manual, |el| el.child(
                    quiet_action("manual-pair", "手動輸入", t)
                        .on_tap(cx.listener(|app, _, _, cx| { app.remote.manual = true; cx.notify(); }))
                ))
                .when(self.remote.manual, |el| el.child(
                    div()
                        .id("connect-host")
                        .mt(px(20.0))
                        .h(px(48.0))
                        .w_full()
                        .rounded(px(t.control_radius()))
                        .flex()
                        .justify_center()
                        .items_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .bg(t.accent)
                        .text_color(t.accent_foreground)
                        .when(busy, |s| s.opacity(0.6))
                        .active(|s| s.opacity(0.8))
                        .on_tap(cx.listener(|app, _, window, cx| {
                            if app.remote.busy
                                || app.peer_code_input.read(cx).submit_blocked_by_ime()
                                || app.peer_url_input.read(cx).submit_blocked_by_ime()
                            {
                                return;
                            }
                            window.blur(cx);
                            app.pair(cx);
                        }))
                        .child(if busy {
                            "連線中…"
                        } else if saved.is_some() {
                            "重新連線"
                        } else {
                            "配對並連線"
                        }),
                ))
        };
        let page = crate::ui::bounce::bouncy_box("welcome-bounce", div()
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
            .overflow_y_scroll())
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
                            .mt(px(12.0))
                            .h(px(48.0))
                            .w_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(t.control_radius()))
                            .text_color(t.text_muted)
                            .font_weight(FontWeight::SEMIBOLD)
                            .active(|s| s.opacity(0.8))
                            .on_tap(cx.listener(|app, _, window, cx| {
                                if app.remote.busy {
                                    return;
                                }
                                window.blur(cx);
                                if !app.paired_hosts.is_empty() {
                                    app.forget_pairing(cx);
                                    return;
                                }
                                app.remote.help = !app.remote.help;
                                cx.notify();
                            }))
                            .child(if help {
                                "返回"
                            } else if saved.is_none() {
                                "如何取得配對碼？"
                            } else if busy {
                                ""
                            } else if self.remote.confirm_forget {
                                "確認解除配對"
                            } else {
                                "解除配對"
                            }),
                    ),
            );
        div().id("welcome-page").size_full().child(page)
    }
}

/// A choice beside the main button, as tall as a finger needs.
fn quiet_action(id: &'static str, label: &'static str, t: &crate::theme::ThemeTokens) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(44.0))
        .px(px(18.0))
        .rounded(px(t.control_radius()))
        .flex()
        .items_center()
        .text_size(t.font(14.0))
        .text_color(t.text_muted)
        .hover(|s| s.bg(t.hover_overlay()))
        .active(|s| s.bg(t.press_overlay()))
        .child(label)
}

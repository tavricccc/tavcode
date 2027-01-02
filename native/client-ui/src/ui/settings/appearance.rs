//! The appearance page: how messages look, light or dark, and the theme.

use crate::ui::shapes::Smooth;
use crate::ui::parts::Tactile;
use crate::protocol::ThemeJsonV1;
use crate::theme::{ThemeTokens, parse_hex_color};
use crate::ui::modals::settings::{BtnVariant, ConfirmActionKind, PendingConfirm, render_md_btn, render_setting_group, render_md_segmented, render_setting_row, render_switch};
use crate::ui::parts::{TooltipExt, icon_button};
use crate::ui::{TavcodeApp, UiSignal};
use gpui::{AnyElement, Context, FontWeight, Rgba, SharedString, div, prelude::*, px, rgb, svg};

pub fn render_appearance_section(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let bubbles = render_switch(
        "assistant-bubbles",
        app.modal_state.assistant_bubbles,
        false,
        t,
        cx.listener(|this, _, _, cx| {
            this.modal_state.assistant_bubbles = !this.modal_state.assistant_bubbles;
            if let Err(err) = this.modal_state.save_preferences() {
                this.modal_state.assistant_bubbles = !this.modal_state.assistant_bubbles;
                this.toast(format!("設定儲存失敗：{err}"), true);
            } else {
                this.timeline_state.selection.borrow_mut().clear();
                this.timeline_state.find_results.clear();
            }
            cx.notify();
        }),
    );
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(t.ui.tokens.spacing.xxl))
        .child(render_setting_group(vec![render_setting_row(
            "聊天氣泡模式",
            Some("每段 AI 回覆各用一個氣泡，隱藏思考和工具紀錄".into()),
            bubbles.into_any_element(),
            true,
            false,
            t,
        ), render_setting_row(
            "桌寵 Clawd",
            None,
            crate::ui::pet::render_mode_setting(app, t, cx),
            false,
            true,
            t,
        )], t))
        .child(render_setting_group(vec![render_setting_row(
            "外觀模式",
            None,
            render_md_segmented(
                "appearance-mode",
                &[("system", "系統"), ("light", "淺色"), ("dark", "深色")],
                &app.settings.appearance,
                None,
                t,
                cx,
                |this, mode, cx| {
                    let theme_id = this.theme_id.clone();
                    this.persist_appearance(mode, &theme_id, cx);
                },
            )
            .into_any_element(),
            true,
            true,
            t,
        )], t))
        .child(theme_section(app, t, cx))
        .when(uses_default_theme(app), |el| {
            el.child(render_setting_group(
                vec![render_setting_row("配色", None, scheme_picker(app, t, cx), true, true, t)],
                t,
            ))
        })
        .into_any_element()
}

fn theme_section(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
    let d = t.dialog();
    let reload = render_md_btn(
        "app-reload-themes",
        "重新載入",
        Some("icons/rotate-cw.svg"),
        BtnVariant::Secondary,
        false,
        false,
        t,
        cx.listener(|this, _, _, cx| {
            this.fetch_custom_themes();
            this.toast("已重新載入主題", false);
            cx.notify();
        }),
    );
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(d.section_title_gap))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(d.section_title_font_size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("主題"),
                )
                .child(div().flex().flex_wrap().gap(px(8.0)).child(reload).child(import_theme_button(t, cx))),
        )
        .child(theme_picker(app, t, cx))
}

/// Whether the default theme is in use, the only one with color schemes to pick from.
pub fn uses_default_theme(app: &TavcodeApp) -> bool {
    app.theme_id == "default" || app.theme_id.starts_with("default/")
}

pub fn theme_picker(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let cur_theme_id = app.theme_id.as_str();
    let is_default_active = uses_default_theme(app);

    // Build theme card entries: default MD3 Expressive, the other built-in themes, then any custom themes
    let mut cards: Vec<(String, String, Rgba, Rgba, Rgba, Rgba, bool)> = Vec::new();
    let builtin_light = ThemeTokens::named(
        app.size_class,
        if is_default_active { cur_theme_id } else { "default" },
        false,
    );
    let builtin_dark = ThemeTokens::named(
        app.size_class,
        if is_default_active { cur_theme_id } else { "default" },
        true,
    );
    cards.push((
        "default".to_string(),
        "Material Design 3 Expressive".to_string(),
        builtin_light.canvas,
        builtin_light.accent,
        builtin_dark.canvas,
        builtin_dark.accent,
        is_default_active,
    ));
    for theme in &t.ui.tokens.colors.themes {
        let (light, dark) = (&theme.palette.light, &theme.palette.dark);
        cards.push((
            theme.id.to_string(),
            theme.name.to_string(),
            gpui::rgba(light.canvas.0),
            gpui::rgba(light.accent.0),
            gpui::rgba(dark.canvas.0),
            gpui::rgba(dark.accent.0),
            *theme.id == *cur_theme_id,
        ));
    }
    for (tid, th) in &app.custom_themes {
        let light_canvas = th
            .colors
            .get("canvas")
            .or(th.canvas.as_ref())
            .and_then(|h| parse_hex_color(h))
            .unwrap_or(rgb(0xFFFFFF));
        let light_accent = th
            .colors
            .get("accent")
            .or(th.accent.as_ref())
            .and_then(|h| parse_hex_color(h))
            .unwrap_or(rgb(0x2563EB));
        let dark_canvas = th
            .variants
            .as_ref()
            .and_then(|v| v.dark.as_ref())
            .and_then(|m| m.get("canvas"))
            .and_then(|h| parse_hex_color(h))
            .unwrap_or(rgb(0x212123));
        let dark_accent = th
            .variants
            .as_ref()
            .and_then(|v| v.dark.as_ref())
            .and_then(|m| m.get("accent"))
            .and_then(|h| parse_hex_color(h))
            .unwrap_or(light_accent);
        cards.push((
            tid.clone(),
            th.name.clone(),
            light_canvas,
            light_accent,
            dark_canvas,
            dark_accent,
            cur_theme_id == tid,
        ));
    }


    let mut rows = Vec::new();
    let mut iter = cards.into_iter().enumerate();
    while let Some(first) = iter.next() {
        let second = iter.next();
        rows.push(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(render_theme_card(first.0, first.1, t, cx))
                .child(match second {
                    Some((i2, c2)) => render_theme_card(i2, c2, t, cx).into_any_element(),
                    None => div().flex_1().into_any_element(),
                }),
        );
    }
    div().flex().flex_col().gap(px(8.0)).children(rows).into_any_element()
}

fn import_theme_button(t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    render_md_btn(
        "app-import-theme",
        "匯入主題",
        Some("icons/upload.svg"),
        BtnVariant::Tonal,
        false,
        false,
        t,
        cx.listener(|_, _, _, cx| import_theme_from_file(cx)),
    )
    .into_any_element()
}

/// The dots of the built-in color schemes.
pub fn scheme_picker(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let size = app.touch_target().max(32.0);
    let schemes = &t.ui.tokens.colors.schemes;
    let dots = schemes.iter().enumerate().map(|(i, scheme)| {
        let swatch = gpui::rgba(scheme.swatch.get(app.dark_mode).0);
        let active = *scheme.id == *app.theme_id;
        let id = scheme.id.to_string();
        div()
            .id(("scheme", i))
            .size(px(size))
            .rounded_full()
            .border_2()
            .border_color(if active { gpui::Hsla::from(swatch) } else { gpui::transparent_black() })
            .flex()
            .items_center()
            .justify_center()
            .on_pick(cx.listener(move |this, _, _, cx| this.persist_theme(&id, cx)))
            .tip(scheme.name.to_string(), t)
            .child(div().size(px(22.0)).rounded_full().bg(swatch))
    });
    div().flex().items_center().gap(px(4.0)).children(dots).into_any_element()
}

fn render_theme_card(
    idx: usize,
    (id, name, lc, la, dc, da, active): (String, String, Rgba, Rgba, Rgba, Rgba, bool),
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let tid = id.clone();
    let removed = name.clone();
    let removable = id != "default" && t.ui.tokens.colors.theme(&id).is_none();
    div()
        .id(SharedString::from(format!("theme-card-{idx}")))
        .flex_1()
        .min_w_0()
        .p(px(12.0))
        .smooth(t.card_radius(), if active { t.accent_surface } else { t.muted })
        .text_color(if active {
            t.accent_surface_foreground
        } else {
            t.text
        })
        .flex()
        .items_center()
        .gap(px(10.0))
        .hover(|s| s.opacity(0.95))
        .on_pick(cx.listener(move |this, _, _, cx| {
            this.persist_theme(&tid, cx);
        }))
        // Split light/dark preview pill (48x28, rounded to its card)
        .child(
            div()
                .w(px(48.0))
                .h(px(28.0))
                .flex_none()
                .rounded(px(t.nested_radius(t.card_radius(), 12.0)))
                .border_1()
                .border_color(t.border)
                .overflow_hidden()
                .flex()
                .flex_row()
                .child(
                    div()
                        .w(gpui::relative(0.5))
                        .h_full()
                        .rounded_l(px(t.nested_radius(4.0, 1.0)))
                        .bg(lc)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().w(px(8.0)).h(px(8.0)).rounded(px(999.0)).bg(la)),
                )
                .child(
                    div()
                        .w(gpui::relative(0.5))
                        .h_full()
                        .rounded_r(px(t.nested_radius(4.0, 1.0)))
                        .bg(dc)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().w(px(8.0)).h(px(8.0)).rounded(px(999.0)).bg(da)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(t.font(13.0))
                .font_weight(FontWeight::MEDIUM)
                .child(SharedString::from(name)),
        )
        .when(active, |s| {
            s.child(
                svg()
                    .path("icons/check.svg")
                    .size(px(16.0))
                    .text_color(t.accent),
            )
        })
        .when(removable, |s| {
            s.child(icon_button(
                SharedString::from(format!("theme-remove-{idx}")),
                "trash-2",
                "移除主題",
                28.0,
                false,
                t,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.modal_state.confirm = Some(PendingConfirm {
                        message: format!("移除主題「{removed}」？"),
                        confirm_label: "移除".to_string(),
                        action: ConfirmActionKind::RemoveTheme { id: id.clone() },
                    });
                    cx.notify();
                }),
            ))
        })
}

fn import_theme_from_file(cx: &mut Context<TavcodeApp>) {
    let picked = crate::platform::platform().pick_file("Theme JSON", &["json"]);
    cx.spawn(async move |this, cx| {
        let picked = picked.await;
        let _ = this.update(cx, |app, cx| match picked {
            Ok(Some(path)) => read_theme_file(app, &path, cx),
            Ok(None) => {}
            Err(e) => {
                app.toast(format!("無法選取檔案：{e}"), true);
                cx.notify();
            }
        });
    })
    .detach();
}

fn read_theme_file(app: &mut TavcodeApp, path: &std::path::Path, cx: &mut Context<TavcodeApp>) {
    let Ok(raw) = std::fs::read_to_string(path) else {
        app.toast("無法讀取主題檔案", true);
        cx.notify();
        return;
    };
    match serde_json::from_str::<ThemeJsonV1>(&raw) {
        Ok(theme_json) => {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&theme_json.name);
            let id: String = stem
                .to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect();
            let id = id.trim_matches('-').to_string();
            let id = if id.is_empty() {
                "custom-theme".to_string()
            } else {
                id
            };
            app.custom_themes.retain(|(existing, _)| existing != &id);
            app.custom_themes.push((id.clone(), theme_json.clone()));
            app.persist_theme(&id, cx);
            let api = app.api.clone();
            let tx = app.ui_tx.clone();
            app.rt.spawn(async move {
                match api.import_theme(&id, &theme_json).await {
                    Ok(_) => {
                        let _ = tx.send(UiSignal::Toast {
                            text: format!("已匯入主題「{}」", theme_json.name),
                            is_error: false,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(UiSignal::Toast {
                            text: format!("儲存主題失敗：{e}"),
                            is_error: true,
                        });
                    }
                }
            });
        }
        Err(e) => {
            app.toast(format!("主題 JSON 格式無效：{e}"), true);
            cx.notify();
        }
    }
}

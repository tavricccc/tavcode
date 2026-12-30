//! Appearance settings section — exact parity with `AppearanceSection` in `SettingsPreferences.tsx`.

use crate::protocol::ThemeJsonV1;
use crate::theme::{BUILTIN_PALETTES, ThemeTokens, parse_hex_color, with_hue_u32};
use crate::ui::modals::settings::{
    BtnVariant, ConfirmActionKind, PendingConfirm, render_md_btn, render_md_icon_btn, render_md_segmented, render_setting_group,
    render_setting_row,
};
use crate::ui::parts::icon_button;
use crate::ui::{TavcodeApp, UiSignal};
use gpui::{AnyElement, Context, FontWeight, Rgba, SharedString, div, prelude::*, px, rgb, svg};

fn update_controls(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    use tavcode_ui_bundle::UiSource;
    let state = app.dynamic_ui.state();
    let label = match state.source {
        UiSource::Builtin => "內建介面",
        UiSource::Installed => "已安裝介面",
        UiSource::Dev => "開發介面",
    };
    let check = &app.ui_check;
    let mut group = div().flex().flex_col().gap(px(8.0))
        .child(format!("{label} {} · r{}", state.snapshot.version, state.snapshot.revision));
    if let Some(problem) = state.problems.first() {
        group = group.child(div().text_color(t.error).child(problem.to_string()));
    }
    if !check.message.is_empty() {
        group = group.child(div().text_color(t.text_muted).text_size(px(13.0)).child(check.message.clone()));
    }
    if state.source != UiSource::Dev {
        group = group.child(div().flex().flex_wrap().gap(px(8.0))
            .child(render_md_btn("ui-check", "檢查介面更新", None, BtnVariant::Tonal, false, check.busy, t,
                cx.listener(|this, _, _, cx| {
                    this.check_ui_update(true);
                    cx.notify();
                })))
            .when(state.source == UiSource::Installed, |el| {
                el.child(render_md_btn("ui-rollback", "退回上一版", None, BtnVariant::Secondary, false, check.busy, t,
                    cx.listener(|this, _, _, cx| {
                        this.rollback_ui();
                        cx.notify();
                    })))
            }));
    }
    group.into_any_element()
}

pub fn render_appearance_section(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let dark = app.dark_mode;
    let cur_theme_id = app.theme_id.as_str();
    let is_builtin_active = cur_theme_id == "default" || cur_theme_id.starts_with("default/");

    let cur_appearance = match app.settings.appearance.as_str() {
        "system" => "system",
        "dark" => "dark",
        _ => "light",
    };

    // Build theme card entries: builtin MD3 Expressive + any custom themes
    let mut cards: Vec<(String, String, Rgba, Rgba, Rgba, Rgba, bool)> = Vec::new();
    let builtin_light = app.bundle_theme(
        if is_builtin_active { cur_theme_id } else { "default" },
        false,
    );
    let builtin_dark = app.bundle_theme(
        if is_builtin_active { cur_theme_id } else { "default" },
        true,
    );
    cards.push((
        "default".to_string(),
        "Material Design 3 Expressive".to_string(),
        builtin_light.canvas,
        builtin_light.accent,
        builtin_dark.canvas,
        builtin_dark.accent,
        is_builtin_active,
    ));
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

    // Swatch colors follow light/dark mode just like `AppearanceSection`
    let swatches: Vec<(&'static str, &'static str, Rgba)> = BUILTIN_PALETTES
        .iter()
        .map(|&(id, name, light_hex)| {
            let color = if dark {
                match id {
                    "default/blue" => rgb(with_hue_u32(0xB49AEF, 255.0)),
                    "default/green" => rgb(with_hue_u32(0xB49AEF, 150.0)),
                    "default/orange" => rgb(with_hue_u32(0xB49AEF, 55.0)),
                    "default/rose" => rgb(with_hue_u32(0xB49AEF, 5.0)),
                    _ => rgb(0xB49AEF),
                }
            } else {
                rgb(light_hex)
            };
            (id, name, color)
        })
        .collect();

    div()
        .flex()
        .flex_col()
        .gap(px(24.0))
        // 外觀模式 row
        .child(render_setting_group(vec![render_setting_row(
            "外觀模式",
            None,
            render_md_segmented(
                "app-mode",
                &[("system", "系統"), ("light", "淺色"), ("dark", "深色")],
                cur_appearance,
                None,
                t,
                cx,
                |this, mode, cx| {
                    let tid = this.theme_id.clone();
                    this.persist_appearance(mode, &tid, cx);
                    cx.notify();
                },
            )
            .into_any_element(),
            true,
            true,
            t,
        )]))
        .child(update_controls(app, t, cx))
        // 主題 header + grid
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text)
                                .child("主題"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(render_md_icon_btn(
                                    "app-refresh-themes",
                                    "icons/rotate-cw.svg",
                                    BtnVariant::Secondary,
                                    false,
                                    false,
                                    t,
                                    cx.listener(|this, _, _, cx| {
                                        this.fetch_custom_themes();
                                        this.toast("已重新載入主題", false);
                                        cx.notify();
                                    }),
                                ))
                                .child(render_md_btn(
                                    "app-import-theme",
                                    "匯入主題",
                                    Some("icons/upload.svg"),
                                    BtnVariant::Tonal,
                                    false,
                                    false,
                                    t,
                                    cx.listener(|_, _, _, cx| {
                                        import_theme_from_file(cx);
                                    }),
                                )),
                        ),
                )
                // 2-column grid of theme cards
                .child({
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
                    div().flex().flex_col().gap(px(8.0)).children(rows)
                }),
        )
        // 配色 row (only when builtin theme is active)
        .when(is_builtin_active, |el| {
            el.child(render_setting_group(vec![render_setting_row(
                "配色",
                None,
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .children(swatches.into_iter().enumerate().map(|(i, (id, _name, swatch))| {
                        let active = cur_theme_id == id;
                        let pid = id.to_string();
                        div()
                            .id(SharedString::from(format!("pal-swatch-{i}")))
                            .w(px(32.0))
                            .h(px(32.0))
                            .rounded(px(999.0))
                            .border_2()
                            .border_color(if active {
                                gpui::Hsla::from(swatch)
                            } else {
                                gpui::transparent_black()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.persist_theme(&pid, cx);
                            }))
                            .child(
                                div()
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded(px(999.0))
                                    .bg(swatch),
                            )
                    }))
                    .into_any_element(),
                true,
                true,
                t,
            )]))
        })
        .into_any_element()
}

fn render_theme_card(
    idx: usize,
    (id, name, lc, la, dc, da, active): (String, String, Rgba, Rgba, Rgba, Rgba, bool),
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let tid = id.clone();
    let removed = name.clone();
    div()
        .id(SharedString::from(format!("theme-card-{idx}")))
        .flex_1()
        .min_w_0()
        .p(px(12.0))
        .rounded(px(t.radius(24.0)))
        .bg(if active { t.accent_surface } else { t.muted })
        .text_color(if active {
            t.accent_surface_foreground
        } else {
            t.text
        })
        .flex()
        .items_center()
        .gap(px(10.0))
        .cursor_pointer()
        .hover(|s| s.opacity(0.95))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.persist_theme(&tid, cx);
        }))
        // Split light/dark preview pill (48x28, rounded 8px)
        .child(
            div()
                .w(px(48.0))
                .h(px(28.0))
                .flex_none()
                .rounded(px(8.0))
                .border_1()
                .border_color(t.border)
                .overflow_hidden()
                .flex()
                .flex_row()
                .child(
                    div()
                        .w(gpui::relative(0.5))
                        .h_full()
                        .rounded_l(px(7.0))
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
                        .rounded_r(px(7.0))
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
                .text_size(px(13.0))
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
        .when(!id.starts_with("default"), |s| {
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
        if let Some(path) = picked.await {
            let _ = this.update(cx, |app, cx| read_theme_file(app, &path, cx));
        }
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

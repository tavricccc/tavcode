//! Usage dialog — aligned with `apps/web/src/components/UsageModal.tsx`,
//! `apps/web/src/lib/usage.ts`, and `apps/web/src/dialogs.css`.

use crate::format::remaining_percent;
use crate::ui::parts::driver_mark;
use crate::protocol::{DriverKind, ProviderUsageSnapshot, UsageWindow};
use crate::theme::ThemeTokens;
use crate::ui::modals::settings::{
    SelectOption, mix_color, render_md_btn, render_md_segmented, render_md_select, with_alpha, BtnVariant,
};
use crate::ui::{ActiveModal, TavcodeApp};
use chrono::{DateTime, Utc};
use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, MouseButton, SharedString, Window, div, point,
    prelude::*, px, rgba, svg,
};

const USAGE_DRIVERS: [DriverKind; 3] = [DriverKind::Codex, DriverKind::Claude, DriverKind::Antigravity];

pub(crate) fn exhausted_reset_at(
    usage: &[ProviderUsageSnapshot],
    environment: &str,
    provider: &str,
    now: DateTime<Utc>,
) -> Option<String> {
    let account = usage.iter().find(|u| u.available && u.environment_id == environment
        && u.provider_instance_id == provider)?;
    account.windows.iter()
        // One model running out must not hold back messages for the others.
        .filter(|w| w.model.is_none() && w.used_percent >= 99.5)
        .filter_map(|w| {
            let raw = w.resets_at.as_ref()?;
            let reset = DateTime::parse_from_rfc3339(raw).ok()?;
            (reset > now).then_some((reset, raw))
        })
        .max_by_key(|(reset, _)| *reset)
        .map(|(_, raw)| raw.clone())
}

pub fn render_usage_dialog(
    app: &TavcodeApp,
    t: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let vp = window.viewport_size();
    let dialog_w = (f32::from(vp.width) * 0.95).min(1250.0).max(320.0);
    let dialog_h = (f32::from(vp.height) * 0.92).min(938.0).max(320.0);
    let now = Utc::now();

    // Collect devices in exact web order: localEnvironment, peers, usage snapshots
    let mut devices: Vec<(String, String)> = Vec::new();
    let mut push_device = |id: &str, name: &str| {
        if id.is_empty() {
            return;
        }
        if let Some(existing) = devices.iter_mut().find(|(eid, _)| eid == id) {
            existing.1 = name.to_string();
        } else {
            devices.push((id.to_string(), name.to_string()));
        }
    };
    if let Some(env) = app.primary_environment.as_ref().or(app.local_environment.as_ref()) {
        push_device(&env.id, &env.name);
    }
    for p in &app.peers {
        push_device(&p.id, &p.name);
    }
    for u in &app.usage {
        push_device(&u.environment_id, &u.environment_name);
    }

    let env_filter = app.usage_env_filter.as_str();
    let driver_filter = app.usage_driver_filter.as_str();
    let filtered = env_filter != "all" || driver_filter != "all";

    let mut device_options = vec![SelectOption::new("all", "所有裝置")];
    for (id, name) in &devices {
        device_options.push(SelectOption::new(id.clone(), name.clone()));
    }

    let driver_options = vec![
        SelectOption::new("all", "所有供應商"),
        SelectOption::new("codex", "Codex"),
        SelectOption::new("claude", "Claude"),
        SelectOption::new("antigravity", "Antigravity"),
    ];

    let groups: Vec<(DriverKind, Vec<ProviderUsageSnapshot>)> = USAGE_DRIVERS
        .iter()
        .copied()
        .filter(|d| driver_filter == "all" || driver_filter == d.as_str())
        .filter_map(|driver| {
            let accounts: Vec<ProviderUsageSnapshot> = app
                .usage
                .iter()
                .filter(|u| {
                    u.driver == driver && (env_filter == "all" || u.environment_id == env_filter)
                })
                .cloned()
                .collect();
            if accounts.is_empty() {
                None
            } else {
                Some((driver, accounts))
            }
        })
        .collect();

    let show_env_select = devices.len() > 1 || env_filter != "all";
    let show_env_name = devices.len() > 1 && env_filter == "all";
    let tokens = app.usage_tokens_open;
    let refreshing =
        if tokens { app.modal_state.tokens_refreshing } else { app.modal_state.usage_refreshing };

    div()
        .id("usage-dialog")
        .occlude()
        .w(px(dialog_w))
        .h(px(dialog_h))
        .rounded(px(t.radius(24.0)))
        .bg(t.canvas)
        .text_color(t.text)
        .shadow(vec![BoxShadow {
            color: rgba(0x14112166).into(),
            offset: point(px(0.0), px(26.0)),
            blur_radius: px(54.0),
            spread_radius: px(-10.0),
            inset: false,
        }])
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if this.modal_state.open_select.is_some() {
                this.modal_state.open_select = None;
                cx.notify();
            }
            cx.stop_propagation();
        }))
        .on_click(|_, _, cx| cx.stop_propagation())
        // Header: min-height 48px, padding 0 15px 0 20px, gap 10px, font-weight 500
        .child(
            div()
                .min_h(px(48.0))
                .pl(px(20.0))
                .pr(px(15.0))
                .border_b_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .child(render_md_segmented(
                    "usage-tab",
                    &[("quota", "剩餘額度"), ("tokens", "Token")],
                    if tokens { "tokens" } else { "quota" },
                    Some(t.muted),
                    t,
                    cx,
                    |this, tab, cx| {
                        this.usage_tokens_open = tab == "tokens";
                        if this.usage_tokens_open {
                            this.refresh_token_usage();
                        }
                        cx.notify();
                    },
                ))
                .when(show_env_select, |el| {
                    el.child(render_md_select(
                        app,
                        "usage-env-select",
                        device_options,
                        env_filter,
                        false,
                        t,
                        cx,
                        |this, val, cx| {
                            this.usage_env_filter = val;
                            cx.notify();
                        },
                    ))
                })
                .child(render_md_select(
                    app,
                    "usage-driver-select",
                    driver_options,
                    driver_filter,
                    false,
                    t,
                    cx,
                    |this, val, cx| {
                        this.usage_driver_filter = val;
                        cx.notify();
                    },
                ))
                // Refresh button pushed to right (`margin-left: auto`)
                .child(
                    div()
                        .id("usage-refresh-btn")
                        .ml_auto()
                        .w(px(30.0))
                        .h(px(30.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!refreshing, |s| {
                            s.cursor_pointer().hover(|h| h.bg(t.hover_overlay()))
                        })
                        .when(refreshing, |s| s.opacity(0.55))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.usage_tokens_open {
                                this.refresh_token_usage();
                            } else if !this.modal_state.usage_refreshing {
                                this.modal_state.usage_refreshing = true;
                                this.refresh_usage_now();
                            }
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path("icons/refresh-cw.svg")
                                .size(px(16.0))
                                .text_color(t.text),
                        ),
                )
                .child(
                    div()
                        .id("usage-close-btn")
                        .w(px(30.0))
                        .h(px(30.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.modal_state.open_select = None;
                            this.active_modal = ActiveModal::None;
                            cx.notify();
                        }))
                        .child(svg().path("icons/x.svg").size(px(16.0)).text_color(t.text)),
                ),
        )
        // Scrollable section -> centered article (max-width: 958px)
        .child(
            div()
                .id("usage-body-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(24.0))
                .child(
                    div()
                        .w_full()
                        .max_w(px(958.0))
                        .mx_auto()
                        .flex()
                        .flex_col()
                        .gap(px(22.0))
                        .when(tokens, |el| {
                            el.child(crate::ui::tokens::render_token_usage(app, dialog_w, t, cx))
                        })
                        .when(!tokens && groups.is_empty(), |el| {
                            el.child(
                                div()
                                    .py(px(28.0))
                                    .px(px(10.0))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(12.0))
                                    .text_size(px(13.0))
                                    .text_color(t.text_muted)
                                    .child(if refreshing {
                                        "讀取用量中…"
                                    } else if filtered {
                                        "沒有符合篩選條件的帳號"
                                    } else {
                                        "尚無用量資料"
                                    })
                                    .when(filtered, |f| {
                                        f.child(render_md_btn(
                                            "usage-clear-filters",
                                            "清除篩選",
                                            None,
                                            BtnVariant::Tonal,
                                            false,
                                            false,
                                            t,
                                            cx.listener(|this, _, _, cx| {
                                                this.usage_env_filter = "all".to_string();
                                                this.usage_driver_filter = "all".to_string();
                                                cx.notify();
                                            }),
                                        ))
                                    }),
                            )
                        })
                        .when(!tokens, |el| {
                            el.children(groups.into_iter().map(|(driver, accounts)| {
                                render_usage_group(driver, &accounts, show_env_name, now, t)
                            }))
                        }),
                ),
        )
        .into_any_element()
}

fn render_usage_group(
    driver: DriverKind,
    accounts: &[ProviderUsageSnapshot],
    show_env_name: bool,
    now: DateTime<Utc>,
    t: &ThemeTokens,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .child(
            // .usage-group h3: margin 0 4px 8px, font-size 15px, font-weight 600, gap 8px
            div()
                .mx(px(4.0))
                .mb(px(8.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    driver_mark(driver, 16.0, &t),
                )
                .child(driver.label()),
        )
        .child(
            // .usage-accounts: radius 18px, bg muted, padding 0 16px
            div()
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .px(px(16.0))
                .flex()
                .flex_col()
                .children(accounts.iter().enumerate().map(|(idx, acct)| {
                    let label = account_label(acct, accounts);
                    div()
                        .when(idx > 0, |s| s.border_t_1().border_color(t.border))
                        .py(px(14.0))
                        .flex()
                        .items_center()
                        .gap(px(20.0))
                        // .usage-name: width 22%, font-size 14px, font-weight 500
                        .child(
                            div()
                                .w(gpui::relative(0.22))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.text)
                                        .child(SharedString::from(label)),
                                )
                                .when(show_env_name, |s| {
                                    s.child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(t.text_muted)
                                            .child(SharedString::from(acct.environment_name.clone())),
                                    )
                                }),
                        )
                        // .usage-windows or .usage-unavailable
                        .child(if !acct.windows.is_empty() {
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap_x(px(24.0))
                                .gap_y(px(12.0))
                                .children(acct.windows.iter().map(|w| render_quota(w, now, t)))
                                .into_any_element()
                        } else {
                            div()
                                .text_size(px(12.0))
                                .text_color(t.text_muted)
                                .child(unavailable_text(acct.reason.as_deref()))
                                .into_any_element()
                        })
                })),
        )
        .into_any_element()
}

fn render_quota(w: &UsageWindow, now: DateTime<Utc>, t: &ThemeTokens) -> impl IntoElement {
    let rem = remaining_percent(w.used_percent);
    let rem_round = rem.round() as u32;
    let rem_frac = (rem as f32 / 100.0).clamp(0.0, 1.0);

    let duration_hours = match w.kind.as_str() {
        "weekly" => 168.0,
        "session" => 5.0,
        _ => 0.0,
    };

    let resets_dt = w
        .resets_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc));

    let pace: Option<f32> = resets_dt.and_then(|dt| {
        if duration_hours <= 0.0 {
            return None;
        }
        let ms_left = (dt - now).num_milliseconds() as f64;
        let pct = (ms_left / 36_000.0 / duration_hours) as f32;
        if pct > 0.0 && pct < 100.0 {
            Some((pct / 100.0).clamp(0.0, 1.0))
        } else {
            None
        }
    });

    let time_text = if let Some(dt) = resets_dt {
        let diff_ms = (dt - now).num_milliseconds();
        if diff_ms <= 0 {
            Some("即將重設".to_string())
        } else {
            Some(format!("{} 後重設", format_compact_duration(diff_ms)))
        }
    } else if rem >= 100.0 {
        Some("使用後開始計時".to_string())
    } else {
        None
    };

    let track_bg = with_alpha(t.text, 0.09);
    let fill_bg = mix_color(t.accent, t.muted, 0.80);

    div()
        .flex_1()
        .min_w(px(180.0))
        .flex()
        .flex_col()
        .text_size(px(13.0))
        // Label + percentage
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .text_color(t.text)
                        .child(SharedString::from(window_label(&w.label))),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text)
                        .child(SharedString::from(format!("{rem_round}%"))),
                ),
        )
        // .quota-track: height 6px, radius 4px, margin 5px 0 3px
        .child(
            div()
                .relative()
                .h(px(6.0))
                .mt(px(5.0))
                .mb(px(3.0))
                .rounded(px(4.0))
                .bg(track_bg)
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(rem_frac))
                        .rounded(px(4.0))
                        .bg(fill_bg),
                )
                .when_some(pace, |el, p| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(-1.0))
                            .bottom(px(-1.0))
                            .left(gpui::relative(p))
                            .ml(px(-1.0))
                            .w(px(4.0))
                            .px(px(1.0))
                            .rounded(px(2.0))
                            .bg(t.muted)
                            .child(div().size_full().rounded(px(1.0)).bg(t.text)),
                    )
                }),
        )
        .when_some(time_text, |el, txt| {
            el.child(
                div()
                    .text_size(px(12.0))
                    .text_color(t.text_muted)
                    .child(SharedString::from(txt)),
            )
        })
}

fn account_label(account: &ProviderUsageSnapshot, group: &[ProviderUsageSnapshot]) -> String {
    let name = if !account.display_name.is_empty() {
        account.display_name.as_str()
    } else {
        account.provider_instance_name.as_str()
    };
    let duplicate = group.iter().any(|other| {
        other.environment_id == account.environment_id
            && other.provider_instance_id != account.provider_instance_id
            && (if !other.display_name.is_empty() {
                other.display_name.as_str()
            } else {
                other.provider_instance_name.as_str()
            }) == name
    });
    if duplicate && account.provider_instance_name != name {
        format!("{name} · {}", account.provider_instance_name)
    } else {
        name.to_string()
    }
}

fn unavailable_text(reason: Option<&str>) -> &'static str {
    match reason {
        Some("not_signed_in") => "尚未登入",
        Some("cli_missing") => "尚未安裝 CLI",
        Some("probe_failed") => "暫時無法取得額度",
        _ => "尚無額度資料",
    }
}

fn format_compact_duration(ms: i64) -> String {
    let total_sec = (ms / 1000).max(0);
    let d = total_sec / 86_400;
    let h = (total_sec % 86_400) / 3600;
    let m = (total_sec % 3600) / 60;
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{total_sec}s")
    }
}

/// Port of `windowLabel` in `apps/web/src/lib/usage.ts` (avoiding duplicate "5 小時 5 小時" for "5h session").
pub fn window_label(raw: &str) -> String {
    let mut s = raw.to_string();
    for (pat, rep) in [
        ("Claude and GPT models", "其他模型"),
        ("5h session", "5 小時"),
        ("session", "5 小時"),
        ("weekly", "每週"),
        ("5h", "5 小時"),
    ] {
        s = replace_ascii_case_insensitive(&s, pat, rep);
    }
    s
}

fn replace_ascii_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    let lower_h = haystack.to_ascii_lowercase();
    let lower_n = needle.to_ascii_lowercase();
    if let Some(pos) = lower_h.find(&lower_n) {
        let mut out = String::with_capacity(haystack.len());
        out.push_str(&haystack[..pos]);
        out.push_str(replacement);
        out.push_str(&haystack[pos + needle.len()..]);
        out
    } else {
        haystack.to_string()
    }
}

#[test]
fn waits_for_every_exhausted_window_on_the_selected_device() {
    let mut usage: Vec<ProviderUsageSnapshot> = serde_json::from_value(serde_json::json!([{
        "providerInstanceId":"shared", "providerInstanceName":"demo", "environmentId":"local",
        "environmentName":"local", "displayName":"Demo", "driver":"codex", "available":true,
        "windows":[
            {"id":"a","kind":"session","label":"5h","usedPercent":100,"resetsAt":"2026-12-30T12:00:00Z"},
            {"id":"b","kind":"weekly","label":"week","usedPercent":99.8,"resetsAt":"2027-01-01T00:00:00Z"}
        ]
    }])).unwrap();
    let now = "2026-12-30T00:00:00Z".parse().unwrap();
    assert_eq!(exhausted_reset_at(&usage, "local", "shared", now).as_deref(), Some("2027-01-01T00:00:00Z"));
    assert!(exhausted_reset_at(&usage, "peer", "shared", now).is_none());
    usage[0].windows[1].model = Some("Opus".into());
    assert_eq!(exhausted_reset_at(&usage, "local", "shared", now).as_deref(), Some("2026-12-30T12:00:00Z"));
    usage[0].available = false;
    assert!(exhausted_reset_at(&usage, "local", "shared", now).is_none());
}

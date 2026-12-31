//! Usage dialog — aligned with `apps/web/src/components/UsageModal.tsx`,
//! `apps/web/src/lib/usage.ts`, and `apps/web/src/dialogs.css`.

use crate::format::remaining_percent;
use crate::ui::parts::{driver_mark, icon_button};
use crate::protocol::{DriverKind, ProviderUsageSnapshot, UsageWindow};
use crate::theme::ThemeTokens;
use crate::ui::modals::settings::{
    BtnVariant, SelectLook, SelectOption, mix_color, render_md_btn, render_md_segmented, render_select, with_alpha,
};
use crate::ui::{ActiveModal, TavcodeApp};
use chrono::{DateTime, Utc};
use gpui::{
    AnyElement, Context, FontWeight, MouseButton, SharedString, Window, div,
    prelude::*, px,
};

/// Below this width the name of an account stands above its quotas.
const NARROW: f32 = 560.0;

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

/// Devices with accounts, in the order of the web version.
fn usage_devices(app: &TavcodeApp) -> Vec<(String, String)> {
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
    devices
}

pub fn refreshing(app: &TavcodeApp) -> bool {
    if app.usage_tokens_open { app.modal_state.tokens_refreshing } else { app.modal_state.usage_refreshing }
}

/// Switches between quota and tokens.
pub fn render_usage_tabs(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    render_md_segmented(
        "usage-tab",
        &[("quota", "剩餘額度"), ("tokens", "Token")],
        if app.usage_tokens_open { "tokens" } else { "quota" },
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
    )
    .into_any_element()
}

/// Reads what the usage page shows again.
pub fn refresh(app: &mut TavcodeApp) {
    if app.usage_tokens_open {
        app.refresh_token_usage();
    } else {
        refresh_quotas(app);
    }
}

pub fn refresh_quotas(app: &mut TavcodeApp) {
    if !app.modal_state.usage_refreshing {
        app.modal_state.usage_refreshing = true;
        app.refresh_usage_now();
    }
}

pub fn render_usage_refresh(app: &TavcodeApp, size: f32, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> impl IntoElement + use<> {
    icon_button("usage-refresh-btn", "rotate-cw", "重新整理", size, false, t, cx.listener(|this, _, _, cx| {
        refresh(this);
        cx.notify();
    }))
    .when(refreshing(app), |s| s.opacity(0.55))
}

pub fn render_usage_filters(app: &TavcodeApp, look: SelectLook, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Vec<gpui::Div> {
    let devices = usage_devices(app);
    let mut filters = Vec::new();
    if devices.len() > 1 || app.usage_env_filter != "all" {
        let mut options = vec![SelectOption::new("all", "所有裝置")];
        options.extend(devices.into_iter().map(|(id, name)| SelectOption::new(id, name)));
        filters.push(render_select(app, "usage-env-select", options, &app.usage_env_filter, look, t, cx, |this, val, cx| {
            this.usage_env_filter = val;
            cx.notify();
        }));
    }
    let mut options = vec![SelectOption::new("all", "所有供應商")];
    options.extend(USAGE_DRIVERS.iter().map(|driver| SelectOption::new(driver.as_str(), driver.label())));
    filters.push(render_select(app, "usage-driver-select", options, &app.usage_driver_filter, look, t, cx, |this, val, cx| {
        this.usage_driver_filter = val;
        cx.notify();
    }));
    filters
}

/// `width` is the room it has, which decides how the charts are laid out.
pub fn render_usage_body(app: &TavcodeApp, width: f32, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    if app.usage_tokens_open {
        return crate::ui::tokens::render_token_usage(app, width, t, cx).into_any_element();
    }
    let now = Utc::now();
    let env_filter = app.usage_env_filter.as_str();
    let driver_filter = app.usage_driver_filter.as_str();
    let filtered = env_filter != "all" || driver_filter != "all";
    let show_env_name = env_filter == "all" && usage_devices(app).len() > 1;
    let groups: Vec<_> = USAGE_DRIVERS
        .into_iter()
        .filter(|driver| driver_filter == "all" || driver_filter == driver.as_str())
        .filter_map(|driver| {
            let accounts: Vec<ProviderUsageSnapshot> = app
                .usage
                .iter()
                .filter(|u| u.driver == driver && (env_filter == "all" || u.environment_id == env_filter))
                .cloned()
                .collect();
            (!accounts.is_empty()).then(|| render_usage_group(driver, &accounts, show_env_name, width < NARROW, now, t))
        })
        .collect();
    if groups.is_empty() {
        return div()
            .py(px(28.0))
            .px(px(10.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.0))
            .text_size(t.font(13.0))
            .text_color(t.text_muted)
            .child(if refreshing(app) {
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
            })
            .into_any_element();
    }
    div().w_full().flex().flex_col().gap(px(22.0)).children(groups).into_any_element()
}

pub fn render_usage_dialog(
    app: &TavcodeApp,
    t: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let (dialog_w, dialog_h, radius) = super::dialog_frame(t, window);
    let button = app.touch_target().max(30.0);

    div()
        .id("usage-dialog")
        .occlude()
        .w(px(dialog_w))
        .h(px(dialog_h))
        .rounded(px(radius))
        .bg(t.canvas)
        .text_color(t.text)
        .shadow(t.shadow(t.dialog().shadow))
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
                .text_size(t.font(14.0))
                .font_weight(FontWeight::MEDIUM)
                .child(render_usage_tabs(app, t, cx))
                .children(render_usage_filters(app, SelectLook::Plain, t, cx))
                .child(div().flex_1())
                .child(render_usage_refresh(app, button, t, cx))
                .child(icon_button("usage-close-btn", "x", "關閉", button, false, t, cx.listener(|this, _, _, cx| {
                    this.modal_state.open_select = None;
                    this.active_modal = ActiveModal::None;
                    cx.notify();
                }))),
        )
        .child(
            crate::ui::bounce::bouncy_area("usage-body-scroll-bounce", div()
                .id("usage-body-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(24.0))
                .child(div().w_full().max_w(px(958.0)).mx_auto().child(render_usage_body(app, dialog_w, t, cx)))),
        )
        .into_any_element()
}

fn render_usage_group(
    driver: DriverKind,
    accounts: &[ProviderUsageSnapshot],
    show_env_name: bool,
    narrow: bool,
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
                .text_size(t.font(15.0))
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
                        .map(|s| if narrow { s.flex_col().gap(px(10.0)) } else { s.items_center().gap(px(20.0)) })
                        // .usage-name: width 22%, font-size 14px, font-weight 500
                        .child(
                            div()
                                .when(!narrow, |s| s.w(gpui::relative(0.22)))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(t.font(14.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.text)
                                        .child(SharedString::from(label)),
                                )
                                .when(show_env_name, |s| {
                                    s.child(
                                        div()
                                            .text_size(t.font(12.0))
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(t.text_muted)
                                            .child(SharedString::from(acct.environment_name.clone())),
                                    )
                                }),
                        )
                        // .usage-windows or .usage-unavailable
                        .child(if !acct.windows.is_empty() {
                            div()
                                .map(|s| if narrow { s.w_full() } else { s.flex_1().min_w_0() })
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap_x(px(24.0))
                                .gap_y(px(12.0))
                                .children(acct.windows.iter().map(|w| render_quota(w, now, t)))
                                .into_any_element()
                        } else {
                            div()
                                .text_size(t.font(12.0))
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
        .text_size(t.font(13.0))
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
                        .text_size(t.font(15.0))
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
                    .text_size(t.font(12.0))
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

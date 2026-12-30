//! Token tab of the usage dialog: what every account on every device has used.

use crate::format::{format_tokens, format_usd};
use crate::protocol::{DriverKind, TokenUsageReport, TokenUsageRow};
use crate::theme::ThemeTokens;
use crate::ui::TavcodeApp;
use crate::ui::modals::settings::{mix_color, render_md_segmented, with_alpha};
use crate::ui::parts::{TooltipExt, driver_mark};
use chrono::{Days, NaiveDate};
use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px, relative};
use std::collections::HashMap;

/// The longest range offered. Shorter ones are cut from the same report.
pub const TOKEN_DAYS: u32 = 30;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Sums {
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
    /// Estimated dollars, without the tokens in `unpriced`.
    cost: f64,
    unpriced: i64,
}

impl Sums {
    fn add(&mut self, row: &TokenUsageRow) {
        self.input += row.input;
        self.output += row.output;
        self.cache_read += row.cache_read;
        self.cache_write += row.cache_write;
        match row.cost {
            Some(cost) => self.cost += cost,
            None => self.unpriced += row.input + row.output + row.cache_read + row.cache_write,
        }
    }

    fn total(&self) -> i64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    fn cost_label(&self) -> String {
        if self.unpriced > 0 && self.unpriced == self.total() {
            "—".to_owned()
        } else {
            format_usd(self.cost)
        }
    }

    fn parts(&self) -> [(&'static str, i64); 4] {
        [
            ("輸入", self.input),
            ("輸出", self.output),
            ("快取讀取", self.cache_read),
            ("快取寫入", self.cache_write),
        ]
    }
}

struct Ranked {
    driver: DriverKind,
    name: String,
    device: Option<String>,
    sums: Sums,
}

#[derive(Default)]
struct Summary {
    all: Sums,
    /// Oldest first, with a zero for each day nothing was used.
    days: Vec<(String, Sums)>,
    models: Vec<Ranked>,
    accounts: Vec<Ranked>,
}

fn summarize(
    reports: &HashMap<String, TokenUsageReport>,
    device: &str,
    driver: &str,
    range: u32,
) -> Summary {
    let shown: Vec<_> = reports
        .values()
        .filter(|r| device == "all" || r.environment_id == device)
        .collect();
    // Devices in different time zones can disagree about today; the furthest one ends the chart.
    let Some(today) = shown.iter().filter_map(|r| r.today.parse::<NaiveDate>().ok()).max() else {
        return Summary::default();
    };
    let mut days: Vec<(String, Sums)> = (0..range)
        .rev()
        .map(|back| ((today - Days::new(back.into())).to_string(), Sums::default()))
        .collect();
    let mut all = Sums::default();
    let mut models: HashMap<(DriverKind, &str), Ranked> = HashMap::new();
    let mut accounts: HashMap<(&str, DriverKind, &str), Ranked> = HashMap::new();
    for report in &shown {
        for row in report.rows.iter().filter(|r| driver == "all" || driver == r.driver.as_str()) {
            let Some((_, day)) = days.iter_mut().find(|(day, _)| *day == row.day) else { continue };
            day.add(row);
            all.add(row);
            let ranked = |name: &str, device| Ranked {
                driver: row.driver,
                name: name.to_owned(),
                device,
                sums: Sums::default(),
            };
            models
                .entry((row.driver, &row.model))
                .or_insert_with(|| {
                    ranked(if row.model == "unknown" { "未知模型" } else { &row.model }, None)
                })
                .sums
                .add(row);
            accounts
                .entry((&report.environment_id, row.driver, &row.source))
                .or_insert_with(|| {
                    ranked(&row.account, (shown.len() > 1).then(|| report.environment_name.clone()))
                })
                .sums
                .add(row);
        }
    }
    let sorted = |rows: Vec<Ranked>| {
        let mut rows: Vec<_> = rows.into_iter().filter(|r| r.sums.total() > 0).collect();
        rows.sort_by(|a, b| b.sums.total().cmp(&a.sums.total()).then_with(|| a.name.cmp(&b.name)));
        rows
    };
    Summary {
        all,
        days,
        models: sorted(models.into_values().collect()),
        accounts: sorted(accounts.into_values().collect()),
    }
}

pub fn render_token_usage(
    app: &TavcodeApp,
    width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let range = app.token_range;
    let summary =
        summarize(&app.token_reports, &app.usage_env_filter, &app.usage_driver_filter, range);
    let empty = summary.all.total() == 0;
    let active = range.to_string();
    let ranges = render_md_segmented(
        "token-range",
        &[("1", "今天"), ("7", "7 天"), ("30", "30 天")],
        &active,
        Some(t.muted),
        t,
        cx,
        |this, days, cx| {
            this.token_range = days.parse().unwrap_or(TOKEN_DAYS);
            cx.notify();
        },
    );

    div()
        .flex()
        .flex_col()
        .gap(px(22.0))
        .child(
            div()
                .mx(px(4.0))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(14.0))
                .child(div().flex().items_baseline().gap(px(20.0)).when(!empty, |el| {
                    let headline = |text: String| {
                        div()
                            .text_size(px(30.0))
                            .line_height(px(36.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(text))
                    };
                    el.child(headline(format_tokens(summary.all.total()))).child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.0))
                            .child(headline(summary.all.cost_label()))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(cost_note(&summary.all))),
                            ),
                    )
                }))
                .child(ranges),
        )
        .map(|el| {
            if empty {
                return el.child(
                    div()
                        .py(px(28.0))
                        .flex()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(t.text_muted)
                        .child(if app.modal_state.tokens_refreshing {
                            "讀取對話紀錄中…"
                        } else {
                            "這段期間沒有使用紀錄"
                        }),
                );
            }
            el.child(
                div().mx(px(4.0)).flex().flex_wrap().gap_x(px(36.0)).gap_y(px(10.0)).children(
                    summary.all.parts().map(|(label, value)| {
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div().text_size(px(12.0)).text_color(t.text_muted).child(label),
                            )
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(SharedString::from(format_tokens(value))),
                            )
                    }),
                ),
            )
            .when(range > 1, |el| el.child(render_days(&summary.days, t)))
            .child(render_ranking("模型", &summary.models, width, t))
            .child(render_ranking("帳號", &summary.accounts, width, t))
        })
        .into_any_element()
}

/// Subscriptions do not charge per token, so the amount must not read like a bill.
fn cost_note(all: &Sums) -> String {
    if all.unpriced == 0 {
        return "依 API 牌價估算".to_owned();
    }
    format!("依 API 牌價估算，{} 查無價格", format_tokens(all.unpriced))
}

fn day_label(day: &str) -> String {
    let short = day.get(5..).unwrap_or(day);
    short.split('-').map(|n| n.trim_start_matches('0')).collect::<Vec<_>>().join("/")
}

fn render_days(days: &[(String, Sums)], t: &ThemeTokens) -> AnyElement {
    const HEIGHT: f32 = 150.0;
    let max = days.iter().map(|(_, s)| s.total()).max().unwrap_or(0).max(1);
    let peak = days.iter().rposition(|(_, s)| s.total() == max);
    let step = if days.len() > 10 { 7 } else { 1 };
    let last = days.len() - 1;
    let fill = mix_color(t.accent, t.canvas, 0.80);
    div()
        .mx(px(4.0))
        .flex()
        .children(days.iter().enumerate().map(|(i, (day, sums))| {
            let total = sums.total();
            // A used day always shows, however small it is next to the busiest one.
            let height = if total > 0 { (total as f32 / max as f32 * HEIGHT).max(2.0) } else { 0.0 };
            let detail = sums
                .parts()
                .map(|(label, value)| format!("{label} {}", format_tokens(value)))
                .join("\n");
            div()
                .id(SharedString::from(format!("token-day-{day}")))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .rounded(px(6.0))
                .hover(|s| s.bg(t.hover_overlay()))
                .tip(
                    format!(
                        "{}　{}　{}\n{detail}",
                        day_label(day),
                        format_tokens(total),
                        sums.cost_label()
                    ),
                    t,
                )
                .child(
                    div()
                        .h(px(HEIGHT + 20.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_end()
                        .border_b_1()
                        .border_color(t.border)
                        .when(peak == Some(i), |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .h(px(18.0))
                                    .text_size(px(11.0))
                                    .text_color(t.text_muted)
                                    .whitespace_nowrap()
                                    .child(SharedString::from(format_tokens(total))),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .w(relative(0.62))
                                .max_w(px(24.0))
                                .h(px(height))
                                .rounded_t(px(4.0_f32.min(height)))
                                .bg(fill),
                        ),
                )
                .child(
                    div()
                        .h(px(20.0))
                        .flex()
                        .justify_center()
                        .items_end()
                        .text_size(px(11.0))
                        .text_color(t.text_muted)
                        .whitespace_nowrap()
                        .when((last - i) % step == 0, |el| {
                            el.child(SharedString::from(day_label(day)))
                        }),
                )
        }))
        .into_any_element()
}

fn render_ranking(title: &'static str, rows: &[Ranked], width: f32, t: &ThemeTokens) -> AnyElement {
    // A narrow dialog keeps the totals; the split stays readable at the top.
    let split = width >= 840.0;
    let max = rows.first().map_or(1, |r| r.sums.total()).max(1);
    let number = |text: String, strong: bool| {
        div()
            .w(px(84.0))
            .flex_none()
            .flex()
            .justify_end()
            .when(strong, |s| s.font_weight(FontWeight::SEMIBOLD))
            .when(!strong, |s| s.text_color(t.text_muted))
            .child(SharedString::from(text))
    };
    let heads = Sums::default().parts().map(|(label, _)| label);
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .mx(px(4.0))
                .mb(px(8.0))
                .pr(px(12.0))
                .flex()
                .items_end()
                .text_size(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .when(split, |el| {
                    el.children(heads.map(|label| number(label.to_owned(), false)))
                }).child(number("合計".to_owned(), false))
                .child(number("估算".to_owned(), false)),
        )
        .child(
            div()
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .px(px(16.0))
                .flex()
                .flex_col()
                .children(rows.iter().enumerate().map(|(i, row)| {
                    let share = row.sums.total() as f32 / max as f32;
                    div()
                        .when(i > 0, |s| s.border_t_1().border_color(t.border))
                        .py(px(11.0))
                        .flex()
                        .items_center()
                        .text_size(px(13.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pr(px(16.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(driver_mark(row.driver, 16.0, t))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex()
                                                .items_baseline()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(14.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child(SharedString::from(row.name.clone())),
                                                )
                                                .when_some(row.device.clone(), |el, device| {
                                                    el.child(
                                                        div()
                                                            .flex_none()
                                                            .text_size(px(12.0))
                                                            .text_color(t.text_muted)
                                                            .child(SharedString::from(device)),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .mt(px(5.0))
                                                .h(px(4.0))
                                                .rounded(px(4.0))
                                                .bg(with_alpha(t.text, 0.09))
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(relative(share))
                                                        .min_w(px(2.0))
                                                        .rounded(px(4.0))
                                                        .bg(mix_color(t.accent, t.muted, 0.80)),
                                                ),
                                        ),
                                ),
                        )
                        .when(split, |el| {
                            el.children(
                                row.sums.parts().map(|(_, n)| number(format_tokens(n), false)),
                            )
                        })
                        .child(number(format_tokens(row.sums.total()), true))
                        .child(number(row.sums.cost_label(), true))
                })),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reports() -> HashMap<String, TokenUsageReport> {
        let row = |day: &str, driver: &str, source: &str, account: &str, model: &str, n: i64| {
            serde_json::json!({ "day": day, "driver": driver, "source": source, "account": account,
                "model": model, "input": n, "output": n, "cacheRead": n * 2, "cacheWrite": 0,
                "cost": (model != "gpt").then_some(n as f64) })
        };
        let report = |id: &str, rows: Vec<serde_json::Value>| {
            let report = serde_json::json!({ "environmentId": id, "environmentName": id,
                "today": "2026-12-30", "rows": rows });
            (id.to_owned(), serde_json::from_value(report).unwrap())
        };
        HashMap::from([
            report("pc", vec![
                row("2026-12-30", "claude", "a", "工作", "opus", 10),
                row("2026-12-24", "claude", "b", "私人", "opus", 5),
                row("2026-12-23", "codex", "c", "Codex", "gpt", 100),
            ]),
            report("laptop", vec![row("2026-12-30", "claude", "a", "工作", "opus", 1)]),
        ])
    }

    #[test]
    fn ranges_and_filters_cut_the_same_report() {
        let reports = reports();
        let week = summarize(&reports, "all", "all", 7);
        assert_eq!(week.all, Sums { input: 16, output: 16, cache_read: 32, cache_write: 0, cost: 16.0, unpriced: 0 });
        assert_eq!(week.all.cost_label(), "$16.00");
        assert_eq!(week.days.len(), 7);
        assert_eq!((week.days[0].0.as_str(), week.days[0].1.total()), ("2026-12-24", 20));
        // One model adds up over devices; the same folder path on two devices is two accounts.
        assert_eq!(week.models.len(), 1);
        assert_eq!(week.accounts.len(), 3);
        assert_eq!(week.accounts[0].device.as_deref(), Some("pc"));

        assert_eq!(summarize(&reports, "all", "all", 1).all.total(), 44);
        assert_eq!(summarize(&reports, "pc", "codex", 30).all.total(), 400);
        let month = summarize(&reports, "pc", "all", 30);
        assert_eq!((month.models[0].name.as_str(), month.models[0].sums.cost_label()), ("gpt", "—".into()));
        assert_eq!((month.all.cost, month.all.unpriced), (15.0, 400));
        assert!(summarize(&HashMap::new(), "all", "all", 7).days.is_empty());
    }
}

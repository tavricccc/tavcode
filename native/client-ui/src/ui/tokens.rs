//! Token tab of the usage dialog: what every account on every device has used.

use crate::ui::shapes::Smooth;
use crate::ui::parts::Tactile;
use crate::format::{format_tokens, format_usd};
use crate::protocol::{DriverKind, TokenUsageReport, TokenUsageRow};
use crate::theme::ThemeTokens;
use crate::ui::TavcodeApp;
use crate::ui::modals::settings::{mix_color, render_md_segmented, with_alpha};
use crate::ui::parts::{TooltipExt, driver_mark, icon};
use chrono::{Datelike, Days, NaiveDate};
use gpui::{AnyElement, Context, FontWeight, Rgba, SharedString, div, prelude::*, px, relative, rgb};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Everything ever counted. Every range and filter is cut from this one report.
pub const TOKEN_DAYS: u32 = 36_500;

/// Colours for the busiest names of a grouping; the rest share the last one.
const COLORS: usize = 7;
const TIP_ROWS: usize = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    #[default]
    Model,
    Driver,
    Account,
    Device,
}

impl Group {
    const ALL: [(Self, &str, &str); 4] = [
        (Self::Model, "model", "模型"),
        (Self::Driver, "driver", "Agent"),
        (Self::Account, "account", "帳號"),
        (Self::Device, "device", "裝置"),
    ];

    fn ids(self) -> (&'static str, &'static str) {
        let (_, id, label) = Self::ALL[self as usize];
        (id, label)
    }

    /// A key that tells names apart, and what to show for it.
    fn describe(self, report: &TokenUsageReport, row: &TokenUsageRow) -> (String, String) {
        let driver = row.driver.as_str();
        match self {
            Self::Model => {
                let name = if row.model == "unknown" { "未知模型" } else { &row.model };
                (format!("{driver}\n{}", row.model), name.to_owned())
            }
            Self::Driver => {
                let name = match row.driver {
                    DriverKind::Claude => "Claude",
                    DriverKind::Codex => "Codex",
                    DriverKind::Antigravity => "Antigravity",
                };
                (driver.to_owned(), name.to_owned())
            }
            Self::Account => {
                (format!("{}\n{driver}\n{}", report.environment_id, row.source), row.account.clone())
            }
            Self::Device => (report.environment_id.clone(), report.environment_name.clone()),
        }
    }
}

/// What the token tab shows.
#[derive(Debug, Clone)]
pub struct TokenView {
    /// Days up to today, or 0 for all of them.
    range: u32,
    group: Group,
    /// Charts dollars instead of tokens.
    by_cost: bool,
    /// The key and name picked in each grouping.
    focus: BTreeMap<Group, (String, String)>,
    /// The key of one bar, which everything but the chart is then limited to.
    picked: Option<String>,
}

impl Default for TokenView {
    fn default() -> Self {
        Self {
            range: 30,
            group: Group::Model,
            by_cost: false,
            focus: BTreeMap::new(),
            picked: None,
        }
    }
}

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

    /// The share of the prompt that came from the cache.
    fn cache_hit_label(&self) -> String {
        let prompt = self.input + self.cache_read + self.cache_write;
        if prompt == 0 {
            return "—".to_owned();
        }
        format!("{:.1}%", self.cache_read as f64 / prompt as f64 * 100.0)
    }

    fn metric(&self, by_cost: bool) -> f64 {
        if by_cost { self.cost } else { self.total() as f64 }
    }

    fn metric_label(&self, by_cost: bool) -> String {
        if by_cost { self.cost_label() } else { format_tokens(self.total()) }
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

#[derive(Debug, Clone)]
struct Ranked {
    key: String,
    driver: Option<DriverKind>,
    name: String,
    device: Option<String>,
    color: usize,
    sums: Sums,
}

/// One day, or a week or month in a long range.
struct Bar {
    key: String,
    label: String,
    title: String,
    sums: Sums,
    ranks: Vec<Ranked>,
}

#[derive(Default)]
struct Summary {
    all: Sums,
    active_days: usize,
    /// Oldest first, with an empty bar where nothing was used.
    bars: Vec<Bar>,
    ranks: Vec<Ranked>,
}

/// By all-time use, so no filter or range repaints a name.
fn colors_of(reports: &HashMap<String, TokenUsageReport>, group: Group) -> HashMap<String, usize> {
    let mut totals: HashMap<String, i64> = HashMap::new();
    for report in reports.values() {
        for row in &report.rows {
            let mut sums = Sums::default();
            sums.add(row);
            *totals.entry(group.describe(report, row).0).or_default() += sums.total();
        }
    }
    let mut totals: Vec<_> = totals.into_iter().collect();
    totals.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    totals.into_iter().enumerate().map(|(i, (key, _))| (key, i.min(COLORS))).collect()
}

/// Key, label and title of the bar for a day. Bars stay readable: days up to two months,
/// then weeks up to a year, then months.
fn bar_of(day: NaiveDate, days: i64) -> (String, String, String) {
    let short = |day: NaiveDate| format!("{}/{}", day.month(), day.day());
    if days <= 62 {
        return (day.to_string(), short(day), short(day));
    }
    if days <= 371 {
        let monday = day - Days::new(day.weekday().num_days_from_monday().into());
        let title = format!("{}–{}", short(monday), short(monday + Days::new(6)));
        return (monday.to_string(), short(monday), title);
    }
    (day.format("%Y-%m").to_string(), format!("{} 月", day.month()), day.format("%Y/%m").to_string())
}

/// Same rules as `summarizeTokens` in `apps/web/src/lib/tokens.ts`.
fn summarize(
    reports: &HashMap<String, TokenUsageReport>,
    device: &str,
    driver: &str,
    view: &TokenView,
) -> Summary {
    let shown: Vec<_> =
        reports.values().filter(|r| device == "all" || r.environment_id == device).collect();
    // Devices in different time zones can disagree about today; the furthest one ends the chart.
    let Some(today) = shown.iter().filter_map(|r| r.today.parse::<NaiveDate>().ok()).max() else {
        return Summary::default();
    };
    let from = if view.range > 0 {
        today - Days::new((view.range - 1).into())
    } else {
        let days = shown.iter().flat_map(|r| &r.rows).filter_map(|row| row.day.parse().ok());
        days.min().unwrap_or(today).min(today)
    };
    let span = (today - from).num_days() + 1;
    let mut bars: Vec<(Bar, HashMap<String, Ranked>)> = Vec::new();
    for day in from.iter_days().take(span as usize) {
        let (key, label, title) = bar_of(day, span);
        if bars.last().is_none_or(|(bar, _)| bar.key != key) {
            let bar = Bar { key, label, title, sums: Sums::default(), ranks: Vec::new() };
            bars.push((bar, HashMap::new()));
        }
    }
    let colors = colors_of(reports, view.group);
    let rank = |into: &mut HashMap<String, Ranked>, report: &TokenUsageReport, row: &TokenUsageRow| {
        let (key, name) = view.group.describe(report, row);
        into.entry(key.clone())
            .or_insert_with(|| Ranked {
                color: colors.get(&key).copied().unwrap_or(COLORS),
                key,
                driver: (view.group != Group::Device).then_some(row.driver),
                name,
                device: (view.group == Group::Account && shown.len() > 1)
                    .then(|| report.environment_name.clone()),
                sums: Sums::default(),
            })
            .sums
            .add(row);
    };
    let mut all = Sums::default();
    let mut ranks = HashMap::new();
    let mut active_days = HashSet::new();
    for report in &shown {
        for row in report.rows.iter().filter(|r| driver == "all" || driver == r.driver.as_str()) {
            let Ok(day) = row.day.parse::<NaiveDate>() else { continue };
            if day < from || day > today {
                continue;
            }
            let missed = |group: &Group, key: &String| group.describe(report, row).0 != *key;
            let missed: Vec<_> =
                view.focus.iter().filter(|(g, (key, _))| missed(g, key)).map(|(g, _)| *g).collect();
            let key = bar_of(day, span).0;
            let in_picked = view.picked.as_ref().is_none_or(|picked| *picked == key);
            // The list keeps the names beside the picked one, so another can be picked directly.
            if in_picked && missed.iter().all(|g| *g == view.group) {
                rank(&mut ranks, report, row);
            }
            if !missed.is_empty() {
                continue;
            }
            if let Some((bar, names)) = bars.iter_mut().find(|(bar, _)| bar.key == key) {
                bar.sums.add(row);
                rank(names, report, row);
            }
            if in_picked {
                all.add(row);
                active_days.insert(day);
            }
        }
    }
    let sorted = |rows: HashMap<String, Ranked>| {
        let mut rows: Vec<_> = rows.into_values().filter(|r| r.sums.total() > 0).collect();
        rows.sort_by(|a, b| {
            let value = |r: &Ranked| r.sums.metric(view.by_cost);
            value(b)
                .total_cmp(&value(a))
                .then_with(|| b.sums.total().cmp(&a.sums.total()))
                .then_with(|| a.name.cmp(&b.name))
        });
        rows
    };
    Summary {
        all,
        active_days: active_days.len(),
        bars: bars.into_iter().map(|(bar, names)| Bar { ranks: sorted(names), ..bar }).collect(),
        ranks: sorted(ranks),
    }
}

/// The palette of `.tokens` in `apps/web/src/dialogs.css`.
fn series_color(slot: usize, t: &ThemeTokens) -> Rgba {
    const LIGHT: [u32; COLORS] =
        [0x257de0, 0xf47230, 0x00b894, 0xf2a600, 0xee7fac, 0x008a17, 0x6a4ce2];
    const DARK: [u32; COLORS] =
        [0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef];
    let palette = if t.dark { DARK } else { LIGHT };
    palette.get(slot).map_or_else(|| mix_color(t.text, t.canvas, 0.38), |hex| rgb(*hex))
}

pub fn render_token_usage(
    app: &TavcodeApp,
    width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let view = &app.token_view;
    let summary = summarize(&app.token_reports, &app.usage_env_filter, &app.usage_driver_filter, view);
    let empty = summary.all.total() == 0;
    let range = view.range.to_string();
    let ranges = render_md_segmented(
        "token-range",
        &[("1", "今天"), ("7", "7 天"), ("30", "30 天"), ("0", "全部")],
        &range,
        Some(t.muted),
        t,
        cx,
        |this, days, cx| {
            this.token_view.range = days.parse().unwrap_or_default();
            this.token_view.picked = None;
            cx.notify();
        },
    )
    .into_any_element();
    let groups = Group::ALL.map(|(_, id, label)| (id, label));
    let groups = render_md_segmented(
        "token-group",
        if app.token_reports.len() > 1 { &groups } else { &groups[..3] },
        view.group.ids().0,
        Some(t.muted),
        t,
        cx,
        |this, picked, cx| {
            if let Some((group, ..)) = Group::ALL.into_iter().find(|(_, id, _)| *id == picked) {
                this.token_view.group = group;
            }
            cx.notify();
        },
    )
    .into_any_element();
    let metrics = render_md_segmented(
        "token-metric",
        &[("tokens", "Token"), ("cost", "金額")],
        if view.by_cost { "cost" } else { "tokens" },
        Some(t.muted),
        t,
        cx,
        |this, picked, cx| {
            this.token_view.by_cost = picked == "cost";
            cx.notify();
        },
    )
    .into_any_element();
    let mut chips: Vec<(Option<Group>, String)> = Vec::new();
    if let Some(picked) = &view.picked {
        let title = summary.bars.iter().find(|bar| bar.key == *picked).map(|bar| bar.title.clone());
        chips.push((None, title.unwrap_or_else(|| picked.clone())));
    }
    chips.extend(view.focus.iter().map(|(group, (_, name))| (Some(*group), name.clone())));
    let filtered = !chips.is_empty();
    let mut parts = summary.all.parts().map(|(label, n)| (label, format_tokens(n))).to_vec();
    if summary.active_days > 1 {
        let days = summary.active_days;
        let average = if view.by_cost {
            Sums { cost: summary.all.cost / days as f64, ..summary.all }.cost_label()
        } else {
            format_tokens((summary.all.total() as f64 / days as f64).round() as i64)
        };
        parts.push(("使用天數", format!("{days} 天")));
        parts.push(("使用日平均", average));
    }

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
                    el.child(headline(format_tokens(summary.all.total())))
                        .child(headline(summary.all.cost_label()))
                        .when(summary.all.unpriced > 0, |el| {
                            el.child(
                                div().text_size(px(12.0)).text_color(t.text_muted).child(
                                    SharedString::from(format!(
                                        "{} 查無價格",
                                        format_tokens(summary.all.unpriced)
                                    )),
                                ),
                            )
                        })
                }))
                .child(ranges),
        )
        .child(
            div()
                .mx(px(4.0))
                .flex()
                .flex_wrap()
                .justify_between()
                .gap(px(10.0))
                .child(groups)
                .child(metrics),
        )
        .when(filtered, |el| {
            el.child(div().mx(px(4.0)).flex().flex_wrap().gap(px(8.0)).children(
                chips.into_iter().enumerate().map(|(i, (group, name))| {
                    div()
                        .id(("token-chip", i))
                        .h(px(28.0))
                        .max_w_full()
                        .pl(px(12.0))
                        .pr(px(9.0))
                        .rounded(px(t.pill_radius(28.0)))
                        .bg(with_alpha(t.accent, 0.14))
                        .hover(|s| s.bg(with_alpha(t.accent, 0.22)))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(13.0))
                        .on_pick(cx.listener(move |this, _, _, cx| {
                            match group {
                                Some(group) => drop(this.token_view.focus.remove(&group)),
                                None => this.token_view.picked = None,
                            }
                            cx.notify();
                        }))
                        .child(div().min_w_0().truncate().child(SharedString::from(name)))
                        .child(icon("x", 14.0, t.text))
                }),
            ))
        })
        .map(|el| {
            if empty && view.picked.is_none() {
                return el.child(
                    div()
                        .py(px(28.0))
                        .flex()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(t.text_muted)
                        .child(if app.modal_state.tokens_refreshing {
                            "讀取對話紀錄中…"
                        } else if filtered {
                            "沒有符合篩選條件的紀錄"
                        } else {
                            "這段期間沒有使用紀錄"
                        }),
                );
            }
            el.child(
                div().mx(px(4.0)).flex().flex_wrap().gap_x(px(36.0)).gap_y(px(10.0)).children(
                    parts.into_iter().map(|(label, value)| {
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
                                    .child(SharedString::from(value)),
                            )
                    }),
                ),
            )
            .when(summary.bars.len() > 1, |el| el.child(render_bars(&summary.bars, view, t, cx)))
            .when(!summary.ranks.is_empty(), |el| {
                el.child(render_ranking(&summary.ranks, view, width, t, cx))
            })
        })
        .into_any_element()
}

fn render_bars(
    bars: &[Bar],
    view: &TokenView,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    const HEIGHT: f32 = 150.0;
    let value = |sums: &Sums| sums.metric(view.by_cost);
    let max = bars.iter().map(|bar| value(&bar.sums)).fold(0.0, f64::max);
    let peak = bars.iter().rposition(|bar| max > 0.0 && value(&bar.sums) == max);
    let step = if bars.len() > 10 { bars.len().div_ceil(6).max(7) } else { 1 };
    let last = bars.len() - 1;
    div()
        .mx(px(4.0))
        .flex()
        .children(bars.iter().enumerate().map(|(i, bar)| {
            let total = value(&bar.sums);
            // A used day always shows, however small it is next to the busiest one.
            let height = if total > 0.0 { ((total / max) as f32 * HEIGHT).max(2.0) } else { 0.0 };
            let mut stack = [0.0; COLORS + 1];
            for rank in &bar.ranks {
                stack[rank.color] += value(&rank.sums);
            }
            let mut tip = format!(
                "{}　{}　{}",
                bar.title,
                format_tokens(bar.sums.total()),
                bar.sums.cost_label()
            );
            for rank in bar.ranks.iter().take(TIP_ROWS) {
                tip += &format!("\n{}　{}", rank.name, rank.sums.metric_label(view.by_cost));
            }
            if bar.ranks.len() > TIP_ROWS {
                tip += &format!("\n還有 {} 項", bar.ranks.len() - TIP_ROWS);
            }
            let picked = view.picked.as_ref() == Some(&bar.key);
            let key = bar.key.clone();
            // Listed from the top down, without slivers too thin to see.
            let visible = |part: f64| part > 0.0 && (part / total) as f32 * height >= 0.5;
            let segments: Vec<_> =
                stack.into_iter().enumerate().rev().filter(|(_, part)| visible(*part)).collect();
            let gaps = segments.len().saturating_sub(1) as f32;
            let gap = if height > gaps * 4.0 { 1.0 } else { 0.0 };
            let room = height - gaps * gap;
            div()
                .id(SharedString::from(format!("token-bar-{}", bar.key)))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .rounded(px(t.small_radius()))
                .when(picked, |s| s.bg(t.hover_overlay()))
                .hover(|s| s.bg(t.hover_overlay()))
                .active(|s| s.bg(t.press_overlay()))
                .on_pick(cx.listener(move |this, _, _, cx| {
                    this.token_view.picked = (!picked).then(|| key.clone());
                    cx.notify();
                }))
                .tip(tip, t)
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
                                    .child(SharedString::from(bar.sums.metric_label(view.by_cost))),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .w(relative(0.62))
                                .max_w(px(24.0))
                                .h(px(height))
                                .flex()
                                .flex_col()
                                .gap(px(gap))
                                .when(view.picked.is_some() && !picked, |s| s.opacity(0.35))
                                .children(segments.into_iter().enumerate().map(|(n, (slot, part))| {
                                    let part = (part / total) as f32 * room;
                                    div()
                                        .flex_none()
                                        .w_full()
                                        .h(px(part))
                                        .when(n == 0, |s| s.rounded_t(px(4.0_f32.min(part))))
                                        .bg(series_color(slot, t))
                                })),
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
                            el.child(SharedString::from(bar.label.clone()))
                        }),
                )
        }))
        .into_any_element()
}

fn render_ranking(
    rows: &[Ranked],
    view: &TokenView,
    width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let group = view.group;
    let focused = view.focus.get(&group).map(|(key, _)| key);
    // A narrow dialog keeps the totals; the split stays readable at the top.
    let split = width >= 840.0;
    let value = |row: &Ranked| row.sums.metric(view.by_cost);
    let part_of = |whole: f64, row: &Ranked| if whole > 0.0 { (value(row) / whole) as f32 } else { 0.0 };
    let max = rows.first().map_or(0.0, value);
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
                        .pr(px(16.0))
                        .flex()
                        .items_end()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(group.ids().1),
                        )
                        .child(div().text_color(t.text_muted).child("快取命中")),
                )
                .when(split, |el| {
                    el.children(heads.map(|label| number(label.to_owned(), false)))
                }).child(number("合計".to_owned(), false))
                .child(number("估算".to_owned(), false)),
        )
        .child(
            div()
                .smooth(t.card_radius(), t.muted)
                .overflow_hidden()
                .flex()
                .flex_col()
                .children(rows.iter().enumerate().map(|(i, row)| {
                    let share = part_of(max, row);
                    let picked = focused == Some(&row.key);
                    let entry = (row.key.clone(), row.name.clone());
                    let small = |text: String| {
                        div()
                            .flex_none()
                            .text_size(px(12.0))
                            .text_color(t.text_muted)
                            .child(SharedString::from(text))
                    };
                    div()
                        .id(("token-rank", i))
                        .px(px(16.0))
                        .when(i == 0, |s| s.rounded_t(px(t.card_radius())))
                        .when(i + 1 == rows.len(), |s| s.rounded_b(px(t.card_radius())))
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .when(focused.is_some() && !picked, |s| s.opacity(0.45))
                        .on_pick(cx.listener(move |this, _, _, cx| {
                            if picked {
                                this.token_view.focus.remove(&group);
                            } else {
                                this.token_view.focus.insert(group, entry.clone());
                            }
                            cx.notify();
                        }))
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
                                .child(match row.driver {
                                    Some(driver) => driver_mark(driver, 16.0, t).into_any_element(),
                                    None => icon("server", 16.0, t.text_muted).into_any_element(),
                                })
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
                                                    el.child(small(device))
                                                })
                                                .child(div().flex_1())
                                                .child(small(row.sums.cache_hit_label())),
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
                                                        .bg(series_color(row.color, t)),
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

    fn view(range: u32) -> TokenView {
        TokenView { range, ..TokenView::default() }
    }

    fn names(summary: &Summary) -> Vec<&str> {
        summary.ranks.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn ranges_and_filters_cut_the_same_report() {
        let reports = reports();
        let week = summarize(&reports, "all", "all", &view(7));
        assert_eq!(week.all, Sums { input: 16, output: 16, cache_read: 32, cache_write: 0, cost: 16.0, unpriced: 0 });
        assert_eq!(week.all.cost_label(), "$16.00");
        assert_eq!((week.all.cache_hit_label().as_str(), Sums::default().cache_hit_label().as_str()), ("66.7%", "—"));
        assert_eq!((week.bars.len(), week.active_days), (7, 2));
        assert_eq!((week.bars[0].key.as_str(), week.bars[0].sums.total()), ("2026-12-24", 20));
        // One model adds up over devices; the same folder path on two devices is two accounts.
        assert_eq!(week.ranks.len(), 1);
        let accounts = summarize(&reports, "all", "all", &TokenView { group: Group::Account, ..view(7) });
        assert_eq!(accounts.ranks.len(), 3);
        assert_eq!(accounts.ranks[0].device.as_deref(), Some("pc"));
        let devices = summarize(&reports, "all", "all", &TokenView { group: Group::Device, ..view(30) });
        assert_eq!(names(&devices), ["pc", "laptop"]);

        assert_eq!(summarize(&reports, "all", "all", &view(1)).all.total(), 44);
        assert_eq!(summarize(&reports, "pc", "codex", &view(30)).all.total(), 400);
        let month = summarize(&reports, "pc", "all", &view(30));
        assert_eq!((month.ranks[0].name.as_str(), month.ranks[0].sums.cost_label()), ("gpt", "—".into()));
        assert_eq!((month.all.cost, month.all.unpriced), (15.0, 400));
        let cost = summarize(&reports, "pc", "all", &TokenView { by_cost: true, ..view(30) });
        assert_eq!(cost.ranks[0].name, "opus");
        assert!(summarize(&HashMap::new(), "all", "all", &view(7)).bars.is_empty());
    }

    #[test]
    fn picks_narrow_the_numbers_but_keep_the_ways_out() {
        let reports = reports();
        let picked = Some("2026-12-23".to_owned());
        let day = summarize(&reports, "all", "all", &TokenView { picked, ..view(30) });
        assert_eq!((day.all.total(), names(&day)), (400, vec!["gpt"]));
        assert_eq!(day.bars.iter().filter(|bar| bar.sums.total() > 0).count(), 3);

        let all = summarize(&reports, "all", "all", &view(30));
        let opus = all.ranks.iter().find(|r| r.name == "opus").unwrap();
        let focus = BTreeMap::from([(Group::Model, (opus.key.clone(), opus.name.clone()))]);
        let model = summarize(&reports, "all", "all", &TokenView { focus: focus.clone(), ..view(30) });
        assert_eq!((model.all.total(), model.ranks.len()), (64, 2));
        let driver = TokenView { focus, group: Group::Driver, ..view(30) };
        assert_eq!(names(&summarize(&reports, "all", "all", &driver)), ["Claude"]);
        // The colour belongs to the name, whatever is filtered.
        assert_eq!((opus.color, summarize(&reports, "all", "all", &view(7)).ranks[0].color), (1, 1));
    }

    #[test]
    fn all_time_is_grouped_into_weeks_then_months() {
        let since = |day: &str| {
            let mut report = reports().remove("laptop").unwrap();
            report.rows.push(TokenUsageRow { day: day.to_owned(), ..report.rows[0].clone() });
            summarize(&HashMap::from([("laptop".to_owned(), report)]), "all", "all", &view(0)).bars
        };
        let days = since("2026-12-01");
        assert_eq!((days.len(), days[0].key.as_str()), (30, "2026-12-01"));
        let weeks = since("2026-07-01");
        assert_eq!((weeks[0].title.as_str(), weeks.last().unwrap().key.as_str()), ("6/29–7/5", "2026-12-28"));
        let months = since("2024-03-05");
        assert_eq!((months.len(), months[0].title.as_str()), (34, "2024/03"));
    }
}

//! Formatting helpers for timestamps, quota countdowns, and compact counts.

use chrono::{DateTime, Datelike, Local, Utc};

pub fn single_line_title(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn format_relative_time(iso: &str) -> String {
    let Ok(dt) = DateTime::parse_from_rfc3339(iso) else {
        return String::new();
    };
    relative_label(Utc::now().signed_duration_since(dt.with_timezone(&Utc)).num_seconds())
}

fn relative_label(secs: i64) -> String {
    match secs.max(0) {
        s if s < 60 => "剛剛".to_string(),
        s if s < 3_600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h", s / 3_600),
        s if s < 30 * 86_400 => format!("{}d", s / 86_400),
        s => format!("{}mo", s / (30 * 86_400)),
    }
}

/// Time until a scheduled message goes out, as shown on the sidebar chip.
pub fn format_short_countdown(iso: &str, queued: bool) -> String {
    let secs = DateTime::parse_from_rfc3339(iso)
        .map(|dt| dt.with_timezone(&Utc).signed_duration_since(Utc::now()).num_seconds())
        .unwrap_or(0);
    if secs <= 60 {
        return if queued { "即將送出" } else { "即將恢復" }.to_string();
    }
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    match h {
        24.. => format!("{}d {}h", h / 24, h % 24),
        1.. => format!("{h}h {m}m"),
        _ => format!("{m}m"),
    }
}

/// When a quota resets, with the day unless it is today, such as `明天 上午09:05`.
pub fn format_reset_time(iso: &str, now: DateTime<Utc>) -> String {
    let Ok(at) = DateTime::parse_from_rfc3339(iso) else { return String::new() };
    let day = at.with_timezone(&Local).date_naive();
    let clock = crate::timeline::format_clock_time(iso);
    match (day - now.with_timezone(&Local).date_naive()).num_days() {
        0 => clock,
        1 => format!("明天 {clock}"),
        _ => format!("{}月{}日 {clock}", day.month(), day.day()),
    }
}

/// How long until then, in words. `None` once it has come.
pub fn format_wait(iso: &str, now: DateTime<Utc>) -> Option<String> {
    let at = DateTime::parse_from_rfc3339(iso).ok()?;
    let seconds = at.with_timezone(&Utc).signed_duration_since(now).num_seconds();
    if seconds <= 0 {
        return None;
    }
    let minutes = (seconds + 59) / 60;
    Some(match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, m) => format!("{m} 分鐘"),
        (0, h, 0) => format!("{h} 小時"),
        (0, h, m) => format!("{h} 小時 {m} 分"),
        (d, 0, _) => format!("{d} 天"),
        (d, h, _) => format!("{d} 天 {h} 小時"),
    })
}

/// Time a subagent took.
pub fn format_short_duration(ms: i64) -> String {
    let sec = (ms / 1000).max(0);
    match (sec / 60, sec % 60) {
        (0, 0) => "<1s".to_string(),
        (0, s) => format!("{s}s"),
        (m, 0) => format!("{m}m"),
        (m, s) => format!("{m}m {s}s"),
    }
}

pub fn editor_display_name(editor: &str) -> &'static str {
    match editor.to_ascii_lowercase().as_str() {
        "code" | "vscode" => "VS Code",
        "cursor" => "Cursor",
        "windsurf" => "Windsurf",
        "zed" => "Zed",
        _ => "VS Code Insiders",
    }
}

pub fn format_reset_countdown(resets_at: Option<&str>) -> Option<String> {
    let iso = resets_at?;
    let dt = DateTime::parse_from_rfc3339(iso).ok()?;
    let secs = dt
        .with_timezone(&Utc)
        .signed_duration_since(Utc::now())
        .num_seconds();
    if secs <= 0 {
        return Some("即將重設".to_string());
    }
    let mins = secs / 60;
    let hours = mins / 60;
    let days = hours / 24;
    if days > 0 {
        Some(format!("{days}d {}h", hours % 24))
    } else if hours > 0 {
        Some(format!("{hours}h {}m", mins % 60))
    } else {
        Some(format!("{mins}m"))
    }
}

pub fn remaining_percent(used_percent: f64) -> f64 {
    (100.0 - used_percent).clamp(0.0, 100.0)
}

/// Large counts in 萬 and 億, with about three digits.
pub fn format_tokens(n: i64) -> String {
    let (value, unit) = match n {
        ..10_000 => return n.to_string(),
        // From here 萬 would round up to 10000.
        ..99_995_000 => (n as f64 / 1e4, "萬"),
        _ => (n as f64 / 1e8, "億"),
    };
    let digits = if value < 9.995 { 2 } else if value < 99.95 { 1 } else { 0 };
    format!("{value:.digits$} {unit}")
}

/// US dollars with cents, or whole dollars once cents stop mattering.
pub fn format_usd(usd: f64) -> String {
    if usd > 0.0 && usd < 0.01 {
        return "< $0.01".to_owned();
    }
    if usd < 99.995 {
        return format!("${usd:.2}");
    }
    let mut text = format!("{usd:.0}");
    for at in (1..text.len()).rev().filter(|at| (text.len() - at) % 3 == 0).collect::<Vec<_>>() {
        text.insert(at, ',');
    }
    format!("${text}")
}

#[test]
fn dollars_group_thousands_and_keep_small_amounts_visible() {
    let shown = [0.0, 0.004, 1.5, 99.999, 1234.5, 1_234_567.0].map(format_usd);
    assert_eq!(shown, ["$0.00", "< $0.01", "$1.50", "$100", "$1,234", "$1,234,567"]);
}

#[test]
fn token_counts_change_unit_without_rounding_past_it() {
    let shown = [9_999, 12_345, 123_456, 99_994_999, 99_995_000, 2_091_808_432].map(format_tokens);
    assert_eq!(shown, ["9999", "1.23 萬", "12.3 萬", "9999 萬", "1.00 億", "20.9 億"]);
}

pub fn format_compact_count(n: i64) -> String {
    let short = |v: f64, unit: &str| {
        let text = if v.abs() >= 10.0 {
            format!("{}", v.round())
        } else {
            let rounded = (v * 10.0).round() / 10.0;
            format!("{rounded:.1}")
        };
        format!("{}{unit}", text.strip_suffix(".0").unwrap_or(&text))
    };
    match n.abs() {
        1_000_000.. => short(n as f64 / 1_000_000.0, "m"),
        1_000.. => short(n as f64 / 1_000.0, "k"),
        _ => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_time_is_rounded_up_and_ends() {
        let now = "2026-12-31T00:00:00Z".parse().unwrap();
        assert_eq!(format_wait("2026-12-31T00:00:10Z", now).as_deref(), Some("1 分鐘"));
        assert_eq!(format_wait("2026-12-31T02:05:00Z", now).as_deref(), Some("2 小時 5 分"));
        assert_eq!(format_wait("2027-01-02T03:00:00Z", now).as_deref(), Some("2 天 3 小時"));
        assert_eq!(format_wait("2026-12-31T00:00:00Z", now), None);
    }

    #[test]
    fn matches_the_web_labels() {
        assert_eq!([0, 999, 1_000, 1_250, 12_400, 2_000_000].map(format_compact_count), ["0", "999", "1k", "1.3k", "12k", "2m"]);
        assert_eq!([5, 480, 7_200, 90_000, 5_000_000].map(relative_label), ["剛剛", "8m", "2h", "1d", "1mo"]);
        assert_eq!([400, 42_000, 60_000, 125_000].map(format_short_duration), ["<1s", "42s", "1m", "2m 5s"]);
    }
}

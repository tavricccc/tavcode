//! Formatting helpers for timestamps, quota countdowns, and compact counts.

use chrono::{DateTime, Utc};

pub fn format_relative_time(iso: &str) -> String {
    let Ok(dt) = DateTime::parse_from_rfc3339(iso) else {
        return "剛剛".to_string();
    };
    let diff = Utc::now().signed_duration_since(dt.with_timezone(&Utc));
    let secs = diff.num_seconds().max(0);
    if secs < 60 {
        "剛剛".to_string()
    } else if secs < 3600 {
        format!("{} 分鐘前", secs / 60)
    } else if secs < 86400 {
        format!("{} 小時前", secs / 3600)
    } else {
        format!("{} 天前", secs / 86400)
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

pub fn format_compact_count(n: i64) -> String {
    if n < 0 {
        return "—".to_string();
    }
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

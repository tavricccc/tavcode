use super::*;

/// Extract text content from a thread event payload (`content`, `text`, or `message`).
pub fn event_text(event: &ThreadEvent) -> String {
    event_text_ref(event).to_owned()
}

pub fn event_text_ref(event: &ThreadEvent) -> &str {
    ["content", "text", "message"].into_iter()
        .find_map(|key| event.payload.get(key).and_then(Value::as_str))
        .unwrap_or_default()
}

/// Format an ISO-8601 timestamp as Taiwan clock time, e.g. `下午09:55` or `上午09:05`,
/// matching `Date.prototype.toLocaleTimeString("zh-TW", { hour: "2-digit", minute: "2-digit" })`.
pub fn format_clock_time(iso: &str) -> String {
    let Ok(dt) = DateTime::parse_from_rfc3339(iso) else {
        return String::new();
    };
    let local = dt.with_timezone(&Local);
    let hour24 = local.hour();
    let (period, hour12) = if hour24 < 12 {
        ("上午", if hour24 == 0 { 12 } else { hour24 })
    } else {
        ("下午", if hour24 == 12 { 12 } else { hour24 - 12 })
    };
    format!("{period}{hour12:02}:{:02}", local.minute())
}

/// Format relative time compactly (`剛剛`, `8m`, `2h`, `3d`, `2mo`).
pub fn format_relative_time_compact(iso: &str) -> String {
    let Ok(dt) = DateTime::parse_from_rfc3339(iso) else {
        return String::new();
    };
    let diff_sec = Utc::now()
        .signed_duration_since(dt.with_timezone(&Utc))
        .num_seconds()
        .max(0);
    if diff_sec < 60 {
        return "剛剛".to_string();
    }
    let diff_min = diff_sec / 60;
    if diff_min < 60 {
        return format!("{diff_min}m");
    }
    let diff_hr = diff_min / 60;
    if diff_hr < 24 {
        return format!("{diff_hr}h");
    }
    let diff_day = diff_hr / 24;
    if diff_day < 30 {
        return format!("{diff_day}d");
    }
    format!("{}mo", diff_day / 30)
}

/// Format duration in ms compactly, matching `formatElapsed` / `formatDurationCompact` (`<1s`, `42s`, `1m 23s`, `2m`).
pub fn format_duration(ms: u64) -> String {
    let seconds = ms / 1000;
    let (h, m, s) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    match (h, m) {
        (0, 0) => format!("{s}s"),
        (0, _) => format!("{m}m {s}s"),
        _ => format!("{h}h {m}m {s}s"),
    }
}

pub fn format_elapsed_ms(ms: u64) -> String {
    let sec = ms / 1000;
    if sec < 1 {
        return "<1s".to_string();
    }
    if sec < 60 {
        return format!("{sec}s");
    }
    let m = sec / 60;
    let s = sec % 60;
    if s > 0 {
        format!("{m}m {s}s")
    } else {
        format!("{m}m")
    }
}

/// Collapse Markdown/newlines into a clean single-line summary matching `cleanSingleLine`.
pub fn clean_single_line(raw: &str) -> String {
    let mut s = raw.to_string();
    // Strip fenced code blocks
    while let Some(start) = s.find("```") {
        if let Some(rel_end) = s[start + 3..].find("```") {
            let end = start + 3 + rel_end + 3;
            s.replace_range(start..end, " [程式碼] ");
        } else {
            break;
        }
    }
    let mut out = String::with_capacity(s.len());
    for line in s.lines() {
        let trimmed = line.trim_start_matches('#').trim_start();
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(trimmed);
    }
    let stripped: String = out
        .chars()
        .filter(|c| !matches!(c, '`' | '*' | '_' | '~' | '>'))
        .collect();
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Remove invisible chip padding/joiner characters inserted by `RichParagraph`.
pub fn strip_chip_padding(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{00A0}' | '\u{2009}' | '\u{2060}'))
        .collect()
}

/// Case-insensitive, non-overlapping substring search over a `RichParagraph` raw string.
/// Skips invisible chip padding (`\u{00A0}`, `\u{2009}`, `\u{2060}`) and maps matches back
/// to exact UTF-8 byte ranges in `raw`.
pub fn find_text_matches(raw: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let trimmed = query.trim();
    if trimmed.is_empty() || raw.is_empty() {
        return Vec::new();
    }
    let needle: Vec<char> = trimmed.chars().flat_map(|c| c.to_lowercase()).collect();
    if needle.is_empty() {
        return Vec::new();
    }

    // Build lowered char stream with each lowered char pointing to its source byte range in `raw`.
    let mut hay: Vec<(char, usize, usize)> = Vec::with_capacity(raw.len());
    for (byte_idx, ch) in raw.char_indices() {
        if matches!(ch, '\u{00A0}' | '\u{2009}' | '\u{2060}') {
            continue;
        }
        let end = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            hay.push((lc, byte_idx, end));
        }
    }

    let n_len = needle.len();
    if hay.len() < n_len {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut i = 0;
    while i + n_len <= hay.len() {
        let mut matched = true;
        for j in 0..n_len {
            if hay[i + j].0 != needle[j] {
                matched = false;
                break;
            }
        }
        if matched {
            let start = hay[i].1;
            let end = hay[i + n_len - 1].2;
            if start < end {
                out.push(start..end);
            }
            i += n_len;
        } else {
            i += 1;
        }
    }
    out
}

/// Join non-empty selected slices across paragraphs, bubbles, code blocks, and table cells.
/// Each item is `(raw_slice, separator_before_this_node)`.
pub fn join_selected_segments<'a>(segments: &[(&'a str, &'a str)]) -> String {
    let mut out = String::new();
    let mut first = true;
    for &(raw_slice, sep) in segments {
        let clean = strip_chip_padding(raw_slice);
        if clean.is_empty() {
            continue;
        }
        if !first {
            out.push_str(sep);
        }
        out.push_str(&clean);
        first = false;
    }
    out
}

/// Milliseconds since 1970 of an ISO-8601 time.
pub fn parse_ms(iso: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(iso).ok().map(|at| at.timestamp_millis())
}

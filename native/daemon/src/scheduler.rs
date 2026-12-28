use chrono::{DateTime, Datelike, Duration, Local, Timelike};

fn match_cron_field(expr: &str, value: u32, min: u32, max: u32) -> bool {
    for raw in expr.split(',') {
        let part = raw.trim();
        if part.is_empty() {
            continue;
        }
        let (range_part, step) = if let Some((l, r)) = part.split_once('/') {
            let Ok(s) = r.parse::<u32>() else { return false };
            if s == 0 {
                return false;
            }
            (l, s)
        } else {
            (part, 1)
        };
        if range_part == "*" {
            if (value - min) % step == 0 {
                return true;
            }
            continue;
        }
        if let Some((a, b)) = range_part.split_once('-') {
            let (Ok(start), Ok(end)) = (a.parse::<u32>(), b.parse::<u32>()) else {
                return false;
            };
            if start < min || end > max || start > end {
                return false;
            }
            if value >= start && value <= end && (value - start) % step == 0 {
                return true;
            }
            continue;
        }
        let Ok(single) = range_part.parse::<u32>() else {
            return false;
        };
        if single < min || single > max {
            return false;
        }
        if value == single {
            return true;
        }
    }
    false
}

/// Computes the next matching local DateTime strictly after `from` for a 5-field cron expression.
pub fn compute_next_cron_run(cron_expr: &str, from: DateTime<Local>) -> Option<DateTime<Local>> {
    let fields: Vec<&str> = cron_expr.split_whitespace().collect();
    if fields.len() != 5 {
        return None;
    }
    for f in &fields {
        if !f
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'*' | b',' | b'/' | b'-'))
        {
            return None;
        }
    }
    let (min_f, hour_f, dom_f, mon_f, dow_f) =
        (fields[0], fields[1], fields[2], fields[3], fields[4]);

    let truncated = from
        .with_second(0)?
        .with_nanosecond(0)?;
    let mut cursor = truncated + Duration::minutes(1);

    let max_minutes = 366 * 24 * 60;
    for _ in 0..max_minutes {
        let m = cursor.minute();
        let h = cursor.hour();
        let dom = cursor.day();
        let mon = cursor.month();
        let dow = cursor.weekday().num_days_from_sunday();

        if match_cron_field(mon_f, mon, 1, 12)
            && match_cron_field(dom_f, dom, 1, 31)
            && match_cron_field(dow_f, dow, 0, 6)
            && match_cron_field(hour_f, h, 0, 23)
            && match_cron_field(min_f, m, 0, 59)
        {
            return Some(cursor);
        }
        cursor += Duration::minutes(1);
    }
    None
}

//! What the conversation list shows from top to bottom, and where each line is.

use chrono::{DateTime, Local, NaiveDate};
use std::ops::Range;

/// Height of the line that names a day.
pub(super) const HEADING_HEIGHT: f32 = 36.0;
/// Space after the last line below a conversation, which keeps the next one apart.
pub(super) const BELOW_GAP: f32 = 8.0;
/// Extra space drawn above and below the visible part.
const MARGIN: f32 = 240.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Line {
    Heading(&'static str),
    /// Index of the conversation.
    Row(usize),
    /// A line that belongs to the conversation `row`.
    Below { row: usize, at: usize },
}

/// What decides how much room a conversation takes.
pub(super) struct RowSize {
    /// The day it is listed under, `None` for no heading.
    pub day: Option<&'static str>,
    pub height: f32,
    /// The number of lines below it.
    pub below: usize,
}

pub(super) struct Lines {
    lines: Vec<Line>,
    /// Where each line starts, and then where the last one ends.
    tops: Vec<f32>,
}

impl Lines {
    /// Each line below a conversation is `below_height` tall.
    pub fn new(rows: impl IntoIterator<Item = RowSize>, below_height: f32) -> Self {
        let mut list = Self { lines: Vec::new(), tops: vec![0.0] };
        let mut current = None;
        for (ix, RowSize { day, height, below }) in rows.into_iter().enumerate() {
            if day != current
                && let Some(day) = day
            {
                list.push(Line::Heading(day), HEADING_HEIGHT);
            }
            current = day;
            list.push(Line::Row(ix), height);
            for at in 0..below {
                let gap = if at + 1 == below { BELOW_GAP } else { 0.0 };
                list.push(Line::Below { row: ix, at }, below_height + gap);
            }
        }
        list
    }

    fn push(&mut self, line: Line, height: f32) {
        self.lines.push(line);
        self.tops.push(self.height() + height);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn height(&self) -> f32 {
        self.tops.last().copied().unwrap_or_default()
    }

    pub fn top(&self, ix: usize) -> f32 {
        self.tops[ix]
    }

    pub fn get(&self, range: Range<usize>) -> &[Line] {
        &self.lines[range]
    }

    /// The line at a distance from the top of the list.
    fn at(&self, y: f32) -> usize {
        self.tops.partition_point(|top| *top <= y).saturating_sub(1).min(self.lines.len().saturating_sub(1))
    }

    /// The lines to draw for a part of the list.
    pub fn visible(&self, scrolled: f32, height: f32) -> Range<usize> {
        if self.lines.is_empty() {
            return 0..0;
        }
        // The list may have become shorter since it was scrolled.
        let from = scrolled.min(self.height() - height).max(0.0);
        self.at(from - MARGIN)..self.at(from + height + MARGIN) + 1
    }

    /// The conversation at a distance from the top; a heading stands for the one below it.
    pub fn row_at(&self, y: f32) -> Option<usize> {
        self.lines.get(self.at(y)..)?.iter().find_map(|line| match line {
            Line::Row(ix) | Line::Below { row: ix, .. } => Some(*ix),
            Line::Heading(_) => None,
        })
    }
}

/// The day a conversation is listed under, in local time.
pub(super) fn day_of(last_message_at: &str, today: NaiveDate) -> &'static str {
    day_name(DateTime::parse_from_rfc3339(last_message_at).ok().map(|at| at.with_timezone(&Local).date_naive()), today)
}

fn day_name(day: Option<NaiveDate>, today: NaiveDate) -> &'static str {
    match day.map(|day| today.signed_duration_since(day).num_days()) {
        // The clock of another device may be ahead.
        Some(..=0) => "今天",
        Some(1) => "昨天",
        _ => "更早",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows<const N: usize>(rows: [(Option<&'static str>, usize); N]) -> [RowSize; N] {
        rows.map(|(day, below)| RowSize { day, height: 50.0, below })
    }

    #[test]
    fn each_day_is_named_once_below_what_needs_attention() {
        let lines = Lines::new(rows([(None, 0), (Some("今天"), 0), (Some("今天"), 0), (Some("更早"), 0)]), 30.0);
        let all = lines.get(0..lines.len());
        assert_eq!(
            all,
            [Line::Row(0), Line::Heading("今天"), Line::Row(1), Line::Row(2), Line::Heading("更早"), Line::Row(3)]
        );
        assert_eq!(lines.height(), 4.0 * 50.0 + 2.0 * HEADING_HEIGHT);
        assert_eq!(lines.row_at(0.0), Some(0));
        assert_eq!(lines.row_at(51.0), Some(1));
        assert_eq!(lines.row_at(10_000.0), Some(3));
    }

    #[test]
    fn lines_below_belong_to_their_conversation() {
        let lines = Lines::new(rows([(Some("今天"), 2), (Some("今天"), 0)]), 30.0);
        assert_eq!(
            lines.get(0..lines.len()),
            [Line::Heading("今天"), Line::Row(0), Line::Below { row: 0, at: 0 }, Line::Below { row: 0, at: 1 }, Line::Row(1)]
        );
        assert_eq!(lines.height(), HEADING_HEIGHT + 100.0 + 2.0 * 30.0 + BELOW_GAP);
        assert_eq!(lines.row_at(HEADING_HEIGHT + 51.0), Some(0));
        assert_eq!(lines.row_at(HEADING_HEIGHT + 50.0 + 2.0 * 30.0 + BELOW_GAP), Some(1));
    }

    #[test]
    fn a_row_with_found_text_moves_those_below_it() {
        let lines = Lines::new([70.0, 50.0].map(|height| RowSize { day: None, height, below: 0 }), 30.0);
        assert_eq!((lines.top(1), lines.height()), (70.0, 120.0));
    }

    #[test]
    fn only_lines_near_the_visible_part_are_drawn() {
        let lines = Lines::new(rows([(None, 0); 1000]), 30.0);
        let shown = lines.visible(20_000.0, 600.0);
        assert!(lines.top(shown.start) <= 20_000.0 && lines.top(shown.end) >= 20_600.0);
        assert!(shown.len() < 30);
        // Scrolled further than a list that became shorter.
        assert_eq!(lines.visible(90_000.0, 600.0).end, 1000);
        assert_eq!(Lines::new([], 30.0).visible(0.0, 600.0), 0..0);
    }

    #[test]
    fn days_follow_the_calendar() {
        let day = |d| NaiveDate::from_ymd_opt(2027, 1, d);
        let today = day(3).unwrap();
        assert_eq!(day_name(day(4), today), "今天");
        assert_eq!(day_name(day(3), today), "今天");
        assert_eq!(day_name(day(2), today), "昨天");
        assert_eq!(day_name(day(1), today), "更早");
        assert_eq!(day_name(None, today), "更早");
    }
}

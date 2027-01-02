use super::*;
use crate::highlight::{Token, highlight_file};
use crate::ui::lazy::RowList;
use crate::ui::messages::token_style;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

const LINE_HEIGHT: f32 = 19.8;
/// Width of a half-width character. Chinese takes at most two.
const CHARACTER: f32 = 7.2;
const LINE_PADDING: f32 = 14.0;
const GUTTER_GAP: f32 = 16.0;

pub(super) fn document_text(sections: &[Section]) -> String {
    let parts: Vec<String> = sections
        .iter()
        .map(|section| match &section.content {
            SectionContent::Text(text) => text.clone(),
            SectionContent::Rows(rows) => {
                rows.iter().map(|row| row.join("\t")).collect::<Vec<_>>().join("\n")
            }
        })
        .collect();
    parts.join("\n\n")
}

/// A text file split into coloured lines, which is too slow to do again for every frame.
pub(in crate::ui) struct SourceView {
    /// The request that loaded it, and its size.
    file: (u64, usize),
    lines: Vec<(SharedString, Vec<(Range<usize>, Token)>)>,
    /// Width of the longest line in half-width characters.
    longest: usize,
    no_wrap: Cell<bool>,
    list: RowList,
}

impl SourceView {
    fn new(file: (u64, usize), content: &str, lang: &str) -> Self {
        let lines = coloured_lines(content, lang);
        Self {
            file,
            longest: lines.iter().map(|(line, _)| width_of(line)).max().unwrap_or(0),
            no_wrap: Cell::new(false),
            list: RowList::new(lines.len(), LINE_HEIGHT),
            lines,
        }
    }

    /// Scrolls to a line, counted from 1.
    pub fn go_to(&self, line: usize) {
        self.list.go_to(line.saturating_sub(1));
    }
}

fn width_of(line: &str) -> usize {
    line.chars().map(|c| match c {
        '\t' => 4,
        c if c.is_ascii() => 1,
        _ => 2,
    }).sum()
}

fn coloured_lines(content: &str, lang: &str) -> Vec<(SharedString, Vec<(Range<usize>, Token)>)> {
    let mut colors = highlight_file(content, lang).into_iter().peekable();
    let mut start = 0;
    content
        .split_inclusive('\n')
        .map(|whole| {
            let line = whole.strip_suffix('\n').map_or(whole, |line| line.strip_suffix('\r').unwrap_or(line));
            let end = start + line.len();
            let mut parts = Vec::new();
            while let Some((range, token)) = colors.peek() {
                if range.start >= end {
                    break;
                }
                let part = range.start.max(start)..range.end.min(end);
                if !part.is_empty() {
                    parts.push((part.start - start..part.end - start, *token));
                }
                // A comment or string may go on in the next line.
                if range.end > end {
                    break;
                }
                colors.next();
            }
            start += whole.len();
            // An empty line still takes its height.
            (if line.is_empty() { " ".into() } else { line.to_owned().into() }, parts)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_source_preview(
    app: &TavcodeApp,
    request: u64,
    content: &str,
    lang: &str,
    truncated: bool,
    target_line: Option<u32>,
    end_line: Option<u32>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let hi_start = target_line.unwrap_or(0) as usize;
    let hi_end = end_line.unwrap_or(target_line.unwrap_or(0)) as usize;
    let file = (request, content.len());
    let view = {
        let mut kept = app.drawer_state.ql_source.borrow_mut();
        match &*kept {
            Some(view) if view.file == file => view.clone(),
            _ => {
                let view = Rc::new(SourceView::new(file, content, lang));
                if hi_start > 0 && hi_start <= view.lines.len() {
                    view.go_to(hi_start);
                }
                kept.insert(view).clone()
            }
        }
    };
    let no_wrap = app.drawer_state.ql_no_wrap;
    if view.no_wrap.replace(no_wrap) != no_wrap {
        view.list.state.remeasure();
    }
    let total_lines = view.lines.len();
    let matches = app.ql_find_matches();
    let active_match_line = (!matches.is_empty())
        .then(|| matches[app.drawer_state.ql_find_match_idx % matches.len()]);
    let match_set: HashSet<usize> = matches.into_iter().collect();
    let gutter = total_lines.max(1).to_string().len().max(2) as f32 * CHARACTER;
    let sel_range = app.drawer_state.ql_selected_lines.map(|(a, b)| (a.min(b), a.max(b)));
    let notice = if hi_start > total_lines && total_lines > 0 {
        Some(format!("預覽範圍內沒有第 {hi_start} 行"))
    } else {
        truncated.then(|| "只顯示前 512 KB".to_string())
    };
    let width = no_wrap.then(|| view.longest as f32 * CHARACTER + gutter + GUTTER_GAP + 2.0 * LINE_PADDING);
    // The last lines stay clear of what floats over them.
    let bottom = if sel_range.is_some() { 64.0 } else { 16.0 };

    let (lines, t_row) = (view.clone(), t.clone());
    let row = cx.processor(move |_, at: usize, _, cx| {
        let t = &t_row;
        let lineno = at + 1;
        let (text, colors) = &lines.lines[at];
        let line = StyledText::new(text.clone())
            .with_highlights(colors.iter().map(|(range, token)| (range.clone(), token_style(*token, t))).collect::<Vec<_>>());
        let is_target = hi_start > 0 && lineno >= hi_start && lineno <= hi_end;
        let is_active_match = active_match_line == Some(lineno);
        let is_match = match_set.contains(&lineno);
        let is_selected = sel_range.is_some_and(|(lo, hi)| lineno >= lo && lineno <= hi);

        let row_bg: Option<gpui::Hsla> = if is_active_match {
            Some(alpha(t.warning, 0.28))
        } else if is_selected || is_target {
            Some(alpha(t.accent, if t.dark { 0.20 } else { 0.11 }))
        } else if is_match {
            Some(alpha(t.warning, 0.14))
        } else {
            None
        };

        div()
            .id(("ql-src-line", lineno))
            .w_full()
            .relative()
            .px(px(LINE_PADDING))
            .font(font_mono())
            .text_size(px(12.0))
            .line_height(px(LINE_HEIGHT))
            .flex()
            .items_start()
            .gap(px(GUTTER_GAP))
            .map(|s| match row_bg {
                Some(bg) => s.bg(bg),
                None => s.hover(|s| s.bg(t.hover_overlay())),
            })
            .when(is_active_match || is_target, |s| {
                let color = if is_active_match { t.warning } else { t.accent };
                s.child(div().absolute().left_0().top_0().bottom_0().w(px(2.0)).bg(color))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let selected = &mut this.drawer_state.ql_selected_lines;
                    *selected = if ev.modifiers.shift {
                        Some((selected.map_or(lineno, |(from, _)| from), lineno))
                    } else if *selected == Some((lineno, lineno)) {
                        None
                    } else {
                        Some((lineno, lineno))
                    };
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(gutter))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_size(t.font(11.0))
                    .text_color(if is_selected || is_target || is_active_match {
                        gpui::Hsla::from(t.text)
                    } else {
                        alpha(t.text_muted, 0.55)
                    })
                    .child(SharedString::from(lineno.to_string())),
            )
            .child(
                div()
                    .map(|s| if no_wrap { s.flex_none().whitespace_nowrap() } else { s.flex_1().min_w_0() })
                    .text_color(t.text)
                    .child(line),
            )
            .into_any_element()
    });

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .children(notice.map(|text| {
            div().flex_none().px(px(LINE_PADDING)).pt(px(10.0)).text_size(t.font(12.0)).text_color(t.text_muted).child(text)
        }))
        .child(view.list.draw("ql-body-scroll", width, 10.0..bottom, row))
        .into_any_element()
}

#[test]
fn a_file_is_split_into_coloured_lines() {
    let lines = coloured_lines("let a = 1;\r\n\n/* one\ntwo */ b", "rs");
    let texts: Vec<&str> = lines.iter().map(|(text, _)| text.as_ref()).collect();
    assert_eq!(texts, ["let a = 1;", " ", "/* one", "two */ b"]);
    assert!(lines[0].1.contains(&(0..3, Token::Keyword)));
    assert!(lines[1].1.is_empty());
    assert_eq!(lines[2].1, [(0..6, Token::Comment)]);
    assert_eq!(lines[3].1, [(0..6, Token::Comment)]);
    assert_eq!(width_of("a\t中"), 7);
    // Beyond the size that a reply may have.
    let long = "let a = 1;\n".repeat(30_000);
    let lines = coloured_lines(&long, "rs");
    assert_eq!(lines.len(), 30_000);
    assert!(!lines[29_999].1.is_empty());
}

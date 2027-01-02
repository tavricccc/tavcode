use super::*;

/// Height of one line of source, which jumping to a line counts with.
pub(in crate::ui) const SOURCE_LINE_HEIGHT: f32 = 19.8;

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

#[allow(clippy::too_many_arguments)]
pub(super) fn render_source_preview(
    app: &TavcodeApp,
    content: &str,
    lang: &str,
    truncated: bool,
    target_line: Option<u32>,
    end_line: Option<u32>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let all_lines: Vec<&str> = content.lines().collect();
    let total_lines = all_lines.len();
    let hi_start = target_line.unwrap_or(0) as usize;
    let hi_end = end_line.unwrap_or(target_line.unwrap_or(0)) as usize;
    let matches = app.ql_find_matches();
    let active_match_line = (!matches.is_empty())
        .then(|| matches[app.drawer_state.ql_find_match_idx % matches.len()]);
    let match_set: HashSet<usize> = matches.into_iter().collect();

    const MAX_WINDOW: usize = 1500;
    let focus_line = active_match_line.unwrap_or(hi_start);
    let (win_start, win_end, windowed) = if total_lines > MAX_WINDOW {
        if focus_line > 0 {
            let s = focus_line.saturating_sub(400).max(1);
            let e = (s + MAX_WINDOW - 1).min(total_lines);
            (s, e, true)
        } else {
            (1, MAX_WINDOW, true)
        }
    } else {
        (1, total_lines, false)
    };
    let shown = if total_lines == 0 { &[][..] } else { &all_lines[win_start - 1..win_end] };
    let source = shown.join("\n");
    let mut colors = code_colors(&source, lang, t).into_iter().peekable();
    let mut line_start = 0;
    let lines: Vec<(usize, StyledText)> = shown
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let line_end = line_start + line.len();
            let mut parts = Vec::new();
            while let Some((range, style)) = colors.peek() {
                if range.start >= line_end {
                    break;
                }
                let part = range.start.max(line_start)..range.end.min(line_end);
                if !part.is_empty() {
                    parts.push((part.start - line_start..part.end - line_start, *style));
                }
                // A comment or string may go on in the next line.
                if range.end > line_end {
                    break;
                }
                colors.next();
            }
            line_start = line_end + 1;
            let text = if line.is_empty() { " ".to_owned() } else { (*line).to_owned() };
            (win_start + i, StyledText::new(text).with_highlights(parts))
        })
        .collect();
    let gutter = win_end.max(1).to_string().len().max(2) as f32 * 7.2;
    let out_of_range = hi_start > total_lines && total_lines > 0;
    let no_wrap = app.drawer_state.ql_no_wrap;
    let sel_range = app.drawer_state.ql_selected_lines.map(|(a, b)| (a.min(b), a.max(b)));

    crate::ui::bounce::bouncy("ql-body-scroll-bounce", crate::ui::bounce::Scrolled::Area(app.ql_scroll.clone()), div()
        .id("ql-body-scroll")
        .track_scroll(&app.ql_scroll)
        .flex_1()
        .min_h_0()
        .overflow_scroll()
        .pt(px(10.0))
        // The last lines stay clear of what floats over them.
        .pb(px(if sel_range.is_some() { 64.0 } else { 16.0 }))
        .font(font_mono())
        .text_size(px(12.0))
        .line_height(px(SOURCE_LINE_HEIGHT))
        .flex()
        .flex_col()
        .when(truncated || windowed || out_of_range, |el| {
            let msg = if out_of_range {
                format!("預覽範圍內沒有第 {hi_start} 行")
            } else if windowed {
                format!("顯示第 {win_start}–{win_end} / 共 {total_lines} 行")
            } else {
                "只顯示前 512 KB".to_string()
            };
            el.child(
                div()
                    .px(px(14.0))
                    .mb(px(8.0))
                    .text_size(t.font(12.0))
                    .text_color(t.text_muted)
                    .child(SharedString::from(msg)),
            )
        })
        .children(lines.into_iter().map(|(lineno, line)| {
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
                .map(|s| if no_wrap { full_width_of_content(s) } else { s.w_full() })
                .relative()
                .pl(px(14.0))
                .pr(px(14.0))
                .flex()
                .items_start()
                .gap(px(16.0))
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
                        if ev.modifiers.shift {
                            let anchor = this
                                .drawer_state
                                .ql_selected_lines
                                .map(|(a, _)| a)
                                .unwrap_or(lineno);
                            this.drawer_state.ql_selected_lines = Some((anchor, lineno));
                        } else if this.drawer_state.ql_selected_lines == Some((lineno, lineno)) {
                            this.drawer_state.ql_selected_lines = None;
                        } else {
                            this.drawer_state.ql_selected_lines = Some((lineno, lineno));
                        }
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
        })))
        .into_any_element()
}

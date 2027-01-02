use super::*;

pub(super) fn is_csv_or_tsv(name: &str) -> Option<char> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".csv") {
        Some(',')
    } else if lower.ends_with(".tsv") {
        Some('\t')
    } else {
        None
    }
}

/// Simple RFC-4180 CSV/TSV parser (up to 500 rows, 100 columns), matching `delimited` in web.
pub(super) fn parse_delimited(text: &str, sep: char) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.is_empty() {
            in_quotes = true;
        } else if c == sep {
            if row.len() < 100 {
                row.push(std::mem::take(&mut cell));
            } else {
                cell.clear();
            }
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            if row.len() < 100 {
                row.push(std::mem::take(&mut cell));
            }
            if !(row.len() == 1 && row[0].is_empty()) {
                rows.push(std::mem::take(&mut row));
                if rows.len() >= 500 {
                    break;
                }
            } else {
                row.clear();
            }
        } else {
            cell.push(c);
        }
    }
    if (!cell.is_empty() || !row.is_empty()) && rows.len() < 500 {
        if row.len() < 100 {
            row.push(cell);
        }
        rows.push(row);
    }
    rows
}

/// Column widths that fit the text, in half-width characters: Chinese counts double.
fn column_widths(rows: &[Vec<String>]) -> Vec<usize> {
    let mut widths = vec![0; rows.iter().map(Vec::len).max().unwrap_or(0)];
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            let line = |line: &str| line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
            *width = cell.lines().map(line).max().unwrap_or(0).max(*width);
        }
    }
    widths
}

/// Columns of numbers, which line up on the right. The first row is the heading.
fn number_columns(rows: &[Vec<String>], columns: usize) -> Vec<bool> {
    let number = |cell: &str| {
        let cell = cell.trim().trim_start_matches(['$', '-', '+']).trim_end_matches('%');
        cell.starts_with(|c: char| c.is_ascii_digit()) && cell.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
    };
    (0..columns)
        .map(|at| {
            let mut cells = rows.iter().skip(1).filter_map(|row| row.get(at)).filter(|cell| !cell.trim().is_empty()).peekable();
            cells.peek().is_some() && cells.all(|cell| number(cell))
        })
        .collect()
}

pub(super) fn render_table(rows: &[Vec<String>], t: &ThemeTokens) -> AnyElement {
    let widths: Vec<f32> =
        column_widths(rows).into_iter().map(|w| (w as f32 * 7.2 + 28.0).clamp(56.0, 300.0)).collect();
    let numbers = number_columns(rows, widths.len());
    let radius = t.control_radius();
    full_width_of_content(div())
        .flex()
        .flex_col()
        .items_start()
        .child(
            div()
                .flex()
                .flex_col()
                .rounded(px(radius))
                .border_1()
                .border_color(t.border)
                .overflow_hidden()
                .children(rows.iter().enumerate().map(|(at, row)| {
                    div()
                        .flex()
                        .flex_row()
                        .when(at == 0, |s| {
                            s.bg(t.muted).rounded_t(px(t.nested_radius(radius, 1.0))).font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(at > 0, |s| s.border_t_1().border_color(t.border).hover(|s| s.bg(t.hover_overlay())))
                        .children(widths.iter().enumerate().map(|(i, width)| {
                            div()
                                .w(px(*width))
                                .flex_none()
                                .px(px(12.0))
                                .py(px(7.0))
                                .when(numbers[i], |s| s.text_right())
                                .text_size(t.font(13.0))
                                .child(SharedString::from(row.get(i).cloned().unwrap_or_default()))
                        }))
                })),
        )
        .when(rows.len() >= MAX_ROWS || widths.len() >= MAX_COLUMNS, |el| {
            el.child(
                div()
                    .pt(px(8.0))
                    .text_size(t.font(12.0))
                    .text_color(t.text_muted)
                    .child(SharedString::from(format!("只顯示前 {MAX_ROWS} 列、{MAX_COLUMNS} 欄"))),
            )
        })
        .into_any_element()
}

#[test]
fn table_columns_fit_their_widest_cell() {
    let rows = vec![vec!["a".into(), "名稱".into()], vec!["abc".into()]];
    assert_eq!(column_widths(&rows), [3, 4]);
    let rows: Vec<Vec<String>> = [["項目", "金額", "編號"], ["a", "1,200.5", "A1"], ["b", "-3%", "2"]]
        .map(|row| row.map(String::from).to_vec())
        .to_vec();
    assert_eq!(number_columns(&rows, 3), [false, true, false]);
}

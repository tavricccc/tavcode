use super::*;
use crate::ui::lazy::RowList;
use std::rc::Rc;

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

struct Table {
    rows: Vec<Vec<String>>,
    widths: Vec<f32>,
    numbers: Vec<bool>,
}

impl Table {
    fn new(rows: Vec<Vec<String>>) -> Self {
        let widths: Vec<f32> =
            column_widths(&rows).into_iter().map(|w| (w as f32 * 7.2 + 28.0).clamp(56.0, 300.0)).collect();
        let numbers = number_columns(&rows, widths.len());
        Self { rows, widths, numbers }
    }

    /// With the border on both sides.
    fn width(&self) -> f32 {
        self.widths.iter().sum::<f32>() + 2.0
    }

    fn render_row(&self, at: usize, t: &ThemeTokens) -> gpui::Stateful<gpui::Div> {
        let radius = px(t.control_radius());
        div()
            .id(("table-row", at))
            .w(px(self.width()))
            .flex()
            .flex_row()
            .border_x_1()
            .border_t_1()
            .border_color(t.border)
            .map(|s| {
                if at == 0 {
                    s.bg(t.muted).rounded_t(radius).font_weight(FontWeight::SEMIBOLD)
                } else {
                    s.hover(|s| s.bg(t.hover_overlay()))
                }
            })
            .when(at + 1 == self.rows.len(), |s| s.border_b_1().rounded_b(radius))
            .children(self.widths.iter().enumerate().map(|(i, width)| {
                div()
                    .w(px(*width))
                    .flex_none()
                    .px(px(12.0))
                    .py(px(7.0))
                    .when(self.numbers[i], |s| s.text_right())
                    .text_size(t.font(13.0))
                    .child(SharedString::from(self.rows[at].get(i).cloned().unwrap_or_default()))
            }))
    }
}

#[derive(Debug, Clone, PartialEq)]
enum PageRow {
    Title(SharedString),
    Line(SharedString),
    /// A row of a table.
    Cells { table: usize, at: usize },
    /// The table has more than is shown.
    Cut,
}

/// A document or table split into what can be drawn by itself.
pub(in crate::ui) struct PageView {
    /// The request that loaded it, and its size.
    file: (u64, usize),
    /// Each with the space above it.
    rows: Vec<(PageRow, f32)>,
    tables: Vec<Table>,
    list: RowList,
}

impl PageView {
    fn new(file: (u64, usize), sections: impl IntoIterator<Item = Section>) -> Self {
        let mut rows: Vec<(PageRow, f32)> = Vec::new();
        let mut tables = Vec::new();
        for section in sections {
            let mut space = if rows.is_empty() { 0.0 } else { 18.0 };
            if !section.title.is_empty() {
                rows.push((PageRow::Title(section.title.into()), space));
                space = 6.0;
            }
            let start = rows.len();
            match section.content {
                SectionContent::Text(text) => rows.extend(text.lines().map(|line| (PageRow::Line(line.to_owned().into()), 0.0))),
                SectionContent::Rows(cells) => {
                    let table = Table::new(cells);
                    rows.extend((0..table.rows.len()).map(|at| (PageRow::Cells { table: tables.len(), at }, 0.0)));
                    if table.rows.len() >= MAX_ROWS || table.widths.len() >= MAX_COLUMNS {
                        rows.push((PageRow::Cut, 8.0));
                    }
                    tables.push(table);
                }
            }
            if let Some(first) = rows.get_mut(start) {
                first.1 = space;
            }
        }
        Self { file, list: RowList::new(rows.len(), 34.0), rows, tables }
    }
}

const PAGE_PADDING: f32 = 14.0;

/// Draws the page of `file`, which `sections` reads when it is not the one on screen.
pub(super) fn render_page<S: IntoIterator<Item = Section>>(
    app: &TavcodeApp,
    file: (u64, usize),
    sections: impl FnOnce() -> S,
    t: &ThemeTokens,
) -> AnyElement {
    let view = {
        let mut kept = app.drawer_state.ql_page.borrow_mut();
        match &*kept {
            Some(view) if view.file == file => view.clone(),
            _ => kept.insert(Rc::new(PageView::new(file, sections()))).clone(),
        }
    };
    // Text wraps to the page; only a table may be wider.
    let width = view.tables.iter().map(Table::width).reduce(f32::max).map(|width| width + 2.0 * PAGE_PADDING);
    let (page, t) = (view.clone(), t.clone());
    view.list.draw("ql-page-scroll", width, PAGE_PADDING..PAGE_PADDING, move |ix, _, _| {
        let (row, space) = &page.rows[ix];
        let content = match row {
            PageRow::Title(text) => div()
                .text_size(t.font(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text_muted)
                .child(text.clone())
                .into_any_element(),
            PageRow::Line(text) => {
                div().min_h(px(22.0)).text_size(t.font(14.0)).line_height(px(22.0)).child(text.clone()).into_any_element()
            }
            // Rows of different tables can have the same number.
            PageRow::Cells { table, at } => {
                div().id(("table", *table)).child(page.tables[*table].render_row(*at, &t)).into_any_element()
            }
            PageRow::Cut => div()
                .text_size(t.font(12.0))
                .text_color(t.text_muted)
                .child(SharedString::from(format!("只顯示前 {MAX_ROWS} 列、{MAX_COLUMNS} 欄")))
                .into_any_element(),
        };
        div().w_full().px(px(PAGE_PADDING)).pt(px(*space)).child(content).into_any_element()
    })
}

#[test]
fn a_page_is_split_into_its_lines_and_table_rows() {
    let page = PageView::new((1, 2), [
        Section { title: "一月".into(), content: SectionContent::Rows(vec![vec!["a".into()], vec!["b".into()]]) },
        Section { title: String::new(), content: SectionContent::Text("x\n\ny".into()) },
    ]);
    let cells = |at| PageRow::Cells { table: 0, at };
    let line = |text: &'static str| PageRow::Line(text.into());
    assert_eq!(
        page.rows,
        [(PageRow::Title("一月".into()), 0.0), (cells(0), 6.0), (cells(1), 0.0), (line("x"), 18.0), (line(""), 0.0), (line("y"), 0.0)]
    );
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

use super::*;
use crate::ui::timeline_virtual::{diff_row_keys, row_key_hash};

const LINE_HEIGHT: f32 = 18.4;

/// The changes of a file, split into lines.
pub(in crate::ui) struct DiffText {
    lines: Vec<SharedString>,
    /// Width of the longest line in pixels.
    width: f32,
}

impl DiffText {
    pub fn new(diff: &str) -> Self {
        let width = |line: &str| line.chars().map(|c| match c { '\t' => 4.0, c if c.is_ascii() => 1.0, _ => 2.0 }).sum::<f32>() * 7.2;
        let diff = if diff.is_empty() { "(無文字差異)" } else { diff };
        Self {
            width: diff.lines().map(width).fold(0.0, f32::max) + 20.0,
            lines: diff.lines().map(|line| if line.is_empty() { " ".into() } else { line.to_owned().into() }).collect(),
        }
    }
}

/// The list of changed files on screen.
pub(in crate::ui) struct DiffList {
    thread_id: String,
    keys: Vec<u64>,
    rows: RowList,
}

/// The list of a conversation. Files that come and go leave the others where they are.
fn list_of(app: &TavcodeApp, thread_id: &str, keys: Vec<u64>) -> RowList {
    let mut kept = app.drawer_state.diff_list.borrow_mut();
    match &mut *kept {
        Some(list) if list.thread_id == thread_id => {
            diff_row_keys(&list.keys, &keys).apply(&list.rows.state);
            list.keys = keys;
            list.rows.clone()
        }
        _ => {
            let rows = RowList::new(keys.len(), 41.0);
            kept.insert(DiffList { thread_id: thread_id.to_owned(), keys, rows }).rows.clone()
        }
    }
}

impl TavcodeApp {
    pub(crate) fn toggle_diff_file(&mut self, thread_id: String, path: String, cx: &mut Context<Self>) {
        let expanded = self
            .drawer_state
            .diff_expanded
            .entry(thread_id.clone())
            .or_default();
        let now_open = if expanded.contains(&path) {
            expanded.remove(&path);
            false
        } else {
            expanded.insert(path.clone());
            true
        };
        if now_open
            && !self
                .drawer_state
                .diff_contents
                .contains_key(&(thread_id.clone(), path.clone()))
        {
            self.drawer_state
                .diff_file_loading
                .insert((thread_id.clone(), path.clone()));
            self.load_diff_file(thread_id, path);
        }
        cx.notify();
    }
}

// ---------------------------------------------------------------------------
// Diff Surface (collapsible file rows + inline unified diff)
// ---------------------------------------------------------------------------

pub(super) fn render_diff_surface(
    app: &TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let tid = thread.id.clone();
    let files = app
        .drawer_state
        .diff_files
        .get(&tid)
        .cloned()
        .unwrap_or_default();
    let loading = app.drawer_state.diff_loading.contains(&tid);
    let total_added: i64 = files.iter().map(|f| f.added).sum();
    let total_removed: i64 = files.iter().map(|f| f.removed).sum();
    let expanded_set = app.drawer_state.diff_expanded.get(&tid);

    let tid_refresh = tid.clone();

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        // 36px subheader
        .child(
            div()
                .h(px(36.0))
                .flex_none()
                .px(px(12.0))
                .flex()
                .items_center()
                .justify_between()
                .text_size(t.font(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().font_weight(FontWeight::MEDIUM).text_color(t.text).child("變更"))
                        .child(
                            div()
                                .text_size(t.font(12.0))
                                .text_color(t.text_muted)
                                .child(SharedString::from(format!("{} 個檔案", files.len()))),
                        )
                        .when(total_added > 0 || total_removed > 0, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .text_size(t.font(11.0))
                                    .child(
                                        div()
                                            .text_color(t.success)
                                            .child(SharedString::from(format!(
                                                "+{}",
                                                format_compact_count(total_added)
                                            ))),
                                    )
                                    .child(
                                        div()
                                            .text_color(t.error)
                                            .child(SharedString::from(format!(
                                                "-{}",
                                                format_compact_count(total_removed)
                                            ))),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .id("diff-refresh")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            this.drawer_state.diff_expanded.remove(&tid_refresh);
                            this.drawer_state
                                .diff_contents
                                .retain(|(t_id, _), _| t_id != &tid_refresh);
                            this.refresh_drawer_data();
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path("icons/rotate-cw.svg")
                                .size(px(14.0))
                                .text_color(t.text_muted),
                        ),
                ),
        )
        // Diff file list
        .child(if files.is_empty() {
            div()
                .py(px(48.0))
                .flex()
                .justify_center()
                .text_size(t.font(13.0))
                .text_color(t.text_muted)
                .child(if loading { "讀取變更檔案中…" } else { "目前沒有 Git 變更" })
                .into_any_element()
        } else {
            let keys = files
                .iter()
                .map(|f| row_key_hash(0, &(&f.path, &f.status, f.added, f.removed, expanded_set.is_some_and(|open| open.contains(&f.path)))))
                .collect();
            let (rows, t) = (list_of(app, &tid, keys), t.clone());
            let row = cx.processor(move |app, at: usize, _, cx| render_file(app, &tid, &files[at], at, &t, cx));
            rows.draw("drawer-diff-scroll", None, 8.0..8.0, row)
        })
        .into_any_element()
}

/// A changed file, and its changes while it is open.
fn render_file(
    app: &TavcodeApp,
    thread_id: &str,
    file: &DiffFileSummary,
    at: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let key = (thread_id.to_owned(), file.path.clone());
    let is_open = app.drawer_state.diff_expanded.get(thread_id).is_some_and(|open| open.contains(&file.path));
    let (status_icon, status_color) = match file.status.as_str() {
        "deleted" => ("square-minus", t.error),
        "added" | "untracked" => ("square-plus", t.success),
        "renamed" => ("square-arrow-right", t.accent),
        _ => ("square-dot", t.accent),
    };
    let count = |text: String, color: gpui::Rgba| div().text_color(color).child(text);
    let (tid, path) = key.clone();
    let header = div()
        .id(("diff-file", at))
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(t.card_radius()))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .text_size(t.font(13.0))
        .hover(|s| s.bg(t.hover_overlay()))
        .active(|s| s.bg(t.press_overlay()))
        .on_tap(cx.listener(move |this, _, _, cx| this.toggle_diff_file(tid.clone(), path.clone(), cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(crate::ui::parts::chevron_icon(
                    SharedString::from(format!("diff-chevron-{}", file.path)),
                    is_open,
                    14.0,
                    rgba_alpha(t.text, 0.55),
                ))
                .child(icon(status_icon, 16.0, status_color))
                .child(div().flex_1().min_w_0().truncate().text_color(t.text).child(file.path.clone())),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(t.font(12.0))
                .child(count(format!("+{}", file.added), t.success))
                .child(count(format!("-{}", file.removed), t.error)),
        );
    let body = disclosure(app, format!("diff-{thread_id}-{}", file.path), is_open, cx, |_| {
        let content = match app.drawer_state.diff_contents.get(&key) {
            Some(diff) if !app.drawer_state.diff_file_loading.contains(&key) => {
                let (diff, t) = (diff.clone(), t.clone());
                div()
                    .flex_none()
                    .w(px(diff.width))
                    .min_w_full()
                    .child(lazy_rows(diff.lines.len(), LINE_HEIGHT, move |at, _, _| render_line(&diff.lines[at], &t)))
            }
            _ => div().w_full().p(px(16.0)).flex().justify_center().text_color(t.text_muted).child("載入差異中…"),
        };
        div()
            .id(SharedString::from(format!("diff-body-{}", file.path)))
            .mx(px(4.0))
            .mb(px(8.0))
            .mt(px(4.0))
            .py(px(6.0))
            .rounded(px(t.nested_radius(t.card_radius(), 4.0)))
            .bg(t.code_background)
            .overflow_x_scroll()
            .text_size(px(12.0))
            .flex()
            .child(content)
            .into_any_element()
    });
    div()
        .w_full()
        .px(px(8.0))
        .pb(px(4.0))
        .child(div().rounded(px(t.card_radius())).overflow_hidden().flex().flex_col().child(header).children(body))
        .into_any_element()
}

fn render_line(line: &SharedString, t: &ThemeTokens) -> AnyElement {
    let (background, color): (Option<gpui::Hsla>, gpui::Rgba) = if line.starts_with('+') && !line.starts_with("+++") {
        (Some(rgba(0x16A34A22).into()), t.text)
    } else if line.starts_with('-') && !line.starts_with("---") {
        (Some(rgba(0xDC262622).into()), t.text)
    } else if line.starts_with("@@") {
        (Some(rgba_alpha(t.accent, 0.10)), t.accent)
    } else {
        (None, t.code_foreground)
    };
    div()
        .size_full()
        .px(px(10.0))
        .font(font_mono())
        .text_size(px(12.0))
        .line_height(px(LINE_HEIGHT))
        .whitespace_nowrap()
        .when_some(background, |s, color| s.bg(color))
        .text_color(color)
        .child(line.clone())
        .into_any_element()
}

#[test]
fn a_diff_keeps_every_line() {
    let long = "+line\n".repeat(5000) + "\n-中文";
    let diff = DiffText::new(&long);
    assert_eq!(diff.lines.len(), 5002);
    assert_eq!((diff.lines[5000].as_ref(), diff.lines[5001].as_ref()), (" ", "-中文"));
    assert_eq!(diff.width, 5.0 * 7.2 + 20.0);
    assert_eq!(DiffText::new("").lines.len(), 1);
}

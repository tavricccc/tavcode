use super::*;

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
        .child(
            crate::ui::bounce::bouncy_area("drawer-diff-scroll-bounce", div()
                .id("drawer-diff-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(if loading && files.is_empty() {
                    div()
                        .py(px(40.0))
                        .flex()
                        .justify_center()
                        .text_size(t.font(13.0))
                        .text_color(t.text_muted)
                        .child("讀取變更檔案中…")
                        .into_any_element()
                } else if files.is_empty() {
                    div()
                        .py(px(40.0))
                        .flex()
                        .justify_center()
                        .text_size(t.font(13.0))
                        .text_color(t.text_muted)
                        .child("目前沒有 Git 變更")
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .children(files.into_iter().enumerate().map(|(i, f)| {
                            let is_open = expanded_set.is_some_and(|s| s.contains(&f.path));
                            let (status_icon, status_color) = match f.status.as_str() {
                                "deleted" => ("square-minus", t.error),
                                "added" | "untracked" => ("square-plus", t.success),
                                "renamed" => ("square-arrow-right", t.accent),
                                _ => ("square-dot", t.accent),
                            };
                            let tid_click = tid.clone();
                            let path_click = f.path.clone();
                            let diff_loading = app
                                .drawer_state
                                .diff_file_loading
                                .contains(&(tid.clone(), f.path.clone()));
                            let diff_text = app
                                .drawer_state
                                .diff_contents
                                .get(&(tid.clone(), f.path.clone()))
                                .cloned();

                            div()
                                .rounded(px(t.card_radius()))
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("diff-file-{i}")))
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
                                        .on_tap(cx.listener(move |this, _, _, cx| {
                                            this.toggle_diff_file(
                                                tid_click.clone(),
                                                path_click.clone(),
                                                cx,
                                            );
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(crate::ui::parts::chevron_icon(
                                                    SharedString::from(format!("diff-chevron-{i}")),
                                                    is_open,
                                                    14.0,
                                                    rgba_alpha(t.text, 0.55),
                                                ))
                                                .child(crate::ui::parts::icon(status_icon, 16.0, status_color))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_color(t.text)
                                                        .child(SharedString::from(f.path.clone())),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .text_size(t.font(12.0))
                                                .child(
                                                    div()
                                                        .text_color(t.success)
                                                        .child(SharedString::from(format!(
                                                            "+{}",
                                                            f.added
                                                        ))),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(t.error)
                                                        .child(SharedString::from(format!(
                                                            "-{}",
                                                            f.removed
                                                        ))),
                                                ),
                                        ),
                                )
                                .children(disclosure(app, format!("diff-{}-{}", thread.id, f.path), is_open, cx, |_| {
                                    let diff_body = div()
                                        .id(SharedString::from(format!("diff-body-{i}")))
                                        .mx(px(4.0))
                                        .mb(px(8.0))
                                        .mt(px(4.0))
                                        .py(px(6.0))
                                        .rounded(px(t.nested_radius(t.card_radius(), 4.0)))
                                        .bg(t.code_background)
                                        .overflow_x_scroll()
                                        .font(font_mono())
                                        .text_size(px(12.0))
                                        .line_height(px(18.4))
                                        .flex()
                                        .flex_col()
                                        .child(if diff_loading {
                                            div()
                                                .p(px(16.0))
                                                .flex()
                                                .justify_center()
                                                .text_color(t.text_muted)
                                                .child("載入差異中…")
                                                .into_any_element()
                                        } else {
                                            let txt = diff_text
                                                .filter(|s| !s.is_empty())
                                                .unwrap_or_else(|| "(無文字差異)".to_string());
                                            full_width_of_content(div())
                                                .flex()
                                                .flex_col()
                                                .children(txt.lines().take(500).map(|line| {
                                                    let (bg, color): (Option<gpui::Hsla>, gpui::Rgba) =
                                                        if line.starts_with('+')
                                                            && !line.starts_with("+++")
                                                        {
                                                            (
                                                                Some(rgba(0x16A34A22).into()),
                                                                t.text,
                                                            )
                                                        } else if line.starts_with('-')
                                                            && !line.starts_with("---")
                                                        {
                                                            (
                                                                Some(rgba(0xDC262622).into()),
                                                                t.text,
                                                            )
                                                        } else if line.starts_with("@@") {
                                                            (
                                                                Some(rgba_alpha(t.accent, 0.10)),
                                                                t.accent,
                                                            )
                                                        } else {
                                                            (None, t.code_foreground)
                                                        };
                                                    div()
                                                        .px(px(10.0))
                                                        .whitespace_nowrap()
                                                        .when_some(bg, |s, c| s.bg(c))
                                                        .text_color(color)
                                                        .child(SharedString::from(
                                                            if line.is_empty() {
                                                                " ".to_string()
                                                            } else {
                                                                line.to_string()
                                                            },
                                                        ))
                                                }))
                                                .into_any_element()
                                        });
                                    diff_body.into_any_element()
                                }))
                        }))
                        .into_any_element()
                })),
        )
        .into_any_element()
}

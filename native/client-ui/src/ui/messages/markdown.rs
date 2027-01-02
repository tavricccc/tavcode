use super::*;

// ---------------------------------------------------------------------------
// Markdown Block Renderer (reusable by timeline AND Quick Look Markdown preview)
// ---------------------------------------------------------------------------

/// Space above and below a block (`.chat-markdown`), in pixels.
pub(super) fn md_margins(block: &Block, in_item: bool) -> (f32, f32) {
    match block {
        Block::Tight(_) => (0.0, 0.0),
        Block::Heading(..) => (20.0, 8.0),
        Block::Paragraph(_) | Block::List { .. } if in_item => (4.0, 4.0),
        _ => (10.0, 10.0),
    }
}

pub(super) fn heading_size(level: u8, t: &ThemeTokens) -> f32 {
    let styles = &t.ui.tokens.typography.styles;
    match level {
        1 => styles.headline.size,
        2 => (styles.headline.size + styles.title.size) / 2.0,
        3 => styles.title.size,
        _ => styles.body_large.size,
    }
}

/// Space between two blocks. As in CSS, they share the larger of their margins.
pub(super) fn md_gap(above: &Block, below: &Block, in_item: bool) -> f32 {
    md_margins(above, in_item).1.max(md_margins(below, in_item).0)
}

/// Blocks below each other, with nothing above the first and below the last.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_md_blocks(
    app: &TavcodeApp,
    blocks: &[Block],
    uid: impl Fn(usize) -> String,
    event_id: Option<&str>,
    list_depth: usize,
    in_item: bool,
    dot: Option<TypingDot>,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> gpui::Div {
    div().w_full().min_w_0().flex().flex_col().children(blocks.iter().enumerate().map(|(i, block)| {
        let above = if i == 0 { 0.0 } else { md_gap(&blocks[i - 1], block, in_item) };
        let dot = dot.filter(|_| i + 1 == blocks.len());
        let event_id = event_id.map(str::to_owned);
        div().w_full().min_w_0().pt(px(above)).child(render_md_block(
            app, block, uid(i), event_id, list_depth, dot, selection, click_cb, t, cx,
        ))
    }))
}

/// One block without the space around it.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_md_block(
    app: &TavcodeApp,
    block: &Block,
    uid: String,
    event_id: Option<String>,
    list_depth: usize,
    dot: Option<TypingDot>,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    match block {
        Block::Tight(spans) => div()
            .min_w_0()
            .child(RichParagraph::from_spans(
                uid,
                spans,
                event_id,
                t,
                selection.clone(),
                click_cb.clone(),
                false,
            ).with_dot(dot))
            .into_any_element(),
        Block::Paragraph(spans) => div()
            .min_w_0()
            .child(RichParagraph::from_spans(
                uid,
                spans,
                event_id,
                t,
                selection.clone(),
                click_cb.clone(),
                false,
            ).with_dot(dot))
            .into_any_element(),
        Block::Heading(level, spans) => {
            let size = heading_size(*level, t);
            div()
                .min_w_0()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(size))
                .line_height(px((size * 1.3).round()))
                .text_color(t.text)
                .child(RichParagraph::from_spans(
                    uid,
                    spans,
                    event_id,
                    t,
                    selection.clone(),
                    click_cb.clone(),
                    true,
                ).with_dot(dot))
                .into_any_element()
        }
        Block::Code { lang, text } => {
            let copy_key = format!("code-{uid}");
            let copied = app.timeline_state.is_copied(&copy_key);
            let copy_code = text.clone();
            let display_lang = if lang.is_empty() {
                "text".to_string()
            } else {
                lang.clone()
            };
            div()
                .w_full()
                .smooth_bordered(t.card_radius(), t.code_background, t.border)
                .overflow_hidden()
                .flex()
                .flex_col()
                // Header: color-mix(in srgb, var(--code-background) 85%, var(--muted))
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .bg(mix_rgba(t.code_background, t.muted, 0.85))
                        .rounded_t(px(t.nested_radius(t.card_radius(), 1.0)))
                        .flex()
                        .items_center()
                        .justify_between()
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .text_color(t.text_muted)
                        .child(SharedString::from(display_lang))
                        .child(
                            div()
                                .id(SharedString::from(format!("copy-code-{uid}")))
                                .px(px(8.0))
                            .py(px(2.0))
                            .rounded_full()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .active(|s| s.bg(t.press_overlay()))
                                .on_tap(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_code.clone(),
                                    ));
                                    this.timeline_state.mark_copied(copy_key.clone());
                                    cx.notify();
                                }))
                                .child(if copied { "已複製" } else { "複製" }),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("code-scroll-{uid}")))
                        .w_full()
                        .overflow_x_scroll()
                        .px(px(12.0))
                        .py(px(12.0))
                        .font_family(FONT_MONO)
                        .text_size(px(CODE_FONT))
                        .line_height(px(CODE_LINE_HEIGHT))
                        .text_color(t.code_foreground)
                        .whitespace_nowrap()
                        .flex()
                        .flex_col()
                        .child(full_width_of_content(div()).child(RichParagraph::plain_selectable(
                            format!("code-txt-{uid}"),
                            selectable(text.clone()),
                            t,
                            selection.clone(),
                        ))),
                )
                .into_any_element()
        }
        Block::Quote(inner) => div()
            .w_full()
            .px(px(12.0))
            .py(px(4.0))
            .border_l(px(3.0))
            .border_color(mix_rgba(t.accent, t.border, 0.45))
            .rounded_tr(px(t.small_radius()))
            .rounded_br(px(t.small_radius()))
            .text_color(t.text_muted)
            .child(render_md_blocks(
                app, inner, |i| format!("{uid}-q{i}"), event_id.as_deref(), list_depth, false, dot, selection, click_cb, t, cx,
            ))
            .into_any_element(),
        Block::List { start, items } => {
            let bullet = match list_depth {
                0 => "•",
                1 => "◦",
                _ => "▪",
            };
            // The markers stand in the indent.
            let digits = start.map_or(1, |n| {
                let last = n.saturating_add(items.len().saturating_sub(1) as u64);
                last.checked_ilog10().unwrap_or(0) + 1
            });
            let indent = 20.0 + (digits - 1) as f32 * prose_size(t) * 0.65;
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(t.ui.tokens.spacing.xs))
                .children(items.iter().enumerate().map(|(i, item_blocks)| {
                    let marker = match start {
                        Some(n) => format!("{}.", n.saturating_add(i as u64)),
                        None => bullet.to_string(),
                    };
                    let dot = dot.filter(|_| i + 1 == items.len());
                    div()
                        .w_full()
                        .flex()
                        .items_start()
                        .child(
                            div()
                                .w(px(indent))
                                .pr(px(5.0))
                                .flex_none()
                                .flex()
                                .justify_end()
                                .whitespace_nowrap()
                                .text_color(t.text_muted)
                                .child(div().flex_none().child(SharedString::from(marker))),
                        )
                        .child(div().flex_1().min_w_0().child(render_md_blocks(
                            app, item_blocks, |bi| format!("{uid}-li{i}-{bi}"), event_id.as_deref(), list_depth + 1, true, dot,
                            selection, click_cb, t, cx,
                        )))
                }))
                .into_any_element()
        }
        Block::Table { head, rows } => {
            // Borderless outer table with 1.5px header underline and 1px row underlines (last row no border)
            let row_count = rows.len();
            div()
                .w_full()
                .text_size(px(t.ui.tokens.typography.styles.body.size))
                .line_height(px(20.0))
                .flex()
                .flex_col()
                .when(!head.is_empty(), |el| {
                    el.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .border_b(px(1.5))
                            .border_color(t.border)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .children(head.iter().enumerate().map(|(ci, cell)| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(12.0))
                                    .py(px(8.0))
                                    .child(RichParagraph::from_spans(
                                        format!("{uid}-th-{ci}"),
                                        cell,
                                        event_id.clone(),
                                        t,
                                        selection.clone(),
                                        click_cb.clone(),
                                        true,
                                    ))
                            })),
                    )
                })
                .children(rows.iter().enumerate().map(|(ri, row)| {
                    let is_last = ri + 1 == row_count;
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .when(!is_last, |s| s.border_b_1().border_color(t.border))
                        .children(row.iter().enumerate().map(|(ci, cell)| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(12.0))
                                .py(px(8.0))
                                .child(RichParagraph::from_spans(
                                    format!("{uid}-td-{ri}-{ci}"),
                                    cell,
                                    event_id.clone(),
                                    t,
                                    selection.clone(),
                                    click_cb.clone(),
                                    false,
                                ))
                        }))
                }))
                .into_any_element()
        }
        Block::Rule => rule(t).into_any_element(),
    }
}

/// Public helper for rendering a full Markdown document inside Quick Look preview.
pub(crate) fn render_markdown_document(
    app: &TavcodeApp,
    source: &str,
    uid_prefix: &str,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let blocks = parse_markdown(source);
    let selection = app.timeline_state.selection.clone();
    selection.borrow_mut().focus_handle = Some(app.focus_handle.clone());
    selection.borrow_mut().begin_scope_render(uid_prefix);
    let click_cb = make_rich_click_cb(cx);
    div()
        .w_full()
        .font_family(FONT_SANS)
        .text_size(px(prose_size(t)))
        .line_height(px(reply_line_height(t)))
        .text_color(t.text)
        .child(render_md_blocks(
            app, &blocks, |bi| format!("{uid_prefix}-{bi}"), None, 0, false, None, &selection, &click_cb, t, cx,
        ))
        .into_any_element()
}

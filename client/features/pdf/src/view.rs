//! Native PDF preview stage UI: centered scrolling page column on `p.layer1`, elevated white
//! page surfaces with subtle fade-in transitions, floating bottom-right page counter & zoom
//! controls, and clear error states for locked or broken files.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use opencode_ui::focus::FocusExt;
use opencode_ui::palette::{Elevate as _, Pal, kit};
use opencode_ui::style::{UI, UI_MED};
use opencode_ui::virtual_key::{format_u64, with_u64_key};
use opencode_ui::widgets::button as ui_button;
use rune::{Align, Anim, Curve, Easing, El, ScrollPos, SurfaceFit, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::ButtonVariant;
use rune_theme_opencode::icons as ic;

use crate::backend::PdfError;
use crate::layout::{
    BOTTOM_PAD, MAX_ZOOM, MIN_ZOOM, PAGE_GAP, PageSize, SCROLLBAR, TOP_PAD, display_size, gutter,
    zoom_fit, zoom_in, zoom_out,
};
use crate::{DocPhase, PdfEntry, PdfHost};

const PAGE_COUNTER: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0).features("'tnum' 1");
const NOTE: TextStyle = TextStyle::new(12.0, 440.0).lh(16.0);

/// Renders the inline PDF viewer stage inside the Files pane.
pub fn view<H: PdfHost + 'static>(
    app: &H,
    p: &Pal,
    sid: &str,
    path: &str,
    bytes: Option<&Arc<[u8]>>,
    size: usize,
) -> El {
    let body = if bytes.is_none() {
        error_stage(app, p, path, &PdfError::TooLarge, size)
    } else if let Some(entry) = app.pdfs().get(sid, path) {
        match &entry.phase {
            DocPhase::Loading => loading_stage(p),
            DocPhase::Failed(err) => error_stage(app, p, path, err, size),
            DocPhase::Ready(ready) => pages_stage(app, p, sid, path, entry, ready),
        }
    } else {
        loading_stage(p)
    };

    col()
        .key(["files-pdf-wrap-", sid, "-", path].concat())
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .w_full()
        .fill(p.layer1)
        .child(body)
}

fn loading_stage(p: &Pal) -> El {
    col()
        .key("files-pdf-loading")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .center()
        .child(opencode_ui::widgets::loader().size(18.0).build(&kit(p)))
}

fn pages_stage<H: PdfHost + 'static>(
    app: &H,
    p: &Pal,
    sid: &str,
    path: &str,
    entry: &PdfEntry,
    ready: &crate::ReadyDoc,
) -> El {
    let doc_id = entry.doc_id;
    let width = ready.pane_width;
    let zoom = ready.zoom;
    let total_pages = ready.pages.len();
    let current = ready.current_page.min(total_pages.saturating_sub(1)) + 1;
    let row_env = RowEnv::new(p, doc_id, width, zoom);

    let mut column = col()
        .key("pdf-column")
        .min_w(width.max(0.0))
        .pl(gutter(width))
        .pr(gutter(width) + SCROLLBAR)
        .pt(TOP_PAD)
        .pb(BOTTOM_PAD)
        .gap(PAGE_GAP)
        .items_center();

    if width > 0.0 && !ready.pages.is_empty() {
        column = column.children(ready.pages.iter().enumerate().map(|(i, &page)| {
            let shown = ready.shown_image(i);
            let failed = ready.failed_pages.contains(&i);
            let pending = ready.in_flight.contains_key(&i);
            page_row(p, row_env, i, page, shown, failed, pending)
        }));
    }

    let layout_sid = sid.to_owned();
    let layout_path = path.to_owned();
    let scroll_sid = sid.to_owned();
    let scroll_path = path.to_owned();
    let scale = app.pdf_view_scale();
    let scroller = col()
        .key(format!("pdf-scroll-{doc_id}"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll_xy()
        .on_layout_tx(move |h: &mut H, rect: [f32; 4], tx: &mut Tx| {
            let dev_scale = h.pdf_view_scale();
            if crate::measure(h, &layout_sid, &layout_path, rect[2], rect[3], dev_scale) {
                tx.instant();
            } else {
                tx.live_only();
            }
        })
        .on_scroll_offset(move |at: ScrollPos| {
            crate::note_scroll_pending(&scroll_sid, &scroll_path, at.offset[1], at.viewport[1], scale);
        })
        .child(column);

    let disabled = width <= 0.0 || ready.pages.is_empty();
    let mut cur_buf = [0u8; 20];
    let mut tot_buf = [0u8; 20];
    let counter = text(opencode_i18n::t!(
        "rune.pdf.pageCounter",
        current = format_u64(current as u64, &mut cur_buf),
        total = format_u64(total_pages as u64, &mut tot_buf)
    ))
    .key("pdf-page-counter")
    .font(PAGE_COUNTER)
    .color(p.muted)
    .px(8.0);

    let controls = row()
        .key("pdf-preview-controls")
        .role("group")
        .label(opencode_i18n::t!("ui.preview.controls").to_owned())
        .pin(None, None, Some(12.0), Some(12.0))
        .padding(4.0)
        .center_y()
        .radius(8.0)
        .fill(p.bg_base)
        .elevate(p.raised)
        .child(counter)
        .child(divider(p))
        .child(zoom_control::<H>(
            p,
            sid,
            path,
            "pdf-zoom-in",
            opencode_i18n::t!("ui.preview.zoomIn"),
            &ic::OUTLINE_MAGNIFIER_PLUS,
            disabled || zoom >= MAX_ZOOM,
            zoom_in,
        ))
        .child(divider(p))
        .child(zoom_control::<H>(
            p,
            sid,
            path,
            "pdf-zoom-out",
            opencode_i18n::t!("ui.preview.zoomOut"),
            &ic::OUTLINE_MAGNIFIER_MINUS,
            disabled || zoom <= MIN_ZOOM,
            zoom_out,
        ))
        .child(divider(p))
        .child(zoom_control::<H>(
            p,
            sid,
            path,
            "pdf-zoom-fit",
            opencode_i18n::t!("ui.preview.fit"),
            &ic::OUTLINE_EXPAND,
            disabled,
            |_| zoom_fit(),
        ));

    el().key("pdf-stage")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(p.layer1)
        .child(scroller)
        .child(controls)
}

#[derive(Clone, Copy)]
struct RowEnv {
    width: f32,
    zoom: f32,
    stamp: u64,
}

impl RowEnv {
    fn new(p: &Pal, doc_id: u64, width: f32, zoom: f32) -> Self {
        let mut h = DefaultHasher::new();
        (p.theme, p.generation, p.dark, p.forced, p.readable).hash(&mut h);
        (opencode_ui::themes::raised_contrast(), opencode_ui::style::settled_software()).hash(&mut h);
        (opencode_i18n::locale().id(), doc_id, width.to_bits(), zoom.to_bits()).hash(&mut h);
        Self { width, zoom, stamp: h.finish() }
    }
}

fn page_row(
    p: &Pal,
    env: RowEnv,
    index: usize,
    page: PageSize,
    image: Option<&rune::Image>,
    failed: bool,
    pending: bool,
) -> El {
    let [w, h] = display_size(env.width, env.zoom, page);
    let image_ready = image.is_some_and(|img| img.is_ready() && img.error().is_none());
    let image_id = image.map(rune::Image::id);
    let memo_key = (
        env.stamp,
        index,
        w.to_bits(),
        h.to_bits(),
        image_id,
        image_ready,
        failed,
        pending && !image_ready,
    );
    with_u64_key("pdf-row-", index as u64, |k| {
        rune::memo(k, memo_key, || {
            let mut num_buf = [0u8; 20];
            let label = opencode_i18n::t!(
                "rune.pdf.page",
                number = format_u64((index + 1) as u64, &mut num_buf)
            );
            let mut inner = el().w_full().h_full().clip_rounded(8.0);
            if let Some(img) = image.filter(|img| img.is_ready() && img.error().is_none()) {
                inner = inner.child(
                    el().w_full()
                        .h_full()
                        .pixels_fit(img.pixels(), SurfaceFit::Fill)
                        .opacity(1.0)
                        .opacity_motion(Anim::new(Curve::tween(0.16, Easing::EASE_OUT))),
                );
            } else if failed {
                inner = inner.child(
                    row()
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .padding(16.0)
                        .center()
                        .child(
                            text(opencode_i18n::t!("rune.pdf.pageFailed"))
                                .font(NOTE)
                                .color(p.muted)
                                .role("status")
                                .fill(p.bg_base)
                                .radius(6.0)
                                .px(12.0)
                                .py(6.0)
                                .elevate(p.raised),
                        ),
                );
            } else if pending {
                inner = inner.child(
                    el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .center()
                        .child(opencode_ui::widgets::loader().size(16.0).build(&kit(p))),
                );
            }

            with_u64_key("pdf-page-", index as u64, |pk| el().key(pk))
                .role("img")
                .label(label)
                .size(w, h)
                .radius(8.0)
                .fill(rune::Color::WHITE)
                .elevate(p.raised)
                .child(inner)
        })
    })
}

#[allow(clippy::too_many_arguments)]
fn zoom_control<H: PdfHost + 'static>(
    p: &Pal,
    sid: &str,
    path: &str,
    key: &'static str,
    label: &str,
    glyph: &'static rune::Icon,
    disabled: bool,
    transform: fn(f32) -> f32,
) -> El {
    let target = if opencode_ui::style::touch_controls() { 44.0 } else { 28.0 };
    let b = row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .help(label.to_owned())
        .help_above()
        .size(target, target)
        .radius(6.0)
        .center()
        .child(icon(glyph, 16.0).color(p.icon_muted));
    if disabled {
        return b.layer_opacity(0.5).disabled(true).hit().cursor(rune::Cursor::NotAllowed);
    }
    let sid = sid.to_owned();
    let path = path.to_owned();
    b.hover(p.hover).press(p.pressed).on_press(move |h: &mut H, tx: &mut Tx| {
        tx.instant();
        crate::set_zoom(h, &sid, &path, transform);
    })
}

fn divider(p: &Pal) -> El {
    el().w(0.5).h(20.0).mx(4.0).fill(p.border)
}

fn error_stage<H: PdfHost + 'static>(
    app: &H,
    p: &Pal,
    path: &str,
    err: &PdfError,
    size: usize,
) -> El {
    let (title, detail) = match err {
        PdfError::PasswordProtected => (
            opencode_i18n::t!("rune.pdf.locked").to_owned(),
            opencode_i18n::t!("rune.pdf.lockedDetail").to_owned(),
        ),
        PdfError::Empty => (
            opencode_i18n::t!("rune.pdf.corrupt").to_owned(),
            opencode_i18n::t!("rune.pdf.empty").to_owned(),
        ),
        PdfError::Corrupt(msg) => (
            opencode_i18n::t!("rune.pdf.corrupt").to_owned(),
            if msg.is_empty() {
                opencode_i18n::t!("plugin.file.view.binary", size = opencode_i18n::bytes(size as u64))
            } else {
                msg.clone()
            },
        ),
        PdfError::TooLarge | PdfError::Unsupported => {
            let kind = opencode_i18n::t!("model.details.input.pdf");
            (
                opencode_i18n::t!("ui.fileMedia.state.unavailable", kind = kind),
                opencode_i18n::t!("plugin.file.view.binary", size = opencode_i18n::bytes(size as u64)),
            )
        }
    };

    let outside = opencode_kit::path::is_absolute(path);
    let mut actions = Vec::new();
    if !outside
        && app.can_open_in()
        && let Some(app_label) = app.open_in_current_label()
    {
        let at = path.to_owned();
        let label = opencode_i18n::t!("plugin.file.open.ariaLabel", app = app_label);
        actions.push(
            ui_button(label, ButtonVariant::Neutral)
                .build(&kit(p))
                .key("files-pdf-open-in-btn")
                .focus_default(p)
                .on_press(move |h: &mut H, tx: &mut Tx| {
                    tx.instant();
                    h.open_in_launch_current(&at);
                }),
        );
    }
    let can_reveal = if outside { app.can_reveal_outside() } else { app.can_open_in() };
    if can_reveal {
        let at = path.to_owned();
        let label = opencode_i18n::t!("plugin.file.view.reveal", app = app.open_in_finder_label());
        let variant = if actions.is_empty() { ButtonVariant::Neutral } else { ButtonVariant::Ghost };
        actions.push(
            ui_button(label, variant)
                .build(&kit(p))
                .key("files-pdf-reveal-btn")
                .focus_default(p)
                .on_press(move |h: &mut H, tx: &mut Tx| {
                    tx.instant();
                    if opencode_kit::path::is_absolute(&at) {
                        h.open_in_reveal_outside(&at);
                    } else {
                        h.open_in_reveal(&at);
                    }
                }),
        );
    }

    let mut card = col()
        .key("files-pdf-error")
        .max_w(360.0)
        .gap(8.0)
        .items_center()
        .child(icon(&ic::OUTLINE_HEXAGONAL_WARNING, 20.0).color(p.icon_muted))
        .child(text(title).font(UI_MED).color(p.text).align(Align::Center).wrap())
        .child(text(detail).font(UI).color(p.muted).align(Align::Center).wrap());
    if !actions.is_empty() {
        let mut bar = row().mt(8.0).gap(8.0).center_y();
        for btn in actions {
            bar = bar.child(btn);
        }
        card = card.child(bar);
    }

    el().key("files-pdf-error-stage")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .padding(24.0)
        .center()
        .child(card)
}

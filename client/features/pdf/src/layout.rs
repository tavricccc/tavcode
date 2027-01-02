//! Pure PDF page layout, fit-to-width scaling, zoom stepping, visible-window selection,
//! current-page tracking, and quantized render pixel sizing.

/// Minimum zoom multiplier relative to fit-to-width (`1.0`).
pub const MIN_ZOOM: f32 = 0.25;
/// Maximum zoom multiplier relative to fit-to-width (`1.0`).
pub const MAX_ZOOM: f32 = 4.0;
/// Multiplicative step per zoom-in / zoom-out action (matches `opencode-feature-office`).
pub const ZOOM_STEP: f32 = 1.25;

/// Vertical gap between consecutive pages in the scrolling column (points).
pub const PAGE_GAP: f32 = 16.0;
/// Top padding above the first page (points).
pub const TOP_PAD: f32 = 12.0;
/// Bottom padding below the last page, clearing the floating controls bar (points).
pub const BOTTOM_PAD: f32 = 72.0;
/// Scrollbar gutter reserved at the inline end of the column (points).
pub const SCROLLBAR: f32 = 8.0;

/// Maximum rendered pixel edge sent to `windows::Data::Pdf`.
pub const MAX_RENDER_DIM: u32 = 4096;
/// Maximum rendered pixel count per page (`4096 * 4096`).
pub const MAX_RENDER_PIXELS: u64 = 16_777_216;
/// Minimum rendered pixel edge so tiny zoom levels stay legible.
pub const MIN_RENDER_DIM: u32 = 64;
/// Quantization step for rendered pixel width to avoid thrashing cache on sub-pixel resizes.
const RENDER_QUANT_PX: u32 = 32;

/// Intrinsic size of one PDF page in PDF points (`width`, `height`), guaranteed `>= 1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

impl PageSize {
    pub fn new(width: f32, height: f32) -> Self {
        let w = if width.is_finite() { width.max(1.0) } else { 612.0 };
        let h = if height.is_finite() { height.max(1.0) } else { 792.0 };
        Self { width: w, height: h }
    }
}

/// Inline gutter on each side of the page column: 12 pt in narrow panes, 20 pt in wide panes.
pub fn gutter(pane_width: f32) -> f32 {
    if pane_width <= 600.0 { 12.0 } else { 20.0 }
}

/// Clamps a zoom factor to `[MIN_ZOOM, MAX_ZOOM]`, replacing non-finite values with `1.0`.
pub fn clamp_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() { zoom.clamp(MIN_ZOOM, MAX_ZOOM) } else { 1.0 }
}

/// One step closer in.
pub fn zoom_in(zoom: f32) -> f32 {
    clamp_zoom(zoom * ZOOM_STEP)
}

/// One step further out.
pub fn zoom_out(zoom: f32) -> f32 {
    clamp_zoom(zoom / ZOOM_STEP)
}

/// Resets zoom to fit-to-width (`1.0`).
pub fn zoom_fit() -> f32 {
    1.0
}

/// Scale from PDF points to CSS points so a page fits between the gutters at `zoom = 1.0`.
pub fn fit_scale(pane_width: f32, zoom: f32, page_width: f32) -> f32 {
    let available = (pane_width - SCROLLBAR - gutter(pane_width) * 2.0).max(0.0);
    (available / page_width.max(1.0)) * clamp_zoom(zoom)
}

/// CSS display dimensions `[width, height]` of `page` inside a pane of `pane_width` at `zoom`.
pub fn display_size(pane_width: f32, zoom: f32, page: PageSize) -> [f32; 2] {
    let scale = fit_scale(pane_width, zoom, page.width);
    [page.width * scale, page.height * scale]
}

/// Half-open page range `(from, to)` intersecting the viewport plus one viewport of preload
/// margin above and below (matching `opencode-feature-office::pages::visible_window`).
pub fn visible_window(
    pages: &[PageSize],
    pane_width: f32,
    zoom: f32,
    offset_y: f32,
    viewport_h: f32,
) -> Option<(usize, usize)> {
    if pane_width <= 0.0 || pages.is_empty() {
        return None;
    }
    let viewport = if viewport_h > 0.0 { viewport_h } else { 900.0 };
    let top = offset_y - viewport;
    let bottom = offset_y + viewport * 2.0;
    let mut y = TOP_PAD;
    let mut from = usize::MAX;
    let mut to = 0usize;
    for (i, &page) in pages.iter().enumerate() {
        let h = display_size(pane_width, zoom, page)[1];
        if y + h >= top && y <= bottom {
            from = from.min(i);
            to = i + 1;
        }
        y += h + PAGE_GAP;
    }
    (from < to).then_some((from, to))
}

/// Zero-based index of the page occupying the largest portion of the current viewport
/// (breaking ties toward the earlier page). Returns `0` when `pages` is empty.
pub fn current_page(
    pages: &[PageSize],
    pane_width: f32,
    zoom: f32,
    offset_y: f32,
    viewport_h: f32,
) -> usize {
    if pane_width <= 0.0 || pages.is_empty() {
        return 0;
    }
    let viewport = if viewport_h > 0.0 { viewport_h } else { 900.0 };
    let view_top = offset_y.max(0.0);
    let view_bottom = view_top + viewport;
    let mut y = TOP_PAD;
    let mut best_page = 0usize;
    let mut best_overlap = -1.0_f32;
    for (i, &page) in pages.iter().enumerate() {
        let h = display_size(pane_width, zoom, page)[1];
        let page_bottom = y + h;
        let overlap = page_bottom.min(view_bottom) - y.max(view_top);
        if overlap > best_overlap {
            best_overlap = overlap;
            best_page = i;
        }
        if y > view_bottom && best_overlap > 0.0 {
            break;
        }
        y = page_bottom + PAGE_GAP;
    }
    best_page
}

/// Target device-pixel dimensions `[width_px, height_px]` for rendering a page currently displayed
/// at `css_size` under `device_scale`. Width is quantized to 32 px buckets and clamped to
/// [`MAX_RENDER_DIM`] and [`MAX_RENDER_PIXELS`] while preserving aspect ratio.
pub fn render_target_px(css_size: [f32; 2], device_scale: f32) -> [u32; 2] {
    let css_w = if css_size[0].is_finite() { css_size[0].max(1.0) } else { 612.0 };
    let css_h = if css_size[1].is_finite() { css_size[1].max(1.0) } else { 792.0 };
    let scale = if device_scale.is_finite() { device_scale.clamp(1.0, 4.0) } else { 1.0 };

    let raw_w = (css_w * scale).round().max(MIN_RENDER_DIM as f32) as u32;
    let q_w = raw_w.div_ceil(RENDER_QUANT_PX) * RENDER_QUANT_PX;
    let aspect = f64::from(css_h) / f64::from(css_w);
    let mut w = f64::from(q_w);
    let mut h = (w * aspect).round().max(1.0);

    let max_dim = f64::from(MAX_RENDER_DIM);
    if w > max_dim || h > max_dim {
        let down = (max_dim / w).min(max_dim / h);
        w *= down;
        h *= down;
    }
    let pixels = w * h;
    if pixels > MAX_RENDER_PIXELS as f64 {
        let down = (MAX_RENDER_PIXELS as f64 / pixels).sqrt();
        w *= down;
        h *= down;
    }

    [
        (w.round() as u32).clamp(1, MAX_RENDER_DIM),
        (h.round() as u32).clamp(1, MAX_RENDER_DIM),
    ]
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn letter_pages(n: usize) -> Vec<PageSize> {
        vec![PageSize::new(612.0, 792.0); n]
    }

    #[test]
    fn fit_scale_uses_gutter_and_zoom() {
        // Wide pane (800): gutter = 20 each side, scrollbar = 8 -> available = 752
        let s1 = fit_scale(800.0, 1.0, 752.0);
        assert!((s1 - 1.0).abs() < 1e-5);
        let s2 = fit_scale(800.0, 2.0, 752.0);
        assert!((s2 - 2.0).abs() < 1e-5);

        // Narrow pane (500): gutter = 12 each side, scrollbar = 8 -> available = 468
        let sn = fit_scale(500.0, 1.0, 468.0);
        assert!((sn - 1.0).abs() < 1e-5);
    }

    #[test]
    fn zoom_steps_clamp_to_bounds() {
        assert_eq!(zoom_in(MAX_ZOOM), MAX_ZOOM);
        assert_eq!(zoom_out(MIN_ZOOM), MIN_ZOOM);
        assert_eq!(zoom_fit(), 1.0);
        assert_eq!(clamp_zoom(f32::NAN), 1.0);
        assert!((zoom_in(1.0) - ZOOM_STEP).abs() < 1e-6);
        assert!((zoom_out(ZOOM_STEP) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn visible_window_selects_only_nearby_pages() {
        let pages = letter_pages(30);
        // Each page at width=648 (available=600) is ~600x776.5
        let at_top = visible_window(&pages, 648.0, 1.0, 0.0, 800.0).expect("window at top");
        assert_eq!(at_top.0, 0);
        assert!(at_top.1 <= 4, "expected only top pages, got {at_top:?}");

        let page_stride = display_size(648.0, 1.0, pages[0])[1] + PAGE_GAP;
        let offset_p15 = TOP_PAD + page_stride * 15.0;
        let mid = visible_window(&pages, 648.0, 1.0, offset_p15, 800.0).expect("window at mid");
        assert!(mid.0 >= 13 && mid.0 <= 14, "expected preload just above 15, got {mid:?}");
        assert!(mid.1 >= 17 && mid.1 <= 19, "expected preload below 15, got {mid:?}");
    }

    #[test]
    fn visible_window_handles_empty_and_zero_width() {
        let pages = letter_pages(3);
        assert_eq!(visible_window(&[], 800.0, 1.0, 0.0, 800.0), None);
        assert_eq!(visible_window(&pages, 0.0, 1.0, 0.0, 800.0), None);
    }

    #[test]
    fn current_page_tracks_most_visible_page_while_scrolling() {
        let pages = letter_pages(10);
        let stride = display_size(648.0, 1.0, pages[0])[1] + PAGE_GAP;
        assert_eq!(current_page(&pages, 648.0, 1.0, 0.0, 800.0), 0);
        assert_eq!(current_page(&pages, 648.0, 1.0, TOP_PAD + stride * 4.0, 800.0), 4);
        assert_eq!(current_page(&pages, 648.0, 1.0, TOP_PAD + stride * 9.0, 800.0), 9);
        assert_eq!(current_page(&[], 648.0, 1.0, 0.0, 800.0), 0);
    }

    #[test]
    fn render_target_px_respects_scale_and_caps_huge_pages() {
        let [w1, h1] = render_target_px([600.0, 800.0], 1.0);
        let [w2, h2] = render_target_px([600.0, 800.0], 2.0);
        assert!(w2 > w1 && h2 > h1);
        assert_eq!(w1 % RENDER_QUANT_PX, 0);

        let [huge_w, huge_h] = render_target_px([8000.0, 12000.0], 2.0);
        assert!(huge_w <= MAX_RENDER_DIM);
        assert!(huge_h <= MAX_RENDER_DIM);
        assert!(u64::from(huge_w) * u64::from(huge_h) <= MAX_RENDER_PIXELS);
        assert!(huge_h > huge_w);
    }
}

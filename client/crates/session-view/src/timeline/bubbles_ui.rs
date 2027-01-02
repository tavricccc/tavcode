//! Visual shell, geometry, and compact widgets for chat bubble mode in `session-view`.
//!
//! Uses Rune's own design tokens (`Pal::layer1`, `style::bubble_max`, `10 pt` radii, `12 × 8 pt`
//! bubble padding) mirroring the right-aligned user bubble in [`super::parts_ui`].

use rune::{El, col, el, row, text};

use crate::palette::Pal;
use crate::style::UI;

/// Bubble lane width fraction of the reading column (matches `parts_ui::wrap_bubble_row`).
pub(crate) const BUBBLE_WIDTH_FRAC: f32 = 0.82;
/// Horizontal padding inside an assistant bubble (points, each side).
pub(crate) const BUBBLE_PAD_X: f32 = 12.0;
/// Vertical padding inside an assistant bubble (points, each side).
pub(crate) const BUBBLE_PAD_Y: f32 = 8.0;
/// Corner radius of an assistant bubble (points, matches user bubble).
pub(crate) const BUBBLE_RADIUS: f32 = 10.0;

/// Outer maximum width of an assistant bubble for reading column width `col_w`.
#[inline]
pub(crate) fn assistant_bubble_max_w(col_w: f32) -> f32 {
    (col_w * BUBBLE_WIDTH_FRAC).min(crate::style::bubble_max())
}

/// Inner prose/Markdown layout width inside an assistant bubble for reading column width `col_w`.
#[inline]
pub(crate) fn assistant_bubble_inner_w(col_w: f32) -> f32 {
    (assistant_bubble_max_w(col_w) - BUBBLE_PAD_X * 2.0).max(1.0)
}

/// Wraps rendered assistant Markdown or failure text in a left-aligned bubble matching Rune's
/// surface palette and user-bubble geometry.
#[inline(never)]
pub(crate) fn wrap_assistant_bubble(p: &Pal, body: El, pt: f32) -> El {
    let face = col()
        .key("bubble")
        .px(BUBBLE_PAD_X)
        .pt(BUBBLE_PAD_Y)
        .pb(BUBBLE_PAD_Y)
        .corners([BUBBLE_RADIUS; 4])
        .fill(p.layer1)
        .child(body);
    // Horizontal row gives `face` a definite width limit before height measurement, matching
    // `parts_ui::wrap_bubble_row` so wide code blocks/tables never underestimate bubble height.
    let bubble = row()
        .w_full()
        .justify_start()
        .child(face.max_w_frac(1.0).shrink());
    let lane = col()
        .w_frac(BUBBLE_WIDTH_FRAC)
        .max_w(crate::style::bubble_max())
        .self_start()
        .items_start()
        .child(bubble);
    col().w_full().pt(pt).child(lane)
}

/// Calm whole-turn failure bubble shown in place of raw error diagnostics in bubble mode.
#[inline(never)]
pub(crate) fn reply_failed_bubble(p: &Pal, pt: f32) -> El {
    let label = text(opencode_i18n::t!("rune.timeline.bubbles.replyFailed"))
        .key("reply-failed")
        .font(UI)
        .color(p.muted)
        .wrap()
        .selectable(true);
    wrap_assistant_bubble(p, label, pt)
}

/// Compact left-aligned typing-dots pill shown while a bubble-mode turn is actively running
/// (matching GPUI's `VirtualRow::WaitingDot` behavior using Rune's surface and muted tokens).
#[inline(never)]
pub(crate) fn typing_bubble(p: &Pal, status_label: &'static str) -> El {
    let dot = |key: &'static str, alpha: f32| {
        el().key(key)
            .size(5.0, 5.0)
            .radius(2.5)
            .fill(p.muted.alpha(alpha))
    };
    let pill = row()
        .key("bubble-typing")
        .h(28.0)
        .px(12.0)
        .gap(5.0)
        .center_y()
        .corners([BUBBLE_RADIUS; 4])
        .fill(p.layer1)
        .role("status")
        .child(dot("dot-0", 0.45))
        .child(dot("dot-1", 0.7))
        .child(dot("dot-2", 0.95));
    if status_label.is_empty() {
        pill
    } else {
        pill.label_static(status_label)
    }
}

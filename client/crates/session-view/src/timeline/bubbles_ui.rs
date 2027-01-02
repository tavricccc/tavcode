//! Visual shell, geometry, motion, and compact widgets for chat bubble mode in `session-view`.
//!
//! Uses Rune's own design tokens (`Pal::layer1`, `style::bubble_max`, `10 pt` radii, `12 × 8 pt`
//! bubble padding) mirroring the right-aligned user bubble in [`super::parts_ui`], and drives the
//! typing-bubble dots with Rune's clock-free [`LoopSpec::sequence`] (zero cost while unmounted,
//! static under reduced motion).

use opencode_ui::virtual_key::with_u64_key;
use rune::{Beat, El, LoopSpec, Sequence, Spring, SpringPair, Transition, col, el, icon, row, text};

use super::bubbles::SubagentSummary;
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

/// Small upward rise (points) when a freshly finished reply bubble enters live.
const BUBBLE_ENTER_RISE: f32 = 6.0;
/// Short critically damped entrance duration (seconds) for a freshly finished reply bubble.
const BUBBLE_ENTER_SECS: f32 = 0.22;

/// Soft staggered rise/fade loop for each dot in the bubble-mode typing indicator.
const TYPING_DOT_BEATS: &[Beat] = &[
    Beat::new(0.0).translate(0.0, 0.0).opacity(0.36),
    Beat::new(0.24).translate(0.0, -3.0).opacity(0.96),
    Beat::new(0.52).translate(0.0, 0.0).opacity(0.36),
    Beat::new(1.15).translate(0.0, 0.0).opacity(0.36),
];
const TYPING_DOT_STAGGER: f64 = 0.16;
const TYPING_DOT_STILL: [f32; 3] = [0.42, 0.68, 0.92];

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
///
/// Only applies the short fade + small rise entrance when `animate_enter` is `true` (a newly
/// arrived live reply bubble on the active session; never on history load, scroll-back remount,
/// conversation switch, mode toggle, or reduced motion).
#[inline(never)]
pub(crate) fn wrap_assistant_bubble(p: &Pal, body: El, pt: f32, animate_enter: bool) -> El {
    let mut face = col()
        .key("bubble")
        .px(BUBBLE_PAD_X)
        .pt(BUBBLE_PAD_Y)
        .pb(BUBBLE_PAD_Y)
        .corners([BUBBLE_RADIUS; 4])
        .fill(p.layer1)
        .child(body);
    face = if animate_enter {
        face.transition(
            Transition::asymmetric(
                Transition::offset(0.0, BUBBLE_ENTER_RISE).combined(Transition::opacity()),
                Transition::none(),
            )
            .springs(SpringPair::new(
                Spring::new(BUBBLE_ENTER_SECS, 0.0),
                Spring::NONE,
            )),
        )
    } else {
        face.transition(Transition::none())
    };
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
pub(crate) fn reply_failed_bubble(p: &Pal, pt: f32, animate_enter: bool) -> El {
    let label = text(opencode_i18n::t!("rune.timeline.bubbles.replyFailed"))
        .key("reply-failed")
        .font(UI)
        .color(p.muted)
        .wrap()
        .selectable(true);
    wrap_assistant_bubble(p, label, pt, animate_enter)
}

fn typing_dot(p: &Pal, idx: usize, animate: bool) -> El {
    let dot = el()
        .size(5.0, 5.0)
        .radius(2.5)
        .fill(p.muted)
        .a11y_hidden();
    let dot = if animate {
        let mut spec = LoopSpec::sequence(
            Sequence::new(TYPING_DOT_BEATS)
                .repeating()
                .fps(rune::AnimRate::DEFAULT_ICON_FPS),
        );
        spec.delay = idx as f64 * TYPING_DOT_STAGGER;
        dot.looping(spec)
    } else {
        dot.opacity(TYPING_DOT_STILL[idx.min(2)])
    };
    // Static keyed wrapper keeps the looping leaf unkeyed for Rune's `loop_step` fast path.
    with_u64_key("dot-", idx as u64, |k| el().key(k))
        .size(5.0, 5.0)
        .child(dot)
}

/// Compact left-aligned typing-dots pill shown while a bubble-mode turn is actively running.
///
/// Optionally displays active subagent status (`<title>`, `N 個子代理`, or `等待核准 · <title>`)
/// with at most one plain icon per provider, keeping a fixed `28 pt` height so appearing or
/// clearing subagent status never shifts scroll position.
#[inline(never)]
pub(crate) fn typing_bubble(
    p: &Pal,
    status_label: &'static str,
    subagents: Option<&SubagentSummary>,
    animate: bool,
) -> El {
    let dots = row()
        .key("dots")
        .gap(5.0)
        .center_y()
        .child(typing_dot(p, 0, animate))
        .child(typing_dot(p, 1, animate))
        .child(typing_dot(p, 2, animate));
    let mut pill = row()
        .key("bubble-typing")
        .h(28.0)
        .max_w_full()
        .px(12.0)
        .gap(8.0)
        .center_y()
        .corners([BUBBLE_RADIUS; 4])
        .fill(p.layer1)
        .role("status");
    if let Some(sub) = subagents {
        let ink = if sub.needs_approval {
            p.warning
        } else {
            p.muted
        };
        let icon_ink = if sub.needs_approval {
            p.warning
        } else {
            p.icon_muted
        };
        if !sub.icons.is_empty() {
            let mut icons_row = row().key("subagent-icons").gap(4.0).center_y();
            for (idx, ic) in sub.icons.iter().enumerate() {
                icons_row = icons_row.child(
                    with_u64_key("prov-", idx as u64, |k| icon(ic, 14.0).key(k))
                        .color(icon_ink)
                        .a11y_hidden(),
                );
            }
            pill = pill.child(icons_row);
        }
        let label = sub.label.format();
        pill = pill
            .label(label.clone())
            .child(
                text(label)
                    .key("subagent-label")
                    .font(UI)
                    .color(ink)
                    .truncate_fade()
                    .shrink()
                    .min_w(0.0),
            );
    } else if !status_label.is_empty() {
        pill = pill.label_static(status_label);
    }
    pill.child(dots)
}

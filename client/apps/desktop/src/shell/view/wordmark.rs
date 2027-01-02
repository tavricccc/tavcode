//! Static new-session wordmark shared with `connect_screen`.

use opencode_ui::palette::Pal;
use rune::{El, el, row};

const WORDMARK_COUNTER_BIT: u8 = 0x80;

const fn wordmark_entry(x: u8, y: u8, w: u8, h: u8, counter: bool) -> [u8; 4] {
    assert!(h < WORDMARK_COUNTER_BIT);
    [x, y, w, if counter { h | WORDMARK_COUNTER_BIT } else { h }]
}

/// Shared 40-rect `234×42` OpenCode wordmark in `[x, y, w, h | counter_bit]` layout (`160 B`).
pub(crate) static WORDMARK_RECTS: [[u8; 4]; 40] = [
    wordmark_entry(0, 6, 24, 6, false), wordmark_entry(0, 12, 6, 24, false), wordmark_entry(18, 12, 6, 24, false), wordmark_entry(6, 30, 12, 6, false), wordmark_entry(6, 18, 12, 12, true),
    wordmark_entry(30, 6, 24, 6, false), wordmark_entry(30, 12, 6, 30, false), wordmark_entry(48, 12, 6, 24, false), wordmark_entry(36, 30, 12, 6, false), wordmark_entry(36, 18, 12, 12, true),
    wordmark_entry(60, 6, 24, 6, false), wordmark_entry(60, 12, 6, 24, false), wordmark_entry(78, 12, 6, 12, false), wordmark_entry(66, 18, 12, 6, false), wordmark_entry(66, 30, 18, 6, false), wordmark_entry(66, 24, 18, 6, true),
    wordmark_entry(90, 6, 18, 6, false), wordmark_entry(90, 12, 6, 24, false), wordmark_entry(108, 12, 6, 24, false), wordmark_entry(96, 18, 12, 18, true),
    wordmark_entry(120, 6, 24, 6, false), wordmark_entry(120, 12, 6, 18, false), wordmark_entry(120, 30, 24, 6, false), wordmark_entry(126, 18, 18, 12, true),
    wordmark_entry(150, 6, 24, 6, false), wordmark_entry(150, 12, 6, 24, false), wordmark_entry(168, 12, 6, 24, false), wordmark_entry(156, 30, 12, 6, false), wordmark_entry(156, 18, 12, 12, true),
    wordmark_entry(180, 6, 18, 6, false), wordmark_entry(198, 0, 6, 36, false), wordmark_entry(180, 12, 6, 24, false), wordmark_entry(186, 30, 12, 6, false), wordmark_entry(186, 18, 12, 12, true),
    wordmark_entry(210, 6, 24, 6, false), wordmark_entry(210, 12, 6, 24, false), wordmark_entry(228, 12, 6, 12, false), wordmark_entry(216, 18, 12, 6, false), wordmark_entry(216, 30, 18, 6, false), wordmark_entry(216, 24, 18, 6, true),
];

/// Unpacks one [`WORDMARK_RECTS`] entry into `(x, y, w, h, counter)` in `234×42` units.
#[inline]
pub(crate) fn wordmark_rect([x, y, w, h]: [u8; 4]) -> (f32, f32, f32, f32, bool) {
    (f32::from(x), f32::from(y), f32::from(w), f32::from(h & !WORDMARK_COUNTER_BIT), (h & WORDMARK_COUNTER_BIT) != 0)
}

/// The flat new-session wordmark.
pub(crate) fn wordmark(p: &Pal, width: f32, top: Option<f32>) -> El {
    let width = f64::from(if width > 0.0 { width } else { 1280.0 });
    let span = 0.8 * (width - 48.0).min(720.0);
    let content = (width - 48.0).min(880.0);
    let bx = 24.0 + (width - 48.0 - content) / 2.0 + (content - span) / 2.0;
    let by = f64::from(top.unwrap_or(0.0));
    let bw = span;
    let bh = span * 42.0 / 234.0;
    let pitch = (bw / 78.0).round().max(3.0);
    let sx = (bx + (bw - pitch * 78.0) / 2.0).round();
    let sy = (by + (bh - pitch * 14.0) / 2.0).round();
    let k = (pitch / 3.0) as f32;
    let at = [(sx - bx) as f32, (sy - by) as f32];
    let (stem, weak) = letter_colors(p);
    let (stem, weak) = (stem.alpha(stem.a * 0.16), weak.alpha(weak.a * 0.16));
    let still = logo_at(k, stem, weak).key("wordmark").absolute(at[0], at[1]);
    let boxed = el().key("wordmark-box").w(bw as f32).h(bh as f32).instant_changes().child(still);
    row().key("wordmark-row").w_full().justify_center().child(boxed)
}

fn logo_at(k: f32, stem: rune::Color, weak: rune::Color) -> El {
    let mut logo = el().size(78.0 * 3.0 * k, 14.0 * 3.0 * k).dir(rune::Direction::Ltr);
    for &packed in &WORDMARK_RECTS {
        let (x, y, w, h, counter) = wordmark_rect(packed);
        logo = logo.child(
            el().absolute(x * k, y * k).size(w * k, h * k).fill(if counter { weak } else { stem }),
        );
    }
    logo
}

fn letter_colors(p: &Pal) -> (rune::Color, rune::Color) {
    let hex = |h: &str| rune::color::hex(h).unwrap_or(rune::Color::BLACK);
    match (p.theme, p.dark) {
        (0, true) => (hex("#7e7e7e"), hex("#343434")),
        (0, false) => (hex("#8f8f8f"), hex("#8f8f8f").alpha(0.3)),
        (_, _) => (p.standard.icon, p.standard.icon.alpha(0.3)),
    }
}

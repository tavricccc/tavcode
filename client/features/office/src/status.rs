//! Native status view shown in `ui.officePages` / `ui.officeSheet` while the bundled
//! `opencode-office-engine` sidecar verifies, starts, or reports a fault.

use opencode_ui::palette::{Pal, kit};
use rune::{El, TextStyle, col, row, text};

use super::engine::EngineStatus;

const TITLE: TextStyle = TextStyle::new(13.0, 500.0).lh(20.0);
const SUBTITLE: TextStyle = TextStyle::new(12.0, 400.0).lh(18.0);
const BUTTON: TextStyle = TextStyle::new(12.0, 500.0).lh(18.0);

mod status_ops {
    use std::marker::PhantomData;

    use rune::{El, Tx};

    use crate::OfficeHost;

    pub(super) struct Wire<H>(PhantomData<fn(&mut H)>);

    pub(super) const fn wire<H: OfficeHost + 'static>() -> Wire<H> {
        Wire(PhantomData)
    }

    pub(super) trait StatusOps: 'static {
        fn wire_retry(&self, el: El) -> El;
    }

    const _: Option<&dyn StatusOps> = None;

    impl<H: OfficeHost + 'static> StatusOps for Wire<H> {
        fn wire_retry(&self, el: El) -> El {
            el.on_press(|_: &mut H, tx: &mut Tx| {
                tx.instant();
                crate::registry::retry_engine();
            })
        }
    }
}

#[inline(never)]
fn view_inner(p: &Pal, status: &EngineStatus, ops: &dyn status_ops::StatusOps) -> El {
    let mut body = col()
        .key("office-engine-status")
        .role("status")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(24.0)
        .gap(12.0)
        .center()
        .fill(p.layer1);

    match status {
        EngineStatus::Idle | EngineStatus::Starting => {
            body = body
                .child(opencode_ui::widgets::loader().size(16.0).build(&kit(p)))
                .child(text(opencode_i18n::t!("rune.office.engine.starting")).font(TITLE).color(p.text));
        }
        EngineStatus::Verifying => {
            body = body
                .child(opencode_ui::widgets::loader().size(16.0).build(&kit(p)))
                .child(text(opencode_i18n::t!("rune.office.engine.verifying")).font(TITLE).color(p.text))
                .child(text(opencode_i18n::t!("rune.office.engine.verifyingDetail")).font(SUBTITLE).color(p.muted));
        }
        EngineStatus::Failed(fault) => {
            body = body
                .child(text(opencode_i18n::t!("rune.office.engine.unavailable")).font(TITLE).color(p.text))
                .child(text(fault.to_string()).font(SUBTITLE).color(p.muted).wrap().wrap_anywhere().max_w(460.0));
            if fault.retryable() {
                let retry_label = opencode_i18n::t!("rune.office.engine.retry").to_owned();
                let retry_btn = ops
                    .wire_retry(
                        row()
                            .key("office-engine-retry")
                            .role("button")
                            .label(retry_label.clone())
                            .px(12.0)
                            .py(6.0)
                            .radius(6.0)
                            .fill(p.bg_base)
                            .border(1.0, p.border)
                            .hover(p.hover)
                            .press(p.pressed),
                    )
                    .child(text(retry_label).font(BUTTON).color(p.text));
                body = body.child(row().key("office-engine-actions").gap(8.0).center_y().child(retry_btn));
            }
        }
        EngineStatus::Ready => {
            body = body
                .child(opencode_ui::widgets::loader().size(16.0).build(&kit(p)))
                .child(text(opencode_i18n::t!("rune.office.engine.opening")).font(TITLE).color(p.muted));
        }
    }

    body
}

/// Renders the bundled office engine status (verifying, starting, opening, or fault + retry).
#[inline]
pub fn view<H: crate::OfficeHost + 'static>(p: &Pal, status: &EngineStatus) -> El {
    view_inner(p, status, &status_ops::wire::<H>())
}

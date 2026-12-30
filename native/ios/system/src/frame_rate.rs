//! Lets the screen refresh faster than 60 times a second.
//!
//! GPUI draws from a display link it keeps private and never gives a preferred rate, which iOS
//! runs at 60 Hz even on a 120 Hz screen. The link is passed to `renderFrame:` on every tick, so
//! this wraps that method and sets the rate there. `Info.plist` also has to allow it with
//! `CADisableMinimumFrameDurationOnPhone`.

use std::{
    cell::Cell,
    sync::OnceLock,
    time::{Duration, Instant},
};

use objc2::{
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};
use objc2_quartz_core::{CADisplayLink, CAFrameRateRange};

use crate::{Error, Result, presentation::main_thread};

/// How long the fast rate lasts after the last frame that drew something.
const HOLD: Duration = Duration::from_millis(600);

type RenderFrame = unsafe extern "C-unwind" fn(&AnyObject, Sel, &CADisplayLink);

static ORIGINAL: OnceLock<RenderFrame> = OnceLock::new();

thread_local! {
    static LAST_DRAWN: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Call once, after the app has launched.
pub fn install() -> Result<()> {
    main_thread()?;
    if ORIGINAL.get().is_some() {
        return Ok(());
    }
    let method = AnyClass::get(c"GPUIIosSceneDelegate")
        .and_then(|class| class.instance_method(sel!(renderFrame:)))
        .ok_or(Error::Unavailable("GPUI's display link"))?;
    // SAFETY: GPUI declares the method as `fn(&self, &CADisplayLink)`, which is `RenderFrame`.
    let original = unsafe { std::mem::transmute::<Imp, RenderFrame>(method.implementation()) };
    let _ = ORIGINAL.set(original);
    // SAFETY: the replacement has the same signature and calls the original.
    unsafe {
        method.set_implementation(std::mem::transmute::<RenderFrame, Imp>(render_frame));
    }
    Ok(())
}

/// Something was drawn, so keep the screen fast for a moment.
pub fn boost() {
    LAST_DRAWN.set(Some(Instant::now()));
}

unsafe extern "C-unwind" fn render_frame(this: &AnyObject, selector: Sel, link: &CADisplayLink) {
    if let Some(original) = ORIGINAL.get() {
        // SAFETY: these are the arguments UIKit passed for this very method.
        unsafe { original(this, selector, link) };
    }
    let moving = LAST_DRAWN.get().is_some_and(|at| at.elapsed() < HOLD);
    // The ranges Apple recommends. The system lowers them on a 60 Hz screen, when the battery is
    // saved, and when the phone is hot.
    let range = if moving {
        CAFrameRateRange::new(80., 120., 120.)
    } else {
        CAFrameRateRange::new(30., 60., 60.)
    };
    if link.preferredFrameRateRange() != range {
        link.setPreferredFrameRateRange(range);
    }
}

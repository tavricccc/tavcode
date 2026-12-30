//! How much of the window the software keyboard covers.

use std::time::Duration;

use futures_channel::mpsc::{UnboundedReceiver, unbounded};
use objc2::msg_send;
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSNotification, NSNumber, NSValue};
use objc2_ui_kit::{
    NSValueUIGeometryExtensions, UIKeyboardAnimationDurationUserInfoKey,
    UIKeyboardFrameEndUserInfoKey, UIKeyboardWillChangeFrameNotification,
    UIKeyboardWillHideNotification,
};

use crate::{
    Observation, Result,
    presentation::{key_window, main_thread},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyboardChange {
    /// Points covered at the bottom of the window, including the home
    /// indicator area. Zero when hidden, floating, or on another window.
    pub height: f32,
    /// How long the keyboard takes to get there.
    pub duration: Duration,
}

/// Changes arrive on a stream because the keyboard can move while the app is
/// in the middle of handling another event.
pub fn observe() -> Result<(Observation, UnboundedReceiver<KeyboardChange>)> {
    main_thread()?;
    let (sender, receiver) = unbounded();
    let mut observation = Observation::default();
    let on_change = {
        let sender = sender.clone();
        move |notification: &NSNotification| {
            let height = frame(notification).and_then(covered_height).unwrap_or(0.);
            let _ = sender.unbounded_send(KeyboardChange {
                height,
                duration: duration(notification),
            });
        }
    };
    unsafe {
        observation.add(UIKeyboardWillChangeFrameNotification, on_change);
        observation.add(UIKeyboardWillHideNotification, move |notification| {
            let _ = sender.unbounded_send(KeyboardChange {
                height: 0.,
                duration: duration(notification),
            });
        });
    }
    Ok((observation, receiver))
}

/// Hides the keyboard, whichever input owns it.
pub fn dismiss() -> Result<()> {
    key_window(main_thread()?)?.endEditing(true);
    Ok(())
}

fn frame(notification: &NSNotification) -> Option<CGRect> {
    let value = notification
        .userInfo()?
        .objectForKey(unsafe { UIKeyboardFrameEndUserInfoKey })?;
    Some(unsafe { value.downcast_ref::<NSValue>()?.CGRectValue() })
}

fn duration(notification: &NSNotification) -> Duration {
    notification
        .userInfo()
        .and_then(|info| info.objectForKey(unsafe { UIKeyboardAnimationDurationUserInfoKey }))
        .and_then(|value| value.downcast_ref::<NSNumber>().map(NSNumber::as_f64))
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .unwrap_or_default()
}

/// The keyboard frame is in screen coordinates, while the window can be a
/// Split View or Stage Manager tile.
fn covered_height(frame: CGRect) -> Option<f32> {
    let window = key_window(main_thread().ok()?).ok()?;
    let bounds = window.bounds();
    let screen = window.screen().coordinateSpace();
    let frame: CGRect =
        unsafe { msg_send![&*window, convertRect: frame, fromCoordinateSpace: &*screen] };
    let overlaps = frame.origin.x < bounds.size.width && frame.origin.x + frame.size.width > 0.;
    let docked = frame.origin.y + frame.size.height >= bounds.size.height - 1.;
    (overlaps && docked).then(|| (bounds.size.height - frame.origin.y).max(0.) as f32)
}

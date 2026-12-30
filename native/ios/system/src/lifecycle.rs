//! App lifecycle events.
//!
//! iOS often kills a suspended app without telling it, so save state on
//! [`LifecycleEvent::Background`]. `Terminating` arrives only when a running
//! app is closed.

use objc2_ui_kit::{
    UIApplicationDidBecomeActiveNotification, UIApplicationDidEnterBackgroundNotification,
    UIApplicationWillEnterForegroundNotification, UIApplicationWillResignActiveNotification,
    UIApplicationWillTerminateNotification,
};

use crate::Observation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleEvent {
    /// About to be visible again.
    Foreground,
    Active,
    /// Still visible but interrupted, for example by a call or the app switcher.
    Inactive,
    Background,
    Terminating,
}

/// Calls back synchronously, so saving finishes before the system moves on.
pub fn observe(callback: impl Fn(LifecycleEvent) + Clone + 'static) -> Observation {
    let mut observation = Observation::default();
    let names = unsafe {
        [
            (
                UIApplicationWillEnterForegroundNotification,
                LifecycleEvent::Foreground,
            ),
            (
                UIApplicationDidBecomeActiveNotification,
                LifecycleEvent::Active,
            ),
            (
                UIApplicationWillResignActiveNotification,
                LifecycleEvent::Inactive,
            ),
            (
                UIApplicationDidEnterBackgroundNotification,
                LifecycleEvent::Background,
            ),
            (
                UIApplicationWillTerminateNotification,
                LifecycleEvent::Terminating,
            ),
        ]
    };
    for (name, event) in names {
        let callback = callback.clone();
        observation.add(name, move |_| callback(event));
    }
    observation
}

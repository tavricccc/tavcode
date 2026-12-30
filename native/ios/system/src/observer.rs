use std::ptr::NonNull;

use block2::RcBlock;
use objc2::{
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSNotificationName};

/// Keeps system callbacks registered; dropping it unregisters them.
#[must_use = "dropping an observation stops it"]
#[derive(Default)]
pub struct Observation {
    tokens: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl Observation {
    pub(crate) fn add(
        &mut self,
        name: &NSNotificationName,
        callback: impl Fn(&NSNotification) + 'static,
    ) {
        let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
            callback(unsafe { notification.as_ref() })
        });
        self.tokens.push(unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(name),
                None,
                None,
                &block,
            )
        });
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        for token in self.tokens.drain(..) {
            unsafe { NSNotificationCenter::defaultCenter().removeObserver((*token).as_ref()) };
        }
    }
}

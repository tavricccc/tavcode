//! Finding the visible screen and tying presented controllers to futures.

use std::cell::RefCell;

use futures_channel::oneshot;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_ui_kit::{
    UIApplication, UIPopoverArrowDirection, UIView, UIViewController, UIWindow, UIWindowScene,
};

use crate::{Error, Result};

pub(crate) fn main_thread() -> Result<MainThreadMarker> {
    MainThreadMarker::new().ok_or(Error::NotMainThread)
}

pub(crate) fn key_window(mtm: MainThreadMarker) -> Result<Retained<UIWindow>> {
    UIApplication::sharedApplication(mtm)
        .connectedScenes()
        .iter()
        .filter_map(|scene| scene.downcast::<UIWindowScene>().ok())
        .find_map(|scene| scene.keyWindow().or_else(|| scene.windows().firstObject()))
        .ok_or(Error::NoWindow)
}

pub(crate) fn root_view(mtm: MainThreadMarker) -> Result<Retained<UIView>> {
    key_window(mtm)?
        .rootViewController()
        .and_then(|controller| controller.view())
        .ok_or(Error::NoWindow)
}

pub(crate) fn top_controller(mtm: MainThreadMarker) -> Result<Retained<UIViewController>> {
    let mut controller = key_window(mtm)?
        .rootViewController()
        .ok_or(Error::NoWindow)?;
    while let Some(presented) = controller.presentedViewController() {
        if presented.isBeingDismissed() {
            break;
        }
        controller = presented;
    }
    Ok(controller)
}

/// A single answer delivered from a delegate that UIKit may call repeatedly.
pub(crate) struct Reply<T>(RefCell<Option<oneshot::Sender<T>>>);

impl<T> Reply<T> {
    pub(crate) fn new() -> (Self, oneshot::Receiver<T>) {
        let (sender, receiver) = oneshot::channel();
        (Self(RefCell::new(Some(sender))), receiver)
    }

    pub(crate) fn send(&self, value: T) {
        if let Some(sender) = self.0.borrow_mut().take() {
            // The receiver is gone when the caller abandoned the request.
            let _ = sender.send(value);
        }
    }
}

/// A controller on screen for as long as its future lives.
pub(crate) struct Presented {
    controller: Retained<UIViewController>,
}

impl Presented {
    /// `anchor` is where an iPad popover points, in window coordinates.
    pub(crate) fn new(
        controller: Retained<UIViewController>,
        anchor: Option<CGRect>,
        mtm: MainThreadMarker,
    ) -> Result<Self> {
        let presenter = top_controller(mtm)?;
        let view = presenter.view().ok_or(Error::NoWindow)?;
        if let Some(popover) = controller.popoverPresentationController() {
            // An unanchored popover raises an exception on iPad.
            let bounds = view.bounds();
            popover.setSourceView(Some(&view));
            match anchor {
                Some(anchor) => popover.setSourceRect(anchor),
                None => {
                    popover.setSourceRect(CGRect::new(
                        CGPoint::new(bounds.size.width / 2., bounds.size.height / 2.),
                        CGSize::new(0., 0.),
                    ));
                    popover.setPermittedArrowDirections(UIPopoverArrowDirection::empty());
                }
            }
        }
        presenter.presentViewController_animated_completion(&controller, true, None);
        Ok(Self { controller })
    }
}

impl Drop for Presented {
    fn drop(&mut self) {
        if self.controller.presentingViewController().is_some()
            && !self.controller.isBeingDismissed()
        {
            self.controller
                .dismissViewControllerAnimated_completion(true, None);
        }
    }
}

//! The system's own viewer for documents, pictures, video and web pages. It has a share button.

use std::{cell::RefCell, path::Path};

use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::NSURL;
use objc2_ui_kit::{
    UIDocumentInteractionController, UIDocumentInteractionControllerDelegate, UIViewController,
};

use crate::{
    Error, Result,
    presentation::{main_thread, top_controller},
};

thread_local! {
    // UIKit keeps neither of them alive while the viewer is open.
    static SHOWN: RefCell<Option<(Retained<UIDocumentInteractionController>, Retained<ViewerDelegate>)>> =
        const { RefCell::new(None) };
}

/// Shows a file above the app and returns at once. Fails for a type the system cannot show.
pub fn show(path: &Path) -> Result<()> {
    let mtm = main_thread()?;
    let url = NSURL::from_file_path(path).ok_or_else(|| Error::System("invalid path".into()))?;
    let controller = UIDocumentInteractionController::interactionControllerWithURL(&url, mtm);
    let delegate = ViewerDelegate::new(top_controller(mtm)?, mtm);
    controller.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    if !controller.presentPreviewAnimated(true) {
        return Err(Error::Unavailable("viewer for this file type"));
    }
    SHOWN.set(Some((controller, delegate)));
    Ok(())
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TavcodeViewerDelegate"]
    #[ivars = Retained<UIViewController>]
    struct ViewerDelegate;

    unsafe impl NSObjectProtocol for ViewerDelegate {}

    unsafe impl UIDocumentInteractionControllerDelegate for ViewerDelegate {
        #[unsafe(method_id(documentInteractionControllerViewControllerForPreview:))]
        fn presenter(&self, _: &UIDocumentInteractionController) -> Retained<UIViewController> {
            self.ivars().clone()
        }
    }
);

impl ViewerDelegate {
    fn new(presenter: Retained<UIViewController>, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(presenter);
        unsafe { msg_send![super(this), init] }
    }
}

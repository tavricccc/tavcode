//! The system share sheet. For saving to a folder see
//! [`crate::picker::save_files`].

use std::path::PathBuf;

use block2::RcBlock;
use objc2::{
    MainThreadOnly,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSError, NSString, NSURL};
use objc2_ui_kit::{UIActivityType, UIActivityViewController};

use crate::{
    Error, Result,
    picker::file_urls,
    presentation::{Presented, Reply, main_thread},
};

#[derive(Clone, Debug)]
pub enum ShareItem {
    File(PathBuf),
    Text(String),
    Url(String),
}

/// A rectangle in window points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// `anchor` is the control the iPad popover points at; without one it opens in
/// the middle. `true` when the user completed an action.
pub async fn share(items: &[ShareItem], anchor: Option<Anchor>) -> Result<bool> {
    let mtm = main_thread()?;
    let items = items
        .iter()
        .map(|item| -> Result<Retained<AnyObject>> {
            Ok(match item {
                ShareItem::File(path) => file_urls(std::slice::from_ref(path))?
                    .firstObject()
                    .ok_or(Error::Unavailable("file"))?
                    .into(),
                ShareItem::Text(text) => NSString::from_str(text).into(),
                ShareItem::Url(url) => NSURL::URLWithString(&NSString::from_str(url))
                    .ok_or_else(|| Error::System("invalid URL".into()))?
                    .into(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let controller = unsafe {
        UIActivityViewController::initWithActivityItems_applicationActivities(
            UIActivityViewController::alloc(mtm),
            &NSArray::from_retained_slice(&items),
            None,
        )
    };
    let (reply, completed) = Reply::new();
    let block = RcBlock::new(
        move |_: *mut UIActivityType, completed: Bool, _: *mut NSArray, error: *mut NSError| {
            reply.send(match unsafe { error.as_ref() } {
                Some(error) => Err(error.into()),
                None => Ok(completed.as_bool()),
            });
        },
    );
    unsafe { controller.setCompletionWithItemsHandler(RcBlock::as_ptr(&block)) };
    let anchor = anchor.map(|anchor| {
        CGRect::new(
            CGPoint::new(anchor.x.into(), anchor.y.into()),
            CGSize::new(anchor.width.into(), anchor.height.into()),
        )
    });
    let _presented = Presented::new(controller.into_super(), anchor, mtm)?;
    completed.await.unwrap_or(Ok(false))
}

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_foundation::{NSDictionary, NSString, NSURL};
use objc2_ui_kit::{UIApplication, UIApplicationOpenSettingsURLString};

use crate::{
    Error, Result,
    presentation::{Reply, main_thread},
};

/// Requests an external browser without waiting for UIKit's completion callback.
pub fn open_web(url: &str) -> Result<()> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err(Error::System("invalid web URL".into()));
    }
    let mtm = main_thread()?;
    let url = NSURL::URLWithString(&NSString::from_str(url))
        .ok_or_else(|| Error::System("invalid URL".into()))?;
    unsafe {
        UIApplication::sharedApplication(mtm).openURL_options_completionHandler(
            &url, &NSDictionary::new(), None,
        );
    }
    Ok(())
}

/// Opens a URL in its default app. `false` means nothing could handle it.
pub async fn open(url: &str) -> Result<bool> {
    let mtm = main_thread()?;
    let url = NSURL::URLWithString(&NSString::from_str(url))
        .ok_or_else(|| Error::System("invalid URL".into()))?;
    let (reply, opened) = Reply::new();
    let block = RcBlock::new(move |opened: Bool| reply.send(opened.as_bool()));
    unsafe {
        UIApplication::sharedApplication(mtm).openURL_options_completionHandler(
            &url,
            &NSDictionary::new(),
            Some(&block),
        );
    }
    Ok(opened.await.unwrap_or(false))
}

/// Opens this app's page in Settings, where denied permissions are changed.
pub async fn open_settings() -> Result<bool> {
    open(&unsafe { UIApplicationOpenSettingsURLString }.to_string()).await
}

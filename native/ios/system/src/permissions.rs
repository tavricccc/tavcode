//! Camera and microphone access. Each asks once, then remembers the answer.

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_av_foundation::{AVCaptureDevice, AVMediaTypeVideo};
use objc2_avf_audio::{AVAudioSession, AVAudioSessionRecordPermission};

use crate::{Error, Result, presentation::Reply};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Camera,
    Microphone,
}

/// The current answer for the microphone. `None` until the user was asked.
#[allow(deprecated)]
pub fn microphone() -> Option<bool> {
    match unsafe { AVAudioSession::sharedInstance().recordPermission() } {
        AVAudioSessionRecordPermission::Granted => Some(true),
        AVAudioSessionRecordPermission::Denied => Some(false),
        _ => None,
    }
}

/// Asks for the microphone without waiting; read the answer with [`microphone`].
#[allow(deprecated)]
pub fn prompt_microphone() {
    let block = RcBlock::new(|_: Bool| {});
    unsafe { AVAudioSession::sharedInstance().requestRecordPermission(&block) }
}

/// Prompts on first use. After a refusal only the Settings app can grant it;
/// see [`crate::url::open_settings`].
pub async fn request(permission: Permission) -> Result<()> {
    let (reply, granted) = Reply::new();
    let block = RcBlock::new(move |granted: Bool| reply.send(granted.as_bool()));
    unsafe {
        match permission {
            Permission::Camera => {
                let media = AVMediaTypeVideo.ok_or(Error::Unavailable("camera"))?;
                AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &block);
            }
            // AVAudioApplication replaces this from iOS 17; the app supports 16.
            #[allow(deprecated)]
            Permission::Microphone => {
                AVAudioSession::sharedInstance().requestRecordPermission(&block)
            }
        }
    }
    match granted.await {
        Ok(true) => Ok(()),
        _ => Err(Error::PermissionDenied(permission)),
    }
}

//! Choosing files, choosing photos and taking a photo.

use std::path::PathBuf;

use block2::RcBlock;
use futures_channel::oneshot;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, extern_class,
    extern_methods, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSItemProvider, NSString, NSURL};
use objc2_photos_ui::{
    PHPickerConfiguration, PHPickerConfigurationAssetRepresentationMode, PHPickerFilter,
    PHPickerResult,
};
use objc2_ui_kit::{
    UIAdaptivePresentationControllerDelegate, UIDocumentPickerDelegate,
    UIDocumentPickerViewController, UIImage, UIImagePickerController,
    UIImagePickerControllerDelegate, UIImagePickerControllerInfoKey,
    UIImagePickerControllerOriginalImage, UIImagePickerControllerSourceType,
    UINavigationControllerDelegate, UIPresentationController, UIResponder, UIViewController,
};
use objc2_uniform_type_identifiers::{UTType, UTTypeImage, UTTypeItem, UTTypeMovie};

use crate::{
    Error, Result,
    files::{self, LocalFile},
    permissions::{self, Permission},
    presentation::{Presented, Reply, main_thread},
};

const PHOTO_QUALITY: f64 = 0.9;

#[derive(Clone, Debug, Default)]
pub struct FileOptions {
    pub multiple: bool,
    /// Uniform type identifiers such as `public.pdf`. Empty allows any file.
    pub types: Vec<String>,
    /// File name extensions such as `json`, allowed besides `types`.
    pub extensions: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct PhotoOptions {
    /// Zero means no limit.
    pub limit: usize,
    pub videos: bool,
}

impl Default for PhotoOptions {
    fn default() -> Self {
        Self {
            limit: 1,
            videos: false,
        }
    }
}

/// Copies the chosen files into the app's temporary folder. iCloud files are
/// downloaded first. Empty when cancelled.
pub async fn pick_files(options: FileOptions) -> Result<Vec<LocalFile>> {
    let mtm = main_thread()?;
    let types = if options.types.is_empty() && options.extensions.is_empty() {
        vec![unsafe { UTTypeItem }.retain()]
    } else {
        options
            .types
            .iter()
            .map(|kind| {
                UTType::typeWithIdentifier(&NSString::from_str(kind))
                    .ok_or_else(|| Error::System(format!("unknown file type {kind}")))
            })
            .chain(options.extensions.iter().map(|extension| {
                UTType::typeWithFilenameExtension(&NSString::from_str(extension))
                    .ok_or_else(|| Error::System(format!("unknown file type {extension}")))
            }))
            .collect::<Result<Vec<_>>>()?
    };
    let picker = UIDocumentPickerViewController::initForOpeningContentTypes_asCopy(
        UIDocumentPickerViewController::alloc(mtm),
        &NSArray::from_retained_slice(&types),
        true,
    );
    picker.setAllowsMultipleSelection(options.multiple);
    present_documents(picker, mtm)
        .await?
        .into_iter()
        .map(|path| Ok(LocalFile::from_path(path)?))
        .collect()
}

/// Shows the save dialog. The user picks the folder; `false` when cancelled.
pub async fn save_files(paths: &[PathBuf]) -> Result<bool> {
    let mtm = main_thread()?;
    let urls = file_urls(paths)?;
    let picker = UIDocumentPickerViewController::initForExportingURLs_asCopy(
        UIDocumentPickerViewController::alloc(mtm),
        &urls,
        true,
    );
    Ok(!present_documents(picker, mtm).await?.is_empty())
}

/// Shows the system photo picker, which needs no library permission. HEIC and
/// HEVC are converted to widely readable formats. Empty when cancelled.
pub async fn pick_photos(options: PhotoOptions) -> Result<Vec<LocalFile>> {
    let mtm = main_thread()?;
    let picker = unsafe {
        let configuration = PHPickerConfiguration::new();
        configuration.setSelectionLimit(options.limit as isize);
        configuration.setPreferredAssetRepresentationMode(
            PHPickerConfigurationAssetRepresentationMode::Compatible,
        );
        let mut filters = vec![PHPickerFilter::imagesFilter()];
        if options.videos {
            filters.push(PHPickerFilter::videosFilter());
        }
        configuration.setFilter(Some(&PHPickerFilter::anyFilterMatchingSubfilters(
            &NSArray::from_retained_slice(&filters),
        )));
        PHPickerViewController::initWithConfiguration(
            PHPickerViewController::alloc(mtm),
            &configuration,
        )
    };
    let (reply, chosen) = Reply::new();
    let delegate = PhotoDelegate::new(reply, mtm);
    picker.setDelegate(Some(&delegate));
    if let Some(presentation) = picker.presentationController() {
        unsafe { presentation.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    }
    let presented = Presented::new(picker.into_super(), None, mtm)?;
    let providers = chosen.await.unwrap_or_default();
    drop(presented);

    // Start every export before waiting, so the system can run them together.
    let exports: Vec<_> = providers.iter().map(|provider| export(provider)).collect();
    let mut files = Vec::with_capacity(exports.len());
    for export in exports {
        files.push(
            export
                .await
                .unwrap_or_else(|_| Err(Error::System("photo export stopped".into())))?,
        );
    }
    Ok(files)
}

/// Opens the camera. `None` when cancelled.
pub async fn take_photo() -> Result<Option<LocalFile>> {
    let mtm = main_thread()?;
    let camera = UIImagePickerControllerSourceType::Camera;
    if !UIImagePickerController::isSourceTypeAvailable(camera, mtm) {
        return Err(Error::Unavailable("camera"));
    }
    permissions::request(Permission::Camera).await?;

    let picker = UIImagePickerController::new(mtm);
    picker.setSourceType(camera);
    let (reply, taken) = Reply::new();
    let delegate = CameraDelegate::new(reply, mtm);
    unsafe { picker.setDelegate(Some(delegate.as_ref())) };
    let _presented = Presented::new(picker.into_super().into_super(), None, mtm)?;
    let Some(image) = taken.await.unwrap_or_default() else {
        return Ok(None);
    };
    let data = image
        .jpeg_representation(PHOTO_QUALITY)
        .ok_or_else(|| Error::System("the photo could not be encoded".into()))?;
    let path = files::temporary_path("photo.jpg")?;
    std::fs::write(&path, data.to_vec())?;
    Ok(Some(LocalFile::from_path(path)?))
}

pub(crate) fn file_urls(paths: &[PathBuf]) -> Result<Retained<NSArray<NSURL>>> {
    let urls = paths
        .iter()
        .map(|path| {
            path.metadata()?;
            NSURL::from_file_path(path).ok_or_else(|| Error::System("invalid path".into()))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(NSArray::from_retained_slice(&urls))
}

async fn present_documents(
    picker: Retained<UIDocumentPickerViewController>,
    mtm: MainThreadMarker,
) -> Result<Vec<PathBuf>> {
    let (reply, chosen) = Reply::new();
    let delegate = DocumentDelegate::new(reply, mtm);
    picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    if let Some(presentation) = picker.presentationController() {
        unsafe { presentation.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    }
    let _presented = Presented::new(picker.into_super(), None, mtm)?;
    Ok(chosen.await.unwrap_or_default())
}

fn export(provider: &NSItemProvider) -> oneshot::Receiver<Result<LocalFile>> {
    let (reply, receiver) = Reply::new();
    let kind = provider
        .registeredTypeIdentifiers()
        .iter()
        .find(|identifier| {
            UTType::typeWithIdentifier(identifier).is_some_and(|kind| unsafe {
                kind.conformsToType(UTTypeImage) || kind.conformsToType(UTTypeMovie)
            })
        });
    let Some(kind) = kind else {
        reply.send(Err(Error::System("unsupported photo format".into())));
        return receiver;
    };
    // UIKit calls this once on its own queue, and deletes the file on return.
    let block = RcBlock::new(move |url: *mut NSURL, error: *mut NSError| {
        reply.send(match unsafe { (url.as_ref(), error.as_ref()) } {
            (Some(url), _) => url
                .to_file_path()
                .ok_or_else(|| Error::System("invalid photo path".into()))
                .and_then(|path| {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    Ok(files::adopt(&path, &name)?)
                }),
            (None, Some(error)) => Err(error.into()),
            (None, None) => Err(Error::System("the photo is unavailable".into())),
        });
    });
    unsafe { provider.loadFileRepresentationForTypeIdentifier_completionHandler(&kind, &block) };
    receiver
}

/// Swiping a sheet away is a cancellation too.
macro_rules! cancel_on_swipe {
    ($delegate:ident, $cancelled:expr) => {
        unsafe impl NSObjectProtocol for $delegate {}
        unsafe impl UIAdaptivePresentationControllerDelegate for $delegate {}
        impl $delegate {
            fn new(reply: <Self as DefinedClass>::Ivars, mtm: MainThreadMarker) -> Retained<Self> {
                let this = Self::alloc(mtm).set_ivars(reply);
                unsafe { msg_send![super(this), init] }
            }

            fn cancel(&self) {
                self.ivars().send($cancelled);
            }
        }
    };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TavcodeDocumentDelegate"]
    #[ivars = Reply<Vec<PathBuf>>]
    struct DocumentDelegate;

    impl DocumentDelegate {
        #[unsafe(method(presentationControllerDidDismiss:))]
        fn did_dismiss(&self, _controller: &UIPresentationController) {
            self.cancel();
        }
    }

    unsafe impl UIDocumentPickerDelegate for DocumentDelegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn did_pick(&self, _picker: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            self.ivars()
                .send(urls.iter().filter_map(|url| url.to_file_path()).collect());
        }

        #[unsafe(method(documentPickerWasCancelled:))]
        fn was_cancelled(&self, _picker: &UIDocumentPickerViewController) {
            self.cancel();
        }
    }
);
cancel_on_swipe!(DocumentDelegate, Vec::new());

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TavcodePhotoDelegate"]
    #[ivars = Reply<Vec<Retained<NSItemProvider>>>]
    struct PhotoDelegate;

    impl PhotoDelegate {
        #[unsafe(method(presentationControllerDidDismiss:))]
        fn did_dismiss(&self, _controller: &UIPresentationController) {
            self.cancel();
        }

        #[unsafe(method(picker:didFinishPicking:))]
        fn did_finish(&self, _picker: &PHPickerViewController, results: &NSArray<PHPickerResult>) {
            self.ivars()
                .send(results.iter().map(|result| unsafe { result.itemProvider() }).collect());
        }
    }
);
cancel_on_swipe!(PhotoDelegate, Vec::new());

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TavcodeCameraDelegate"]
    #[ivars = Reply<Option<Retained<UIImage>>>]
    struct CameraDelegate;

    unsafe impl UINavigationControllerDelegate for CameraDelegate {}

    unsafe impl UIImagePickerControllerDelegate for CameraDelegate {
        #[unsafe(method(imagePickerController:didFinishPickingMediaWithInfo:))]
        unsafe fn did_finish(
            &self,
            _picker: &UIImagePickerController,
            info: &NSDictionary<UIImagePickerControllerInfoKey, AnyObject>,
        ) {
            let image = info
                .objectForKey(unsafe { UIImagePickerControllerOriginalImage })
                .and_then(|image| image.downcast::<UIImage>().ok());
            self.ivars().send(image);
        }

        #[unsafe(method(imagePickerControllerDidCancel:))]
        fn did_cancel(&self, _picker: &UIImagePickerController) {
            self.cancel();
        }
    }
);
cancel_on_swipe!(CameraDelegate, None);

// objc2-photos-ui 0.3.2 only generates the macOS version of this controller.
extern_class!(
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct PHPickerViewController;
);

#[allow(non_snake_case)]
impl PHPickerViewController {
    extern_methods!(
        #[unsafe(method(initWithConfiguration:))]
        #[unsafe(method_family = init)]
        fn initWithConfiguration(
            this: Allocated<Self>,
            configuration: &PHPickerConfiguration,
        ) -> Retained<Self>;

        #[unsafe(method(setDelegate:))]
        #[unsafe(method_family = none)]
        fn setDelegate(&self, delegate: Option<&PhotoDelegate>);
    );
}

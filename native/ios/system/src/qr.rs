//! QR codes from the live camera or from an image file.

use std::{path::Path, sync::mpsc, thread};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject},
    sel,
};
#[allow(deprecated)] // `AVCaptureDeviceRotationCoordinator` requires iOS 17.
use objc2_av_foundation::AVCaptureVideoOrientation;
use objc2_av_foundation::{
    AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureMetadataOutput,
    AVCaptureMetadataOutputObjectsDelegate, AVCaptureOutput, AVCaptureSession,
    AVCaptureVideoPreviewLayer, AVLayerVideoGravityResizeAspectFill, AVMediaTypeVideo,
    AVMetadataMachineReadableCodeObject, AVMetadataObject, AVMetadataObjectTypeQRCode,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_image::{
    CIDetector, CIDetectorAccuracy, CIDetectorAccuracyHigh, CIDetectorTypeQRCode, CIImage,
    CIQRCodeFeature,
};
use objc2_foundation::{NSArray, NSDictionary, NSString, NSURL};
use objc2_ui_kit::{
    NSTextAlignment, UIAction, UIButton, UIColor, UIFont, UIInterfaceOrientation, UILabel,
    UIModalPresentationStyle, UIResponder, UIViewController,
};

use crate::{
    Error, Result,
    permissions::{self, Permission},
    presentation::{Presented, Reply, main_thread},
};

/// Text shown on the scanner, supplied by the app so it can be translated.
#[derive(Clone, Debug)]
pub struct ScannerText {
    pub hint: String,
    pub cancel: String,
}

/// Opens a full-screen scanner and returns the first QR code it sees, or
/// `None` when cancelled.
pub async fn scan(text: ScannerText) -> Result<Option<String>> {
    let mtm = main_thread()?;
    let camera = unsafe { AVMediaTypeVideo }
        .and_then(|media| unsafe { AVCaptureDevice::defaultDeviceWithMediaType(media) })
        .ok_or(Error::Unavailable("camera"))?;
    permissions::request(Permission::Camera).await?;

    let (reply, scanned) = Reply::new();
    let scanner = Scanner::new(&camera, reply, &text, mtm)?;
    scanner.setModalPresentationStyle(UIModalPresentationStyle::FullScreen);
    let _presented = Presented::new(scanner.into_super(), None, mtm)?;
    Ok(scanned.await.unwrap_or_default())
}

/// Reads every QR code in an image, such as a screenshot of a pairing code.
pub fn decode_image(path: &Path) -> Result<Vec<String>> {
    let url = NSURL::from_file_path(path).ok_or_else(|| Error::System("invalid path".into()))?;
    unsafe {
        let image = CIImage::imageWithContentsOfURL(&url)
            .ok_or_else(|| Error::System("the image could not be read".into()))?;
        let accuracy: &AnyObject = CIDetectorAccuracyHigh;
        let options =
            NSDictionary::<NSString, AnyObject>::from_slices(&[CIDetectorAccuracy], &[accuracy]);
        let detector =
            CIDetector::detectorOfType_context_options(CIDetectorTypeQRCode, None, Some(&options))
                .ok_or(Error::Unavailable("QR detector"))?;
        Ok(detector
            .featuresInImage(&image)
            .iter()
            .filter_map(|feature| feature.downcast::<CIQRCodeFeature>().ok()?.messageString())
            .map(|message| message.to_string())
            .collect())
    }
}

/// Starting and stopping the camera blocks for a while, so a worker thread
/// does both in order. Dropping this stops the camera.
struct RunningCamera {
    _stop: mpsc::Sender<()>,
}

struct SendSession(Retained<AVCaptureSession>);
// SAFETY: Apple documents starting and stopping a session off the main thread;
// its configuration is complete before the worker starts.
unsafe impl Send for SendSession {}

impl RunningCamera {
    fn new(session: Retained<AVCaptureSession>) -> Self {
        let (stop, stopped) = mpsc::channel();
        let session = SendSession(session);
        thread::spawn(move || {
            let session = session;
            unsafe { session.0.startRunning() };
            let _ = stopped.recv();
            unsafe { session.0.stopRunning() };
        });
        Self { _stop: stop }
    }
}

struct ScannerState {
    reply: std::rc::Rc<Reply<Option<String>>>,
    preview: Retained<AVCaptureVideoPreviewLayer>,
    hint: Retained<UILabel>,
    cancel: Retained<UIButton>,
    _camera: RunningCamera,
}

define_class!(
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TavcodeQrScanner"]
    #[ivars = ScannerState]
    struct Scanner;

    unsafe impl NSObjectProtocol for Scanner {}

    impl Scanner {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            let Some(view) = self.view() else { return };
            let state = self.ivars();
            view.setBackgroundColor(Some(&UIColor::blackColor()));
            view.layer().addSublayer(&state.preview);
            view.addSubview(&state.hint);
            view.addSubview(&state.cancel);
        }

        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            self.layout();
        }
    }

    unsafe impl AVCaptureMetadataOutputObjectsDelegate for Scanner {
        #[unsafe(method(captureOutput:didOutputMetadataObjects:fromConnection:))]
        unsafe fn did_output(
            &self,
            _output: &AVCaptureOutput,
            objects: &NSArray<AVMetadataObject>,
            _connection: &AVCaptureConnection,
        ) {
            let code = objects.iter().find_map(|object| {
                let code = object.downcast::<AVMetadataMachineReadableCodeObject>().ok()?;
                unsafe { code.stringValue() }
            });
            if let Some(code) = code {
                self.ivars().reply.send(Some(code.to_string()));
            }
        }
    }
);

impl Scanner {
    fn new(
        camera: &AVCaptureDevice,
        reply: Reply<Option<String>>,
        text: &ScannerText,
        mtm: MainThreadMarker,
    ) -> Result<Retained<Self>> {
        let reply = std::rc::Rc::new(reply);
        let session = unsafe { AVCaptureSession::new() };
        let output = unsafe { AVCaptureMetadataOutput::new() };
        unsafe {
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(camera)
                .map_err(|error| Error::from(&*error))?;
            if !session.canAddInput(&input) || !session.canAddOutput(&output) {
                return Err(Error::Unavailable("camera"));
            }
            session.addInput(&input);
            session.addOutput(&output);
            // QR only becomes available once the output joins a session.
            output
                .setMetadataObjectTypes(Some(&NSArray::from_slice(&[AVMetadataObjectTypeQRCode])));
        }
        let preview = unsafe { AVCaptureVideoPreviewLayer::layerWithSession(&session) };
        if let Some(gravity) = unsafe { AVLayerVideoGravityResizeAspectFill } {
            unsafe { preview.setVideoGravity(gravity) };
        }

        let hint = UILabel::new(mtm);
        hint.setText(Some(&NSString::from_str(&text.hint)));
        unsafe { hint.setTextColor(Some(&UIColor::whiteColor())) };
        hint.setTextAlignment(NSTextAlignment::Center);
        hint.setNumberOfLines(0);
        unsafe { hint.setFont(Some(&UIFont::systemFontOfSize(17.))) };

        let on_cancel = {
            let reply = reply.clone();
            RcBlock::new(move |_: std::ptr::NonNull<UIAction>| reply.send(None))
        };
        let cancel = unsafe {
            let action = UIAction::actionWithTitle_image_identifier_handler(
                &NSString::from_str(&text.cancel),
                None,
                None,
                RcBlock::as_ptr(&on_cancel),
                mtm,
            );
            UIButton::systemButtonWithPrimaryAction(Some(&action), mtm)
        };
        unsafe { cancel.setTintColor(Some(&UIColor::whiteColor())) };

        let this = Self::alloc(mtm).set_ivars(ScannerState {
            reply,
            preview,
            hint,
            cancel,
            _camera: RunningCamera::new(session),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        unsafe {
            output.setMetadataObjectsDelegate_queue(
                Some(ProtocolObject::from_ref(&*this)),
                Some(DispatchQueue::main()),
            );
        }
        Ok(this)
    }

    fn layout(&self) {
        let Some(view) = self.view() else { return };
        let state = self.ivars();
        let bounds = view.bounds();
        let safe = view.safeAreaInsets();
        state.preview.setFrame(bounds);
        self.rotate_preview();

        let button = state.cancel.sizeThatFits(bounds.size);
        state.cancel.setFrame(CGRect::new(
            CGPoint::new(safe.left + 20., safe.top + 8.),
            CGSize::new(button.width.max(44.), button.height.max(44.)),
        ));
        let width = bounds.size.width - safe.left - safe.right - 48.;
        let hint = state
            .hint
            .sizeThatFits(CGSize::new(width, bounds.size.height));
        state.hint.setFrame(CGRect::new(
            CGPoint::new(
                safe.left + 24.,
                bounds.size.height - safe.bottom - hint.height - 32.,
            ),
            CGSize::new(width, hint.height),
        ));
    }

    #[allow(deprecated)] // `videoOrientation` is the only option before iOS 17.
    fn rotate_preview(&self) {
        let Some(connection) = (unsafe { self.ivars().preview.connection() }) else {
            return;
        };
        let Some(scene) = self
            .view()
            .and_then(|view| view.window())
            .and_then(|window| window.windowScene())
        else {
            return;
        };
        let (angle, orientation) = match scene.interfaceOrientation() {
            UIInterfaceOrientation::LandscapeRight => {
                (0., AVCaptureVideoOrientation::LandscapeRight)
            }
            UIInterfaceOrientation::LandscapeLeft => {
                (180., AVCaptureVideoOrientation::LandscapeLeft)
            }
            UIInterfaceOrientation::PortraitUpsideDown => {
                (270., AVCaptureVideoOrientation::PortraitUpsideDown)
            }
            _ => (90., AVCaptureVideoOrientation::Portrait),
        };
        unsafe {
            if connection.respondsToSelector(sel!(setVideoRotationAngle:)) {
                if connection.isVideoRotationAngleSupported(angle) {
                    connection.setVideoRotationAngle(angle);
                }
            } else {
                connection.setVideoOrientation(orientation);
            }
        }
    }
}

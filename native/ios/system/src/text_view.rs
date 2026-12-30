//! A UIKit text editor that floats over the app's own drawing.
//!
//! The system draws the text, caret, selection handles, loupe and edit menu.
//! Being a real view, it always covers whatever the app draws in its frame.

use std::{ffi::c_void, ptr};

use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel},
    sel,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSObjectNSDelayedPerforming, NSRange, NSSet, NSString};
use objc2_ui_kit::{
    UIColor, UIEdgeInsets, UIEvent, UIFont, UIPasteboard, UIResponder, UIScrollView,
    UIScrollViewContentInsetAdjustmentBehavior, UIScrollViewDelegate, UITextAutocorrectionType,
    UITextInput, UITextInputTraits, UITextSpellCheckingType, UITextView, UITextViewDelegate,
    UITouch, UIView,
};

use crate::{
    Result,
    presentation::{main_thread, root_view},
};

/// Red, green, blue and alpha from 0 to 1.
pub type Rgba = [f32; 4];

#[derive(Clone, Debug, PartialEq)]
pub struct TextViewStyle {
    pub font_size: f32,
    pub text: Rgba,
    /// Caret and selection.
    pub accent: Rgba,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextViewOptions {
    pub style: TextViewStyle,
    pub autocorrect: bool,
    /// Read by VoiceOver.
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextViewEvent {
    /// The user edited the text, including text still being composed.
    Changed,
    SelectionChanged,
    Focused,
    Blurred,
    /// Delete was pressed with the caret before the first character.
    DeleteAtStart,
    /// The user pasted an image; read it with [`crate::pasteboard::read_image`].
    PasteImage,
}

/// Offsets into the text in UTF-16 units, as UIKit counts them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub start: usize,
    pub end: usize,
}

/// Dropping it removes the view.
pub struct TextView {
    host: Retained<Host>,
    input: Retained<Input>,
}

impl TextView {
    /// Adds the editor to the app's window. Events arrive on a stream because
    /// UIKit reports some of them in the middle of calls made by the app.
    pub fn new(options: &TextViewOptions) -> Result<(Self, UnboundedReceiver<TextViewEvent>)> {
        let mtm = main_thread()?;
        let parent = root_view(mtm)?;
        let (events, receiver) = unbounded();
        let input = Input::new(events.clone(), mtm);
        let host = Host::new(events, mtm);
        unsafe { input.setDelegate(Some(ProtocolObject::from_ref(&*host))) };
        input.setBackgroundColor(Some(&UIColor::clearColor()));
        input.setTextContainerInset(UIEdgeInsets {
            top: 0.,
            left: 0.,
            bottom: 0.,
            right: 0.,
        });
        input.textContainer().setLineFragmentPadding(0.);
        input.setContentInsetAdjustmentBehavior(UIScrollViewContentInsetAdjustmentBehavior::Never);
        input.setAlwaysBounceVertical(false);
        let _: () = unsafe {
            msg_send![&*input, setAccessibilityLabel: &*NSString::from_str(&options.label)]
        };
        host.setClipsToBounds(true);
        host.addSubview(&input);
        parent.addSubview(&host);
        let this = Self { host, input };
        this.set_style(&options.style);
        this.set_autocorrect(options.autocorrect);
        Ok((this, receiver))
    }

    /// Places the editor, in window points.
    pub fn set_frame(&self, x: f32, y: f32, width: f32, height: f32) {
        let frame = CGRect::new(
            CGPoint::new(x.into(), y.into()),
            CGSize::new(width.into(), height.into()),
        );
        if self.host.frame() != frame {
            self.host.setFrame(frame);
            self.input
                .setFrame(CGRect::new(CGPoint::new(0., 0.), frame.size));
        }
    }

    /// Hide it while the app draws something on top, such as a dialog.
    pub fn set_hidden(&self, hidden: bool) {
        self.host.setHidden(hidden);
    }

    /// Height the whole text needs at this width.
    pub fn fitting_height(&self, width: f32) -> f32 {
        self.input
            .sizeThatFits(CGSize::new(width.into(), f64::MAX))
            .height as f32
    }

    pub fn text(&self) -> String {
        self.input.text().to_string()
    }

    /// Replaces everything, cancels composition and moves the caret to the
    /// end. Sends no [`TextViewEvent::Changed`].
    pub fn set_text(&self, text: &str) {
        self.input.setText(Some(&NSString::from_str(text)));
    }

    /// Inserts at the caret or over the selection, as if typed.
    pub fn insert(&self, text: &str) {
        let _: () = unsafe { msg_send![&*self.input, insertText: &*NSString::from_str(text)] };
    }

    #[allow(deprecated)] // `selectedRanges` requires iOS 18.
    pub fn selection(&self) -> Selection {
        let range = self.input.selectedRange();
        Selection {
            start: range.location,
            end: range.location + range.length,
        }
    }

    #[allow(deprecated)] // `setSelectedRanges` requires iOS 18.
    pub fn set_selection(&self, selection: Selection) {
        let length = self.input.text().length();
        let start = selection.start.min(length);
        let end = selection.end.clamp(start, length);
        self.input
            .setSelectedRange(NSRange::new(start, end - start));
    }

    /// Whether an input method is still composing. Do not send yet if so.
    pub fn is_composing(&self) -> bool {
        self.input.markedTextRange().is_some()
    }

    pub fn is_focused(&self) -> bool {
        self.input.isFirstResponder()
    }

    /// Shows the keyboard once the current event finishes.
    pub fn focus(&self) {
        defer(&self.input, sel!(becomeFirstResponder));
    }

    pub fn blur(&self) {
        defer(&self.input, sel!(resignFirstResponder));
    }

    pub fn set_style(&self, style: &TextViewStyle) {
        self.input
            .setFont(Some(&UIFont::systemFontOfSize(style.font_size.into())));
        self.input.setTextColor(Some(&color(style.text)));
        unsafe { self.input.setTintColor(Some(&color(style.accent))) };
    }

    pub fn set_autocorrect(&self, enabled: bool) {
        let (correction, spelling) = if enabled {
            (
                UITextAutocorrectionType::Default,
                UITextSpellCheckingType::Default,
            )
        } else {
            (UITextAutocorrectionType::No, UITextSpellCheckingType::No)
        };
        self.input.setAutocorrectionType(correction);
        self.input.setSpellCheckingType(spelling);
    }
}

impl Drop for TextView {
    fn drop(&mut self) {
        self.host.setHidden(true);
        self.blur();
        defer(&self.host, sel!(removeFromSuperview));
    }
}

/// Focus changes move the keyboard, which synchronously calls back into the
/// app. Waiting a turn keeps that out of whatever the app is doing now. The
/// run loop retains the view until then.
fn defer(view: &NSObject, selector: Sel) {
    unsafe { view.performSelector_withObject_afterDelay(selector, None, 0.) };
}

fn color([red, green, blue, alpha]: Rgba) -> Retained<UIColor> {
    UIColor::colorWithRed_green_blue_alpha(red.into(), green.into(), blue.into(), alpha.into())
}

struct Events(UnboundedSender<TextViewEvent>);

impl Events {
    fn send(&self, event: TextViewEvent) {
        let _ = self.0.unbounded_send(event);
    }
}

define_class!(
    #[unsafe(super(UITextView, UIScrollView, UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TavcodeTextInput"]
    #[ivars = Events]
    struct Input;

    unsafe impl NSObjectProtocol for Input {}

    impl Input {
        #[unsafe(method(deleteBackward))]
        fn delete_backward(&self) {
            #[allow(deprecated)] // `selectedRanges` requires iOS 18.
            let at_start = self.selectedRange() == NSRange::new(0, 0);
            let _: () = unsafe { msg_send![super(self), deleteBackward] };
            if at_start {
                self.ivars().send(TextViewEvent::DeleteAtStart);
            }
        }

        #[unsafe(method(canPerformAction:withSender:))]
        fn can_perform_action(&self, action: Sel, sender: Option<&AnyObject>) -> Bool {
            if action == sel!(paste:) && self.isEditable() && has_only_image() {
                return Bool::YES;
            }
            unsafe { msg_send![super(self), canPerformAction: action, withSender: sender] }
        }

        #[unsafe(method(paste:))]
        fn paste(&self, sender: Option<&AnyObject>) {
            if has_only_image() {
                self.ivars().send(TextViewEvent::PasteImage);
            } else {
                let _: () = unsafe { msg_send![super(self), paste: sender] };
            }
        }
    }
);

impl Input {
    fn new(events: UnboundedSender<TextViewEvent>, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Events(events));
        unsafe {
            msg_send![super(this), initWithFrame: CGRect::ZERO, textContainer: ptr::null::<c_void>()]
        }
    }
}

/// Copied rich text can carry an image too; the text wins then.
fn has_only_image() -> bool {
    let pasteboard = UIPasteboard::generalPasteboard();
    unsafe { pasteboard.hasImages() && !pasteboard.hasStrings() }
}

define_class!(
    /// Clips the editor and keeps its touches from reaching the app's view.
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TavcodeTextHost"]
    #[ivars = Events]
    struct Host;

    unsafe impl NSObjectProtocol for Host {}
    unsafe impl UIScrollViewDelegate for Host {}

    impl Host {
        #[unsafe(method(touchesBegan:withEvent:))]
        fn touches_began(&self, _touches: &NSSet<UITouch>, _event: Option<&UIEvent>) {}

        #[unsafe(method(touchesMoved:withEvent:))]
        fn touches_moved(&self, _touches: &NSSet<UITouch>, _event: Option<&UIEvent>) {}

        #[unsafe(method(touchesEnded:withEvent:))]
        fn touches_ended(&self, _touches: &NSSet<UITouch>, _event: Option<&UIEvent>) {}

        #[unsafe(method(touchesCancelled:withEvent:))]
        fn touches_cancelled(&self, _touches: &NSSet<UITouch>, _event: Option<&UIEvent>) {}
    }

    unsafe impl UITextViewDelegate for Host {
        #[unsafe(method(textViewDidBeginEditing:))]
        fn did_begin_editing(&self, _view: &UITextView) {
            self.ivars().send(TextViewEvent::Focused);
        }

        #[unsafe(method(textViewDidEndEditing:))]
        fn did_end_editing(&self, _view: &UITextView) {
            self.ivars().send(TextViewEvent::Blurred);
        }

        #[unsafe(method(textViewDidChange:))]
        fn did_change(&self, _view: &UITextView) {
            self.ivars().send(TextViewEvent::Changed);
        }

        #[unsafe(method(textViewDidChangeSelection:))]
        fn did_change_selection(&self, _view: &UITextView) {
            self.ivars().send(TextViewEvent::SelectionChanged);
        }
    }
);

impl Host {
    fn new(events: UnboundedSender<TextViewEvent>, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Events(events));
        unsafe { msg_send![super(this), initWithFrame: CGRect::ZERO] }
    }
}

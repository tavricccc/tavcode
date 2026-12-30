//! Local notifications. Remote push needs a paid Apple developer account.

use std::{cell::RefCell, time::Duration};

use block2::{DynBlock, RcBlock};
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSettings, UNNotificationSound, UNTimeIntervalNotificationTrigger,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use crate::{
    Error, Result,
    presentation::{Reply, main_thread},
};

const PAYLOAD_KEY: &str = "payload";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authorization {
    NotDetermined,
    Denied,
    Authorized,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notification {
    /// Posting the same id again replaces the earlier notification.
    pub id: String,
    pub title: String,
    pub body: String,
    /// Notifications sharing a group are stacked together.
    pub group: Option<String>,
    pub sound: bool,
    /// Returned in [`NotificationTap`].
    pub payload: String,
    /// Zero shows it immediately.
    pub delay: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationTap {
    pub id: String,
    pub payload: String,
}

thread_local! {
    // The notification center only keeps a weak reference to its delegate.
    static DELEGATE: RefCell<Option<Retained<NotificationDelegate>>> = const { RefCell::new(None) };
}

/// Receives taps. Call it before the app starts running, otherwise the tap
/// that launched the app is lost. `show_in_foreground` receives a notification
/// id and decides whether to show a banner while the app is open.
pub fn observe(
    show_in_foreground: impl Fn(&str) -> bool + 'static,
) -> Result<UnboundedReceiver<NotificationTap>> {
    let mtm = main_thread()?;
    let (taps, receiver) = unbounded();
    let delegate = NotificationDelegate::new(
        DelegateState {
            taps,
            show_in_foreground: Box::new(show_in_foreground),
        },
        mtm,
    );
    center().setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    DELEGATE.set(Some(delegate));
    Ok(receiver)
}

pub async fn authorization() -> Authorization {
    let (reply, status) = Reply::new();
    let block = RcBlock::new(move |settings: std::ptr::NonNull<UNNotificationSettings>| {
        reply.send(unsafe { settings.as_ref() }.authorizationStatus());
    });
    center().getNotificationSettingsWithCompletionHandler(&block);
    match status.await {
        Ok(UNAuthorizationStatus::Denied) => Authorization::Denied,
        Ok(UNAuthorizationStatus::NotDetermined) | Err(_) => Authorization::NotDetermined,
        Ok(_) => Authorization::Authorized,
    }
}

/// Prompts on first use; afterwards returns the current answer.
pub async fn request_authorization() -> Result<bool> {
    let (reply, granted) = Reply::new();
    let block = RcBlock::new(move |granted: Bool, error: *mut NSError| {
        reply.send(match unsafe { error.as_ref() } {
            Some(error) => Err(error.into()),
            None => Ok(granted.as_bool()),
        });
    });
    center().requestAuthorizationWithOptions_completionHandler(
        options(),
        &block,
    );
    granted.await.unwrap_or(Ok(false))
}

/// Prompts on first use without waiting for the answer.
pub fn prompt() {
    let block = RcBlock::new(|_: Bool, _: *mut NSError| {});
    center().requestAuthorizationWithOptions_completionHandler(options(), &block);
}

pub async fn post(notification: Notification) -> Result<()> {
    let request = request(&notification);
    complete(|block| center().addNotificationRequest_withCompletionHandler(&request, Some(block)))
        .await
}

/// Like [`post`], without waiting for the result.
pub fn post_detached(notification: &Notification) {
    center().addNotificationRequest_withCompletionHandler(&request(notification), None);
}

fn options() -> UNAuthorizationOptions {
    UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge
}

fn request(notification: &Notification) -> Retained<UNNotificationRequest> {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&notification.title));
    content.setBody(&NSString::from_str(&notification.body));
    if let Some(group) = &notification.group {
        content.setThreadIdentifier(&NSString::from_str(group));
    }
    if notification.sound {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    let info = NSDictionary::<NSString, NSString>::from_slices(
        &[&*NSString::from_str(PAYLOAD_KEY)],
        &[&*NSString::from_str(&notification.payload)],
    );
    // SAFETY: a dictionary of strings is a valid property list.
    unsafe { content.setUserInfo(&Retained::cast_unchecked::<NSDictionary>(info)) };
    let trigger = (!notification.delay.is_zero()).then(|| {
        UNTimeIntervalNotificationTrigger::triggerWithTimeInterval_repeats(
            notification.delay.as_secs_f64(),
            false,
        )
    });
    UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&notification.id),
        &content,
        trigger.as_deref().map(|trigger| &**trigger),
    )
}

/// Removes notifications whether they are still waiting or already shown.
pub fn remove(ids: &[&str]) {
    let ids: Vec<_> = ids.iter().map(|id| NSString::from_str(id)).collect();
    let ids = NSArray::from_retained_slice(&ids);
    center().removePendingNotificationRequestsWithIdentifiers(&ids);
    center().removeDeliveredNotificationsWithIdentifiers(&ids);
}

/// Zero clears the number on the app icon.
pub async fn set_badge(count: usize) -> Result<()> {
    complete(|block| {
        center().setBadgeCount_withCompletionHandler(count as isize, Some(block));
    })
    .await
}

fn center() -> Retained<UNUserNotificationCenter> {
    UNUserNotificationCenter::currentNotificationCenter()
}

async fn complete(start: impl FnOnce(&DynBlock<dyn Fn(*mut NSError)>)) -> Result<()> {
    let (reply, done) = Reply::new();
    let block = RcBlock::new(move |error: *mut NSError| {
        reply.send(match unsafe { error.as_ref() } {
            Some(error) => Err(Error::from(error)),
            None => Ok(()),
        });
    });
    start(&block);
    done.await
        .unwrap_or_else(|_| Err(Error::System("the notification service stopped".into())))
}

struct DelegateState {
    taps: UnboundedSender<NotificationTap>,
    show_in_foreground: Box<dyn Fn(&str) -> bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TavcodeNotificationDelegate"]
    #[ivars = DelegateState]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            notification: &UNNotification,
            completion: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let id = notification.request().identifier().to_string();
            completion.call((if (self.ivars().show_in_foreground)(&id) {
                UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound
            } else {
                UNNotificationPresentationOptions::empty()
            },));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &DynBlock<dyn Fn()>,
        ) {
            let request = response.notification().request();
            let payload = request
                .content()
                .userInfo()
                .objectForKey(&NSString::from_str(PAYLOAD_KEY))
                .and_then(|payload| payload.downcast::<NSString>().ok())
                .map(|payload| payload.to_string())
                .unwrap_or_default();
            let _ = self.ivars().taps.unbounded_send(NotificationTap {
                id: request.identifier().to_string(),
                payload,
            });
            completion.call(());
        }
    }
);

impl NotificationDelegate {
    fn new(state: DelegateState, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(state);
        unsafe { msg_send![super(this), init] }
    }
}

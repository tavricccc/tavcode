//! The menu iOS shows over selected text: copy, paste and the like.

use std::rc::Rc;

use block2::RcBlock;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSCharacterSet, NSString};
use objc2_ui_kit::{
    UIAction, UIEditMenuConfiguration, UIEditMenuInteraction,
    UIEditMenuInteractionAnimating, UIEditMenuInteractionDelegate, UIMenu, UIMenuElement,
    UIReferenceLibraryViewController, UIView,
};

use crate::{
    Result,
    presentation::{Reply, main_thread, root_view, top_controller},
    share::{Anchor, ShareItem, share},
    url,
};

/// What iOS adds below the app's own entries when there is text to use them on.
const LOOK_UP: &str = "查詢";
const SEARCH: &str = "搜尋網頁";
const SHARE: &str = "分享⋯";

/// Shows the menu beside `anchor` and waits for it to go away. Gives the index of the chosen
/// title, or `None`. Looking up, searching for and sharing `text` is done here. Dropping the
/// future takes the menu away.
pub async fn show(titles: &[&str], text: &str, anchor: Anchor) -> Result<Option<usize>> {
    let mtm = main_thread()?;
    let view = root_view(mtm)?;
    let text = text.trim().to_owned();
    let mut titles: Vec<String> = titles.iter().map(|title| title.to_string()).collect();
    let own = titles.len();
    if !text.is_empty() {
        titles.extend([LOOK_UP, SEARCH, SHARE].map(String::from));
    }
    let area = CGRect::new(
        CGPoint::new(anchor.x.into(), anchor.y.into()),
        CGSize::new(anchor.width.into(), anchor.height.into()),
    );
    let (reply, chosen) = Reply::new();
    let delegate = MenuDelegate::new(Menu { titles: titles.clone(), area, reply: Rc::new(reply) }, mtm);
    let interaction = UIEditMenuInteraction::initWithDelegate(
        UIEditMenuInteraction::alloc(mtm),
        Some(ProtocolObject::from_ref(&*delegate)),
    );
    view.addInteraction(ProtocolObject::from_ref(&*interaction));
    let shown = Shown { view, interaction, _delegate: delegate };
    let middle = CGPoint::new(area.origin.x + area.size.width / 2., area.origin.y);
    let configuration =
        unsafe { UIEditMenuConfiguration::configurationWithIdentifier_sourcePoint(None, middle, mtm) };
    shown.interaction.presentEditMenuWithConfiguration(&configuration);

    let index = chosen.await.unwrap_or(None);
    drop(shown);
    match index.filter(|index| *index >= own).map(|index| titles[index].as_str()) {
        None => return Ok(index),
        Some(LOOK_UP) => {
            let page = UIReferenceLibraryViewController::initWithTerm(
                UIReferenceLibraryViewController::alloc(mtm),
                &NSString::from_str(&text),
            );
            top_controller(mtm)?.presentViewController_animated_completion(&page, true, None);
        }
        Some(SEARCH) => {
            // Opens the search engine chosen in the settings of iOS.
            let allowed = NSCharacterSet::alphanumericCharacterSet();
            if let Some(query) =
                NSString::from_str(&text).stringByAddingPercentEncodingWithAllowedCharacters(&allowed)
            {
                url::open(&format!("x-web-search://?{query}")).await?;
            }
        }
        Some(_) => {
            share(&[ShareItem::Text(text)], Some(anchor)).await?;
        }
    }
    Ok(None)
}

/// The menu on screen for as long as its future lives.
struct Shown {
    view: Retained<UIView>,
    interaction: Retained<UIEditMenuInteraction>,
    /// The interaction does not keep it alive.
    _delegate: Retained<MenuDelegate>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.interaction.dismissMenu();
        self.view.removeInteraction(ProtocolObject::from_ref(&*self.interaction));
    }
}

struct Menu {
    titles: Vec<String>,
    area: CGRect,
    reply: Rc<Reply<Option<usize>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TavcodeEditMenuDelegate"]
    #[ivars = Menu]
    struct MenuDelegate;

    unsafe impl NSObjectProtocol for MenuDelegate {}

    unsafe impl UIEditMenuInteractionDelegate for MenuDelegate {
        #[unsafe(method_id(editMenuInteraction:menuForConfiguration:suggestedActions:))]
        fn menu(
            &self,
            _: &UIEditMenuInteraction,
            _: &UIEditMenuConfiguration,
            _: &NSArray<UIMenuElement>,
        ) -> Option<Retained<UIMenu>> {
            let mtm = self.mtm();
            let entries: Vec<Retained<UIMenuElement>> = self
                .ivars()
                .titles
                .iter()
                .enumerate()
                .map(|(index, title)| {
                    let reply = self.ivars().reply.clone();
                    let chosen = RcBlock::new(move |_| reply.send(Some(index)));
                    let action = unsafe {
                        UIAction::actionWithTitle_image_identifier_handler(
                            &NSString::from_str(title),
                            None,
                            None,
                            RcBlock::as_ptr(&chosen),
                            mtm,
                        )
                    };
                    action.into_super()
                })
                .collect();
            Some(UIMenu::menuWithChildren(&NSArray::from_retained_slice(&entries), mtm))
        }

        #[unsafe(method(editMenuInteraction:targetRectForConfiguration:))]
        fn target(&self, _: &UIEditMenuInteraction, _: &UIEditMenuConfiguration) -> CGRect {
            self.ivars().area
        }

        #[unsafe(method(editMenuInteraction:willDismissMenuForConfiguration:animator:))]
        fn dismissed(
            &self,
            _: &UIEditMenuInteraction,
            _: &UIEditMenuConfiguration,
            animator: &ProtocolObject<dyn UIEditMenuInteractionAnimating>,
        ) {
            // Later than the handler of a chosen entry, whose answer then counts.
            let reply = self.ivars().reply.clone();
            animator.addCompletion(&RcBlock::new(move || reply.send(None)));
        }
    }
);

impl MenuDelegate {
    fn new(menu: Menu, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(menu);
        unsafe { msg_send![super(this), init] }
    }
}

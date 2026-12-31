//! Notifications of macOS. They need the application bundle.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSError, NSObject, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
    UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use qldm_language::t;
use qldm_system::log::note as log;

use crate::notes::{About, Note};

type Clicked = Arc<Mutex<Option<Box<dyn Fn(&str, Option<i64>) + Send>>>>;

const FINISHED: &str = "finished";
const UPDATE: &str = "update";
const OTHER: &str = "other";

/// A notification on its way to the thread that shows it: asking the system can take a moment.
struct Wanted {
    title: String,
    text: String,
    kind: &'static str,
    id: Option<i64>,
    sound: bool,
}

#[derive(Default)]
pub struct Notifier {
    clicked: Clicked,
    send: Option<Sender<Wanted>>,
    /// The center does not keep it.
    _listener: Option<Retained<Listener>>,
}

/// The kind and the download are a part of the identifier, because a click can come long after the notification.
fn identifier(kind: &str, id: Option<i64>, number: u64) -> String {
    format!("{kind}:{}:{number}", id.map(|i| i.to_string()).unwrap_or_default())
}

fn meaning(action: &str, identifier: &str) -> (String, Option<i64>) {
    let mut parts = identifier.split(':');
    let (kind, id) = (parts.next(), parts.next().and_then(|i| i.parse().ok()));
    // SAFETY: a constant of the system.
    let is_click = action == unsafe { UNNotificationDefaultActionIdentifier }.to_string();
    let what = match action {
        _ if is_click && kind == Some(UPDATE) => "about",
        _ if is_click => "show",
        action => action,
    };
    (what.into(), id)
}

define_class!(
    // SAFETY: a plain object without subclasses; it implements no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "QLDMNotificationListener"]
    #[ivars = Clicked]
    struct Listener;

    // SAFETY: nothing is required.
    unsafe impl NSObjectProtocol for Listener {}

    // SAFETY: the signatures are those of the protocol.
    unsafe impl UNUserNotificationCenterDelegate for Listener {
        /// Shows notifications also while a window of this application is in front.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            use UNNotificationPresentationOptions as Show;
            done.call((Show::Banner | Show::List | Show::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let identifier = response.notification().request().identifier();
            let (what, id) = meaning(&response.actionIdentifier().to_string(), &identifier.to_string());
            if let Some(clicked) = &*self.ivars().lock().unwrap_or_else(|e| e.into_inner()) {
                clicked(&what, id);
            }
            done.call(());
        }
    }
);

fn category(name: &str, actions: &[(&str, &str)]) -> Retained<UNNotificationCategory> {
    let actions: Vec<_> = actions
        .iter()
        .map(|(id, label)| {
            UNNotificationAction::actionWithIdentifier_title_options(
                &NSString::from_str(id),
                &NSString::from_str(label),
                UNNotificationActionOptions::empty(),
            )
        })
        .collect();
    UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
        &NSString::from_str(name),
        &NSArray::from_retained_slice(&actions),
        &NSArray::new(),
        UNNotificationCategoryOptions::empty(),
    )
}

fn complain(what: &str, error: *mut NSError) {
    // SAFETY: the system passes a valid error or null.
    if let Some(e) = unsafe { error.as_ref() } {
        log(&format!("{what}: {}", e.localizedDescription()));
    }
}

fn show(center: &UNUserNotificationCenter, wanted: &Wanted, number: u64) {
    // Set each time, because the language can change.
    center.setNotificationCategories(&NSSet::from_retained_slice(&[
        category(FINISHED, &[("open", t!("Open")), ("reveal", t!("Show in folder"))]),
        category(UPDATE, &[("update", t!("Update")), ("about", t!("What's new"))]),
    ]));
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&wanted.title));
    content.setBody(&NSString::from_str(&wanted.text));
    content.setCategoryIdentifier(&NSString::from_str(wanted.kind));
    if wanted.sound {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&identifier(wanted.kind, wanted.id, number)),
        &content,
        None,
    );
    let done = RcBlock::new(|error| complain("notification failed", error));
    center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
}

impl Notifier {
    fn begin(&mut self) -> std::io::Result<Sender<Wanted>> {
        if let Some(send) = &self.send {
            return Ok(send.clone());
        }
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return Err(std::io::Error::other("this program is not part of QLDM.app"));
        }
        let listener = Listener::alloc().set_ivars(self.clicked.clone());
        // SAFETY: the initializer of `NSObject`.
        let listener: Retained<Listener> = unsafe { msg_send![super(listener), init] };
        UNUserNotificationCenter::currentNotificationCenter().setDelegate(Some(ProtocolObject::from_ref(&*listener)));
        self._listener = Some(listener);
        let (send, all) = channel::<Wanted>();
        std::thread::Builder::new().spawn(move || {
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let asked = RcBlock::new(|_: Bool, error| complain("notifications are not allowed", error));
            let options = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound;
            center.requestAuthorizationWithOptions_completionHandler(options, &asked);
            let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            let first = started.unwrap_or_default().as_millis() as u64;
            for (number, wanted) in (first..).zip(all) {
                show(&center, &wanted, number);
            }
        })?;
        self.send = Some(send.clone());
        Ok(send)
    }

    pub fn show(
        &mut self,
        note: &Note,
        sound: bool,
        clicked: impl Fn(&str, Option<i64>) + Send + 'static,
    ) -> std::io::Result<()> {
        *self.clicked.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(clicked));
        let kind = match note.about {
            About::Finished if note.one().is_some() => FINISHED,
            About::Update => UPDATE,
            _ => OTHER,
        };
        let wanted = Wanted {
            title: note.title.clone(),
            text: note.text.clone(),
            kind,
            id: note.one(),
            sound,
        };
        self.begin()?.send(wanted).map_err(std::io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_tells_what_and_which() {
        // SAFETY: a constant of the system.
        let click = unsafe { UNNotificationDefaultActionIdentifier }.to_string();
        let of = |action: &str, kind, id| meaning(action, &identifier(kind, id, 3));
        assert_eq!(of("open", FINISHED, Some(7)), ("open".into(), Some(7)));
        assert_eq!(of(&click, FINISHED, Some(7)), ("show".into(), Some(7)));
        assert_eq!(of(&click, OTHER, None), ("show".into(), None));
        assert_eq!(of(&click, UPDATE, None), ("about".into(), None));
        assert_eq!(of("update", UPDATE, None), ("update".into(), None));
    }
}

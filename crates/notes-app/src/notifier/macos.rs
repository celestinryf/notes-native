use async_channel::Sender;
use block2::{DynBlock, RcBlock};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSBundle, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use super::{Notice, Notifier, Told};

const NOT_AN_APP: &str = "macOS only shows notifications from an app, and Notes was started without its app bundle.";
const OFF: &str = "Notifications from Notes are off in System Settings.";

struct Tell {
    tell: Sender<Told>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = Tell]
    struct Clicks;

    unsafe impl NSObjectProtocol for Clicks {}

    unsafe impl UNUserNotificationCenterDelegate for Clicks {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn responded(&self, _: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
            if &*response.actionIdentifier() == unsafe { UNNotificationDefaultActionIdentifier } {
                let id = response.notification().request().identifier().to_string();
                let _ = self.ivars().tell.try_send(Told::Clicked { id });
            }
            done.call(());
        }

        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn presents(&self, _: &UNUserNotificationCenter, _: &UNNotification, done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,));
        }
    }
);

impl Clicks {
    fn new(tell: Sender<Told>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Tell { tell });
        unsafe { msg_send![super(this), init] }
    }
}

pub struct SystemNotifier {
    tell: Sender<Told>,
    clicks: Option<Retained<Clicks>>,
}

fn reason(err: *mut NSError) -> Option<String> {
    unsafe { err.as_ref() }.map(|err| err.localizedDescription().to_string())
}

fn ask(then: impl Fn(Result<(), String>) + 'static) {
    let answered = RcBlock::new(move |granted: Bool, err: *mut NSError| {
        then(if granted.as_bool() { Ok(()) } else { Err(reason(err).unwrap_or_else(|| OFF.to_owned())) });
    });
    UNUserNotificationCenter::currentNotificationCenter().requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &answered);
}

fn add(notice: &Notice, tell: &Sender<Told>) {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&notice.title));
    content.setBody(&NSString::from_str(&notice.body));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&notice.id), &content, None);
    let (tell, id, at) = (tell.clone(), notice.id.clone(), notice.at);
    let added = RcBlock::new(move |err: *mut NSError| {
        if let Some(reason) = reason(err) {
            let _ = tell.try_send(Told::Refused { id: id.clone(), at, reason });
        }
    });
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, Some(&added));
}

fn show(notice: Notice, tell: Sender<Told>) {
    ask(move |granted| match granted {
        Ok(()) => add(&notice, &tell),
        Err(reason) => {
            let _ = tell.try_send(Told::Refused { id: notice.id.clone(), at: notice.at, reason });
        }
    });
}

impl SystemNotifier {
    pub fn new(tell: Sender<Told>) -> Self {
        let clicks = NSBundle::mainBundle().bundleIdentifier().map(|_| {
            let clicks = Clicks::new(tell.clone());
            UNUserNotificationCenter::currentNotificationCenter().setDelegate(Some(ProtocolObject::from_ref(&*clicks)));
            clicks
        });
        Self { tell, clicks }
    }

    fn apart(&self, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
        std::thread::Builder::new().name("reminder".to_owned()).spawn(move || autoreleasepool(|_| work())).map(|_| ())
    }
}

impl Notifier for SystemNotifier {
    fn prepare(&self) {
        if self.clicks.is_some() {
            let _ = self.apart(|| ask(|_| ()));
        }
    }

    fn show(&self, notice: Notice) {
        let (id, at) = (notice.id.clone(), notice.at);
        if self.clicks.is_none() {
            let _ = self.tell.try_send(Told::Refused { id, at, reason: NOT_AN_APP.to_owned() });
            return;
        }
        let tell = self.tell.clone();
        if let Err(err) = self.apart(move || show(notice, tell)) {
            let _ = self.tell.try_send(Told::Refused { id, at, reason: err.to_string() });
        }
    }
}

use std::rc::Rc;

use async_channel::{Receiver, Sender};
use gpui_kit::{App, Global};

#[cfg(target_os = "macos")]
#[path = "notifier/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "notifier/windows.rs"]
mod platform;
#[cfg(not(any(windows, target_os = "macos")))]
#[path = "notifier/linux.rs"]
mod platform;

pub const APP_NAME: &str = "Notes";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub id: String,
    pub at: i64,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    Clicked { id: String },
    Refused { id: String, at: i64, reason: String },
}

pub trait Notifier {
    fn prepare(&self);
    fn show(&self, notice: Notice);
    fn forget(&self, _id: &str) {}
    fn close(&self) {}
}

pub struct Notifications {
    notifier: Rc<dyn Notifier>,
    told: Receiver<Told>,
}

impl Global for Notifications {}

impl Notifications {
    pub fn install(notifier: Rc<dyn Notifier>, told: Receiver<Told>, cx: &mut App) {
        cx.set_global(Self { notifier, told });
    }

    pub fn told(cx: &App) -> Option<Receiver<Told>> {
        cx.try_global::<Self>().map(|this| this.told.clone())
    }

    pub fn notifier(cx: &App) -> Option<Rc<dyn Notifier>> {
        cx.try_global::<Self>().map(|this| Rc::clone(&this.notifier))
    }
}

pub fn system_notifier(tell: Sender<Told>) -> Rc<dyn Notifier> {
    Rc::new(platform::SystemNotifier::new(tell))
}

pub fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn fill_wide(into: &mut [u16], text: &str) {
    let mut at = 0;
    let mut pair = [0; 2];
    for c in text.chars() {
        let units = c.encode_utf16(&mut pair);
        if at + units.len() >= into.len() {
            break;
        }
        into[at..at + units.len()].copy_from_slice(units);
        at += units.len();
    }
    if let Some(end) = into.get_mut(at) {
        *end = 0;
    }
}

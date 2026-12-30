use gpui_kit::{Context, Window};
use notes_core::crash::CrashNews;

use super::{FileCall, NotesWindow};
use crate::library::{Mode, ReadOnlyReason};
use crate::toast::Action;

pub const CLOSED_UNEXPECTEDLY: &str = "Notes closed unexpectedly last time.";
pub const SHOW_DETAILS: &str = "Show details";

pub fn tells_of_crash(mode: Mode) -> bool {
    mode != Mode::ReadOnly { reason: ReadOnlyReason::OtherCopyRunning }
}

impl NotesWindow {
    pub fn tell_of_crash(&mut self, crashes: CrashNews, window: &Window, cx: &mut Context<Self>) {
        self.crashes = Some(crashes);
        if window.is_window_active() {
            self.notice_crash(cx);
        }
    }

    pub(super) fn notice_crash(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(file) = self.crashes.take().and_then(CrashNews::tell) else { return false };
        let files = self.files.clone();
        let action = Action::new(SHOW_DETAILS, move |_, cx| files(FileCall::Open(file.clone()), cx));
        self.show_toast(CLOSED_UNEXPECTEDLY, Some(action), cx);
        true
    }
}

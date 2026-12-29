use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::library::{Mode, OpenLibrary, ReadOnlyReason, open, write_sample_library};
use notes_app::window::{CLOSED_UNEXPECTEDLY, FileCall, NotesWindow, SHOW_DETAILS, tells_of_crash};
use notes_core::crash::CrashFolder;

const NOW: i64 = 1_797_724_800_000;

struct Started<'a> {
    cx: &'a mut VisualTestContext,
    view: Entity<NotesWindow>,
    opened: Rc<RefCell<Vec<FileCall>>>,
}

fn library() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write_sample_library(dir.path(), NOW).expect("written");
    dir
}

fn start<'a>(cx: &'a mut TestAppContext, dir: &Path) -> Started<'a> {
    let opened: OpenLibrary = open(dir, false);
    let calls: Rc<RefCell<Vec<FileCall>>> = Rc::default();
    let seen = Rc::clone(&calls);
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx).with_file_calls(move |call, _| seen.borrow_mut().push(call)));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    Started { cx, view, opened: calls }
}

impl Started<'_> {
    fn tell(&mut self, dir: &Path) {
        let crashes = CrashFolder::new(dir).unseen();
        self.view.update_in(self.cx, |view, window, cx| view.tell_of_crash(crashes, window, cx));
        self.cx.run_until_parked();
    }

    fn toast(&mut self) -> (Option<String>, Option<String>) {
        self.view.read_with(self.cx, |view, cx| {
            let toast = view.toast().read(cx);
            (toast.message().map(str::to_owned), toast.action_label().map(str::to_owned))
        })
    }
}

fn notice() -> (Option<String>, Option<String>) {
    (Some(CLOSED_UNEXPECTEDLY.to_owned()), Some(SHOW_DETAILS.to_owned()))
}

fn crash(dir: &Path, text: &str) -> PathBuf {
    CrashFolder::new(dir).save(NOW, true, text).expect("saved")
}

#[gpui_kit::test]
fn the_next_start_tells_of_the_crash_and_show_details_opens_its_file(cx: &mut TestAppContext) {
    let dir = library();
    crash(dir.path(), "where it happened");
    let mut app = start(cx, dir.path());
    app.tell(dir.path());
    assert_eq!(app.toast(), notice());
    let button = app.cx.debug_bounds("toast-action").expect("the button").center();
    app.cx.simulate_click(button, Modifiers::none());
    app.cx.run_until_parked();
    let calls = app.opened.borrow().clone();
    let [FileCall::Open(file)] = calls.as_slice() else { panic!("one file opens: {calls:?}") };
    assert_eq!(std::fs::read_to_string(file).expect("the file is there"), "where it happened");
    assert_eq!(app.toast(), (None, None));
}

#[gpui_kit::test]
fn the_start_after_that_and_a_start_with_no_crash_show_nothing(cx: &mut TestAppContext) {
    let dir = library();
    crash(dir.path(), "crash");
    let mut app = start(cx, dir.path());
    app.tell(dir.path());
    assert_eq!(app.toast(), notice());
    app.view.update(app.cx, |view, cx| view.toast().update(cx, |toast, cx| toast.hide(cx)));
    app.tell(dir.path());
    assert_eq!(app.toast(), (None, None), "told once");
}

#[gpui_kit::test]
fn a_window_behind_others_keeps_the_notice_until_it_comes_forward(cx: &mut TestAppContext) {
    let dir = library();
    crash(dir.path(), "crash");
    let mut app = start(cx, dir.path());
    app.cx.deactivate_window();
    app.tell(dir.path());
    assert_eq!(app.toast(), (None, None), "nobody would see it");
    app.cx.update(|window, _| window.activate_window());
    app.cx.run_until_parked();
    assert_eq!(app.toast(), notice());
}

#[test]
fn a_second_copy_leaves_the_notice_to_the_first() {
    assert!(tells_of_crash(Mode::Writable));
    assert!(tells_of_crash(Mode::ReadOnly { reason: ReadOnlyReason::NotesAppRunning }));
    assert!(!tells_of_crash(Mode::ReadOnly { reason: ReadOnlyReason::OtherCopyRunning }));
}

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use gpui_kit::{App, Decorations, Entity, Modifiers, TestAppContext, Tiling, VisualTestContext, Window, px, size};
use notes_app::background::{Background, QUIT_STEPS, QuitStep, Quitting, SystemToggle};
use notes_app::band::{Caption, Os, WindowCall};
use notes_app::hotkey::Registrar;
use notes_app::library::{OpenLibrary, open, open_read_only};
use notes_app::library_dialog::{GithubSource, QUIT_POLL, QUIT_WAIT, VersionWake, version_wake};
use notes_app::window::NotesWindow;
use notes_core::github::{DryMode, GitHubSession};
use notes_core::store::{NoteInput, ScanOpts, Store};
use notes_core::version_timing::DEFAULT_TIMING;
use proptest::prelude::*;
use proptest::strategy::{Strategy, ValueTree};
use proptest::test_runner::{Config, RngSeed, TestRunner};
use serde_json::json;

#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;
#[path = "support/github.rs"]
mod github;

use faulty_disk::{Faults, FaultyDisk};

const START: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;

struct NoKeys;

impl Registrar for NoKeys {
    fn unregister_all(&mut self) {}

    fn register(&mut self, _: &str) -> bool {
        true
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    data: PathBuf,
    home: PathBuf,
    time: Arc<AtomicI64>,
}

impl Fixture {
    fn new(history_on: bool) -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let data = dir.path().join("data");
        let home = dir.path().join("Notes");
        std::fs::create_dir_all(&home).expect("mkdir");
        std::fs::write(home.join("Plan.md"), "plan\n").expect("write");
        std::fs::write(home.join("Private.md"), "private\n").expect("write");
        let mut store = Store::new(&data).load();
        let vault = store.add_home_vault(&home.to_string_lossy()).expect("a home folder").id.clone();
        store.scan_vault(&vault, &ScanOpts::default()).expect("scan");
        store.set_settings(&json!({ "gitEnabled": history_on })).expect("settings");
        Self { _dir: dir, data, home, time: Arc::new(AtomicI64::new(START)) }
    }

    fn sync_with(&self, remote: &str) {
        Store::new(&self.data).load().set_settings(&json!({ "gitRemote": remote })).expect("settings");
    }

    fn clocked(&self, mut opened: OpenLibrary) -> OpenLibrary {
        let store = std::mem::replace(&mut opened.store, Store::new(&self.data));
        let time = Arc::clone(&self.time);
        opened.store = store.with_clock(Arc::new(move || time.load(Ordering::SeqCst)));
        opened
    }

    fn writable(&self) -> OpenLibrary {
        self.clocked(open(&self.data, false))
    }

    fn git_dir(&self) -> String {
        format!("--git-dir={}", self.data.join("history").join(".git").display())
    }

    fn versions(&self) -> usize {
        let out = Command::new("git").args([self.git_dir().as_str(), "rev-list", "--count", "HEAD"]).output().expect("git runs");
        if out.status.success() { String::from_utf8_lossy(&out.stdout).trim().parse().expect("a count") } else { 0 }
    }

    fn saved(&self, name: &str) -> Option<String> {
        let out = Command::new("git").args([self.git_dir().as_str(), "show", &format!("HEAD:{name}")]).output().expect("git runs");
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn id_of(&self, cx: &mut VisualTestContext, window: &Entity<NotesWindow>, name: &str) -> String {
        let path = self.home.join(name).to_string_lossy().into_owned();
        window.read_with(cx, |w, _| w.library().store.find_by_path(&path).map(|n| n.id.clone())).expect("the note")
    }

    fn pass(&self, cx: &mut VisualTestContext, ms: i64) {
        self.time.fetch_add(ms, Ordering::SeqCst);
        cx.executor().advance_clock(Duration::from_millis(u64::try_from(ms).expect("a forward step")));
        cx.run_until_parked();
    }
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    window_with(cx, opened, github::signed_out())
}

fn window_with(cx: &mut TestAppContext, opened: OpenLibrary, session: Arc<GitHubSession>) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    window_built(cx, session, move |window, cx| NotesWindow::new(opened, window, cx))
}

fn window_built(
    cx: &mut TestAppContext,
    session: Arc<GitHubSession>,
    build: impl FnOnce(&mut Window, &mut gpui_kit::Context<NotesWindow>) -> NotesWindow + 'static,
) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(GithubSource(Rc::new(move || Arc::clone(&session))));
        Background::install(Box::new(NoKeys), Rc::new(|_, _: &mut Window, _: &mut App| {}), false, cx);
    });
    let (view, cx) = cx.add_window_view(build);
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    let weak = view.downgrade();
    cx.update(|_, cx| Background::set_view(weak, cx));
    cx.run_until_parked();
    (cx, view)
}

fn type_into(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str, text: &str) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| live.type_text(text, cx));
    window.update(cx, |w, cx| w.note_view().update(cx, |view, cx| view.flush(cx)));
    cx.run_until_parked();
}

fn armed(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<i64> {
    window.read_with(cx, |w, cx| w.library_dialog().read(cx).armed_for())
}

fn quit(cx: &mut VisualTestContext) {
    cx.update(|_, cx| Background::quit(cx));
}

fn quitting(cx: &mut VisualTestContext) -> Quitting {
    cx.update(|_, cx| Background::quitting(cx))
}

fn wait_for_quit(cx: &mut VisualTestContext) {
    for _ in 0..QUIT_WAIT.as_millis().div_ceil(QUIT_POLL.as_millis()) + 1 {
        if quitting(cx) == Quitting::Done {
            return;
        }
        std::thread::sleep(QUIT_POLL);
        cx.executor().advance_clock(QUIT_POLL);
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn one_edit_and_five_quiet_minutes_make_exactly_one_version_with_the_edit(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    let plan = f.id_of(cx, &window, "Plan.md");
    type_into(cx, &window, &plan, " for the trip");
    assert_eq!(armed(cx, &window), Some(START + DEFAULT_TIMING.quiet_ms), "the edit sets the timer for five quiet minutes");
    f.pass(cx, 4 * MINUTE);
    assert_eq!(f.versions(), 0, "four minutes is not quiet enough");
    f.pass(cx, MINUTE);
    assert_eq!(f.versions(), 1);
    assert!(f.saved("Plan.md").is_some_and(|text| text.contains("for the trip")), "{:?}", f.saved("Plan.md"));
    f.pass(cx, 10 * MINUTE);
    assert_eq!(f.versions(), 1, "nothing new, no second version");
    assert_eq!(armed(cx, &window), None);
}

#[gpui_kit::test]
fn an_edit_to_a_note_kept_in_the_library_file_is_in_the_automatic_version(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let data = dir.path().join("data");
    let inside = {
        let mut store = Store::new(&data).load();
        store.set_settings(&json!({ "gitEnabled": true })).expect("settings");
        store.create(NoteInput { title: Some("Inside".to_owned()), body: Some("inside".to_owned()), ..NoteInput::default() }).expect("a note").id.clone()
    };
    let f = Fixture { _dir: dir, home: data.join("no-home"), data, time: Arc::new(AtomicI64::new(START)) };
    let (cx, window) = window_on(cx, f.writable());
    type_into(cx, &window, &inside, " and more");
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), 1);
    assert!(f.saved("notes.json").is_some_and(|text| text.contains(" and more")), "{:?}", f.saved("notes.json"));
}

#[gpui_kit::test]
fn an_edit_typed_while_a_version_is_being_saved_gets_the_next_version(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let data = dir.path().join("data");
    let inside = {
        let mut store = Store::new(&data).load();
        store.set_settings(&json!({ "gitEnabled": true })).expect("settings");
        store.create(NoteInput { title: Some("Inside".to_owned()), body: Some("inside".to_owned()), ..NoteInput::default() }).expect("a note").id.clone()
    };
    let f = Fixture { _dir: dir, home: data.join("no-home"), data, time: Arc::new(AtomicI64::new(START)) };
    let (cx, window) = window_on(cx, f.writable());
    type_into(cx, &window, &inside, " before");
    let d = window.read_with(cx, |w, _| w.library_dialog().clone());
    d.update(cx, |d, cx| d.save_now(cx));
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note is open");
    live.update(cx, |live, cx| live.type_text(" during", cx));
    window.update(cx, |w, cx| w.note_view().update(cx, |view, cx| view.flush(cx)));
    cx.run_until_parked();
    assert_eq!(f.versions(), 1);
    assert!(f.saved("notes.json").is_some_and(|text| !text.contains(" during")), "the save took the library as it was when it started");
    assert!(armed(cx, &window).is_some(), "the edit made during the save waits for its own version");
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), 2);
    assert!(f.saved("notes.json").is_some_and(|text| text.contains(" during")), "{:?}", f.saved("notes.json"));
}

#[gpui_kit::test]
fn an_edit_every_minute_gets_a_version_at_the_thirty_minute_limit(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    let plan = f.id_of(cx, &window, "Plan.md");
    for minute in 0..40 {
        type_into(cx, &window, &plan, &format!(" m{minute}"));
        f.pass(cx, MINUTE);
        let expected = if minute < 29 { 0 } else { 1 };
        assert_eq!(f.versions(), expected, "after minute {minute}");
    }
    assert!(f.saved("Plan.md").is_some_and(|text| text.contains(" m29") && !text.contains(" m30")), "{:?}", f.saved("Plan.md"));
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), 2, "the quiet after the last edit saves the rest");
    assert!(f.saved("Plan.md").is_some_and(|text| text.contains(" m39")));
}

#[gpui_kit::test]
fn no_edit_makes_no_version_and_arms_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    f.pass(cx, 45 * MINUTE);
    assert_eq!(f.versions(), 0);
    assert_eq!(armed(cx, &window), None);
}

#[gpui_kit::test]
fn a_settings_change_arms_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    window.update_in(cx, |w, window, cx| w.toggle_system_setting(SystemToggle::AlwaysOnTop, window, cx));
    cx.run_until_parked();
    assert_eq!(armed(cx, &window), None);
    f.pass(cx, 10 * MINUTE);
    assert_eq!(f.versions(), 0);
}

#[gpui_kit::test]
fn an_edit_made_while_history_is_off_is_not_kept_waiting_once_it_is_turned_on(cx: &mut TestAppContext) {
    let f = Fixture::new(false);
    let (cx, window) = window_on(cx, f.writable());
    let plan = f.id_of(cx, &window, "Plan.md");
    type_into(cx, &window, &plan, " while off");
    assert_eq!(armed(cx, &window), None, "history is off, so nothing waits");
    let d = window.read_with(cx, |w, _| w.library_dialog().clone());
    d.update(cx, |d, cx| d.turn_on(cx));
    cx.run_until_parked();
    let after_on = f.versions();
    f.pass(cx, 10 * MINUTE);
    assert_eq!(f.versions(), after_on, "turning on starts no timer of its own");
    type_into(cx, &window, &plan, " now on");
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), after_on + 1);
    assert!(f.saved("Plan.md").is_some_and(|text| text.contains("while off") && text.contains("now on")));
}

#[gpui_kit::test]
fn turning_history_off_while_a_version_waits_saves_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    let plan = f.id_of(cx, &window, "Plan.md");
    type_into(cx, &window, &plan, " then off");
    assert!(armed(cx, &window).is_some());
    let history = window.read_with(cx, |w, cx| w.library_dialog().read(cx).history());
    history.lock().configure(false, "");
    f.pass(cx, 10 * MINUTE);
    assert_eq!(f.versions(), 0);
    quit(cx);
    assert_eq!(quitting(cx), Quitting::Done, "with history off quit does not wait");
}

#[gpui_kit::test]
fn a_note_kept_out_of_history_is_not_in_the_automatic_version(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    let private = f.id_of(cx, &window, "Private.md");
    let plan = f.id_of(cx, &window, "Plan.md");
    window.update(cx, |w, cx| w.set_keep_out(&private, true, false, cx));
    type_into(cx, &window, &private, " secret");
    type_into(cx, &window, &plan, " shared");
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), 1);
    assert!(f.saved("Plan.md").is_some_and(|text| text.contains("shared")));
    assert_eq!(f.saved("Private.md"), None, "a note kept out of history is not saved");
}

#[gpui_kit::test]
fn a_failed_automatic_version_shows_in_the_history_row_and_the_next_edit_arms_again(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    let plan = f.id_of(cx, &window, "Plan.md");
    let lock = f.data.join("history").join(".git").join("index.lock");
    std::fs::write(&lock, "").expect("a stale git lock");
    type_into(cx, &window, &plan, " blocked");
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), 0);
    let look = window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().cloned()).expect("the history row");
    assert_eq!((look.label.as_str(), look.error), ("History needs attention", true));
    let reason = window.read_with(cx, |w, cx| w.library_dialog().read(cx).status().and_then(|s| s.last_error.clone())).expect("the reason the dialog shows");
    assert!(reason.contains("index.lock"), "{reason}");
    assert_eq!(window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned)), None, "no toast opens by itself");
    assert!(!window.read_with(cx, |w, cx| w.library_dialog().read(cx).is_open()), "no dialog opens by itself");
    assert_eq!(armed(cx, &window), None, "nothing is left armed after the failure");
    std::fs::remove_file(&lock).expect("the lock goes");
    type_into(cx, &window, &plan, " again");
    assert!(armed(cx, &window).is_some(), "the next edit arms the timer again");
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), 1);
    assert!(f.saved("Plan.md").is_some_and(|text| text.contains("blocked") && text.contains("again")));
    let look = window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().cloned()).expect("the history row");
    assert!(!look.error, "{look:?}");
}

#[gpui_kit::test]
fn an_automatic_version_github_refuses_to_take_reads_sign_in_to_sync_and_opens_no_toast(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    f.sync_with("https://github.com/you/notes.git");
    let session = github::session(Some("you"), Arc::new(github::RefusingApi::default()), DryMode::Off);
    let (cx, window) = window_with(cx, f.writable(), session);
    github::point_github_at(&f.data.join("history"), github::refusing_github());
    let plan = f.id_of(cx, &window, "Plan.md");
    type_into(cx, &window, &plan, " to push");
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), 1, "the version is kept on this PC");
    let look = window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().cloned()).expect("the history row");
    assert_eq!((look.label.as_str(), look.error), ("Sign in to sync", true));
    assert_eq!(window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned)), None, "the row says it, no toast");
}

#[gpui_kit::test]
fn quit_saves_the_typed_text_and_a_version_with_it_before_it_quits(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    let plan = f.id_of(cx, &window, "Plan.md");
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| live.type_text(" last words", cx));
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).has_unsaved()));
    quit(cx);
    assert_eq!(quitting(cx), Quitting::Waiting, "quit waits for the version");
    wait_for_quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
    assert_eq!(f.versions(), 1);
    assert!(f.saved("Plan.md").is_some_and(|text| text.contains("last words")), "{:?}", f.saved("Plan.md"));
}

#[gpui_kit::test]
fn quit_waits_for_a_save_already_running_even_with_nothing_new(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    let d = window.read_with(cx, |w, _| w.library_dialog().clone());
    d.update(cx, |d, cx| d.save_now(cx));
    quit(cx);
    assert_eq!(quitting(cx), Quitting::Waiting, "the save in flight is waited for");
    wait_for_quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
    assert_eq!(f.versions(), 1);
}

#[gpui_kit::test]
fn quit_with_nothing_waiting_makes_no_version_and_does_not_wait(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, _window) = window_on(cx, f.writable());
    quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
    cx.run_until_parked();
    assert_eq!(f.versions(), 0);
}

#[gpui_kit::test]
fn quit_gives_up_on_a_git_that_hangs_after_the_limit(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    let plan = f.id_of(cx, &window, "Plan.md");
    type_into(cx, &window, &plan, " stuck");
    let history = window.read_with(cx, |w, cx| w.library_dialog().read(cx).history());
    let held = history.lock();
    quit(cx);
    let polls = QUIT_WAIT.as_millis().div_ceil(QUIT_POLL.as_millis());
    for _ in 1..polls {
        cx.executor().advance_clock(QUIT_POLL);
        cx.run_until_parked();
    }
    assert_eq!(quitting(cx), Quitting::Waiting, "still inside the limit");
    cx.executor().advance_clock(QUIT_POLL);
    cx.run_until_parked();
    assert_eq!(quitting(cx), Quitting::Done, "the limit is reached and quit goes on");
    drop(held);
}

#[gpui_kit::test]
fn pressing_quit_twice_starts_one_flush(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    let plan = f.id_of(cx, &window, "Plan.md");
    type_into(cx, &window, &plan, " first");
    quit(cx);
    for _ in 0..200 {
        if f.versions() == 1 {
            break;
        }
        std::thread::sleep(QUIT_POLL);
    }
    assert_eq!(f.versions(), 1, "the flush saved the first edit");
    assert_eq!(quitting(cx), Quitting::Waiting);
    type_into(cx, &window, &plan, " second");
    quit(cx);
    std::thread::sleep(QUIT_WAIT / 4);
    wait_for_quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
    assert_eq!(f.versions(), 1, "the second Quit started no second flush");
}

#[gpui_kit::test]
fn the_close_button_the_app_draws_on_linux_goes_through_the_quit_steps(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let calls: Rc<RefCell<Vec<WindowCall>>> = Rc::default();
    let record = Rc::clone(&calls);
    let opened = f.writable();
    let (cx, window) = window_built(cx, github::signed_out(), move |window, cx| {
        NotesWindow::new(opened, window, cx).for_os(Os::Linux).with_window_calls(move |call, _| record.borrow_mut().push(call))
    });
    let handle = cx.update(|window, _| window.window_handle());
    cx.simulate_window_decorations_change(handle, Decorations::Client { tiling: Tiling::default() });
    cx.run_until_parked();
    let plan = f.id_of(cx, &window, "Plan.md");
    type_into(cx, &window, &plan, " by the button");
    let close = cx.debug_bounds(Caption::Close.id()).expect("the close button").center();
    cx.simulate_click(close, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(quitting(cx), Quitting::Waiting, "the button starts the quit steps");
    assert!(calls.borrow().is_empty(), "the window stays until they are done");
    wait_for_quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
    assert_eq!(f.versions(), 1);
    assert!(f.saved("Plan.md").is_some_and(|text| text.contains("by the button")));
    cx.simulate_click(close, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(*calls.borrow(), [WindowCall::Close], "once they are done the button closes the window");
}

#[gpui_kit::test]
fn closing_the_window_on_linux_goes_through_the_quit_steps(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.writable());
    let plan = f.id_of(cx, &window, "Plan.md");
    type_into(cx, &window, &plan, " closing");
    assert!(!cx.simulate_close(), "the window waits for the version");
    assert_eq!(quitting(cx), Quitting::Waiting);
    wait_for_quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
    assert_eq!(f.versions(), 1);
    assert!(cx.simulate_close(), "once the steps are done the window closes");
}

#[gpui_kit::test]
fn a_read_only_library_arms_nothing_and_quits_at_once(cx: &mut TestAppContext) {
    let f = Fixture::new(true);
    let (cx, window) = window_on(cx, f.clocked(open_read_only(&f.data)));
    window.update(cx, |w, cx| w.library_dialog().update(cx, |d, cx| d.notes_changed(cx)));
    assert_eq!(armed(cx, &window), None);
    f.pass(cx, 10 * MINUTE);
    assert_eq!(f.versions(), 0);
    quit(cx);
    assert_eq!(quitting(cx), Quitting::Done);
}

#[test]
fn the_quit_steps_save_the_typed_text_before_the_version_and_the_vaults() {
    assert_eq!(QUIT_STEPS, [QuitStep::SaveTyping, QuitStep::SaveVersion, QuitStep::SyncVaults]);
}

#[test]
fn the_timer_sleeps_until_the_due_time_and_saves_once_it_has_come() {
    assert_eq!(version_wake(None, START), VersionWake::Idle);
    assert_eq!(version_wake(Some(START + 1500), START), VersionWake::Sleep { until: START + 1500, wait: Duration::from_millis(1500) });
    assert_eq!(version_wake(Some(START), START), VersionWake::Save);
    assert_eq!(version_wake(Some(START - 1), START), VersionWake::Save);
}

fn commits(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> u64 {
    window.read_with(cx, |w, cx| w.library_dialog().read(cx).status().map_or(0, |s| s.commits))
}

#[gpui_kit::test]
fn for_any_edit_times_the_first_unsaved_edit_waits_at_most_thirty_minutes_for_its_version(cx: &mut TestAppContext) {
    let mut runner = TestRunner::new(Config { rng_seed: RngSeed::Fixed(118), ..Config::default() });
    let gaps = prop::collection::vec(0_i64..=10, 1..12);
    for _ in 0..6 {
        let gaps = gaps.new_tree(&mut runner).expect("a case").current();
        let f = Fixture::new(true);
        let (cx, window) = window_on(cx, f.writable());
        let plan = f.id_of(cx, &window, "Plan.md");
        let (mut first, mut seen, mut minute) = (None::<i64>, commits(cx, &window), 0_i64);
        let step = |cx: &mut VisualTestContext, first: &mut Option<i64>, seen: &mut u64, minute: &mut i64| {
            f.pass(cx, MINUTE);
            *minute += 1;
            let now = commits(cx, &window);
            if now > *seen {
                *seen = now;
                *first = None;
            }
            first.is_none_or(|at| (*minute - at) * MINUTE <= DEFAULT_TIMING.max_wait_ms)
        };
        for (i, gap) in gaps.iter().enumerate() {
            for _ in 0..*gap {
                assert!(step(cx, &mut first, &mut seen, &mut minute), "{gaps:?}: an edit from minute {first:?} still waits at minute {minute}");
            }
            type_into(cx, &window, &plan, &format!(" e{i}"));
            first.get_or_insert(minute);
        }
        for _ in 0..=DEFAULT_TIMING.max_wait_ms / MINUTE {
            assert!(step(cx, &mut first, &mut seen, &mut minute), "{gaps:?}: an edit from minute {first:?} still waits at minute {minute}");
        }
        assert_eq!(first, None, "{gaps:?}: every edit got its version");
        assert!(f.saved("Plan.md").is_some_and(|text| text.contains(&format!(" e{}", gaps.len() - 1))));
    }
}

#[gpui_kit::test]
fn a_save_of_the_library_file_that_fails_keeps_the_edit_waiting_and_says_so(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let data = dir.path().join("data");
    let inside = {
        let mut store = Store::new(&data).load();
        store.set_settings(&json!({ "gitEnabled": true })).expect("settings");
        store.create(NoteInput { title: Some("Inside".to_owned()), body: Some("inside".to_owned()), ..NoteInput::default() }).expect("a note").id.clone()
    };
    let faults = Arc::new(Faults::default());
    let f = Fixture { _dir: dir, home: data.join("no-home"), data, time: Arc::new(AtomicI64::new(START)) };
    let mut opened = open(&f.data, false);
    opened.store = Store::new(&f.data).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults)))).load();
    let (cx, window) = window_on(cx, f.clocked(opened));
    type_into(cx, &window, &inside, " first");
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), 1);
    type_into(cx, &window, &inside, " kept");
    assert!(armed(cx, &window).is_some(), "the edit waits for its version");
    faults.writes.store(true, Ordering::SeqCst);
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), 1, "no version without the edit");
    let look = window.read_with(cx, |w, cx| w.sidebar().read(cx).history_look().cloned()).expect("the history row");
    assert!(look.error, "{look:?}");
    let reason = window.read_with(cx, |w, cx| w.library_dialog().read(cx).status().and_then(|s| s.last_error.clone())).expect("a reason");
    assert!(reason.starts_with("snapshot failed:"), "{reason}");
    assert_eq!(window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned)), None);
    faults.writes.store(false, Ordering::SeqCst);
    type_into(cx, &window, &inside, " more");
    f.pass(cx, DEFAULT_TIMING.quiet_ms);
    assert_eq!(f.versions(), 2);
    assert!(f.saved("notes.json").is_some_and(|text| text.contains(" kept") && text.contains(" more")), "{:?}", f.saved("notes.json"));
}

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::background::QuitStep;
use notes_app::editor::{NoteView, SAVE_PAUSE, SAVE_RETRY, SaveState, conflict_message};
use notes_app::library::{OpenLibrary, open};
use notes_app::live::LiveNote;
use notes_app::window::NotesWindow;
use notes_core::history::stamp_of;
use notes_core::model::Note;
use notes_core::store::{NoteInput, Store};

#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

const NOW: i64 = 1_797_724_800_000;

struct Fixture {
    _dir: tempfile::TempDir,
    data: PathBuf,
    faults: Arc<Faults>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let data = dir.path().join("data");
        let mut store = Store::new(&data).load();
        store.add_home_vault(&dir.path().join("Notes").to_string_lossy()).expect("a notes folder");
        drop(store);
        Self { _dir: dir, data, faults: Arc::default() }
    }

    fn note(&self, title: &str, body: &str) -> String {
        let mut store = Store::new(&self.data).load().with_clock(Arc::new(|| NOW));
        store.create(NoteInput { title: Some(title.into()), body: Some(body.into()), ..NoteInput::default() }).expect("a note").id.clone()
    }

    fn opened(&self) -> OpenLibrary {
        let mut opened = open(&self.data, false);
        opened.store = Store::new(&self.data).with_disk(Arc::new(FaultyDisk(Arc::clone(&self.faults)))).with_clock(Arc::new(|| NOW)).load();
        opened
    }

    fn fail(&self, faults: &[&'static str], on: bool) {
        for fault in faults {
            let flag = match *fault {
                "file writes" => &self.faults.file_writes,
                "writes" => &self.faults.writes,
                "appends" => &self.faults.appends,
                "reads" => &self.faults.byte_reads,
                other => panic!("no fault named {other}"),
            };
            flag.store(on, Ordering::SeqCst);
        }
    }

    fn refuse_new_files(&self, refuse: bool) {
        *self.faults.new_files_before_failure.lock().expect("faults") = refuse.then_some(0);
    }
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn wait(cx: &mut VisualTestContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

fn open_note(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> (Entity<NoteView>, Entity<LiveNote>) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    let live = view.read_with(cx, |v, _| v.live_note().cloned()).expect("the note opens to edit");
    (view, live)
}

fn type_at_end(cx: &mut VisualTestContext, live: &Entity<LiveNote>, text: &str) {
    live.update(cx, |live, cx| {
        let end = live.text().len();
        live.set_selection(end..end, cx);
        live.type_text(text, cx);
    });
    cx.run_until_parked();
}

fn note_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Arc<Note> {
    window.read_with(cx, |w, _| w.library().store.get(id).cloned()).expect("the note")
}

fn file_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> PathBuf {
    PathBuf::from(note_of(cx, window, id).file_path.as_deref().expect("a file"))
}

fn change_outside(path: &Path, text: &str) {
    std::fs::write(path, text).expect("an edit made in another program");
    let file = std::fs::OpenOptions::new().write(true).open(path).expect("open");
    file.set_modified(SystemTime::now() + Duration::from_secs(5)).expect("a newer time");
}

fn copies(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Vec<Arc<Note>> {
    window.read_with(cx, |w, _| w.library().store.library.notes.iter().filter(|n| n.title.contains("(conflict ")).cloned().collect())
}

fn the_copy(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Arc<Note> {
    let all = copies(cx, window);
    assert_eq!(all.len(), 1, "exactly one copy: {:?}", all.iter().map(|n| n.title.clone()).collect::<Vec<_>>());
    Arc::clone(&all[0])
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("the file")
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> (Option<String>, Option<String>) {
    window.read_with(cx, |w, cx| {
        let toast = w.toast().read(cx);
        (toast.message().map(str::to_owned), toast.action_label().map(str::to_owned))
    })
}

fn unsaved(cx: &mut VisualTestContext, view: &Entity<NoteView>) -> bool {
    view.read_with(cx, |v, _| v.has_unsaved())
}

fn quit_now(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) {
    window.update(cx, |w, cx| {
        let _ = w.quit_step(QuitStep::SaveTyping, cx);
    });
    cx.run_until_parked();
}

#[test]
fn the_conflict_message_names_both_notes_and_cuts_long_titles_at_thirty() {
    assert_eq!(conflict_message("Plan", "Plan (conflict 2026-12-25)"), "\"Plan\" changed outside Notes while you were typing. Your text is in \"Plan (conflict 2026-12-25)\".");
    assert_eq!(
        conflict_message("Plan", "Plan (conflict 2026-12-25 14-03)"),
        "\"Plan\" changed outside Notes while you were typing. Your text is in \"Plan (conflict 2026-12-25 14-…\"."
    );
    let long = conflict_message("A title that runs on far past thirty characters", "A title that runs on far past thirty characters (conflict 2026-12-25 14-03)");
    assert!(long.starts_with("\"A title that runs on far past"), "{long}");
    assert!(!long.contains("thirty characters"), "{long}");
}

#[gpui_kit::test]
fn a_conflict_keeps_the_typed_text_in_a_copy_where_notes_app_drops_it(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let (view, live) = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    type_at_end(cx, &live, " and a car");
    change_outside(&path, "Plan\nhotel booked by phone");
    wait(cx, SAVE_PAUSE);
    let copy = the_copy(cx, &window);
    assert_eq!(copy.title, format!("Plan (conflict {})", stamp_of(NOW)));
    assert_eq!(copy.body, "Plan\nflights and a car", "notes-app drops the typed text here; keeping it is the safer choice");
    assert_eq!(read(Path::new(copy.file_path.as_deref().expect("the copy's file"))), "Plan\nflights and a car");
    assert_eq!(note_of(cx, &window, &plan).body, "Plan\nhotel booked by phone");
    assert_eq!(read(&path), "Plan\nhotel booked by phone", "the edit made outside is never overwritten");
    let shown = view.read_with(cx, |v, _| v.live_note().cloned()).expect("the note stays open to edit");
    assert_eq!(shown.read_with(cx, |l, _| l.text().to_owned()), "Plan\nhotel booked by phone", "the version on disk is shown");
    assert!(!unsaved(cx, &view));
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    let (message, action) = toast(cx, &window);
    assert_eq!(message.as_deref(), Some(conflict_message("Plan", &copy.title).as_str()));
    assert_eq!(action.as_deref(), Some("Open"));
    let bounds = cx.debug_bounds("toast-action").expect("the toast's Open button");
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
    let tabs = window.read_with(cx, |w, _| (w.tabs().current().map(str::to_owned), w.tabs().ids().len()));
    assert_eq!(tabs, (Some(copy.id.clone()), 2), "Open shows the copy in a new tab");
    wait(cx, SAVE_RETRY * 2);
    assert_eq!(copies(cx, &window).len(), 1, "no retry makes a second copy");
}

#[gpui_kit::test]
fn a_conflict_on_a_waiting_note_that_is_no_longer_open_keeps_its_text_too(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.note("Plan", "Plan\nflights");
    let other = f.note("Other", "Other\nnothing");
    let (cx, window) = window_on(cx, f.opened());
    let (view, live) = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    f.fail(&["file writes"], true);
    type_at_end(cx, &live, " and a car");
    wait(cx, SAVE_PAUSE);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    open_note(cx, &window, &other);
    assert!(unsaved(cx, &view), "the typed text waits");
    change_outside(&path, "Plan\nhotel booked by phone");
    f.fail(&["file writes"], false);
    wait(cx, SAVE_RETRY);
    let copy = the_copy(cx, &window);
    assert_eq!(copy.body, "Plan\nflights and a car");
    assert_eq!(note_of(cx, &window, &plan).body, "Plan\nhotel booked by phone");
    assert_eq!(read(&path), "Plan\nhotel booked by phone");
    assert!(!unsaved(cx, &view));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned)), Some(other.clone()), "the open note stays open");
    assert_eq!(toast(cx, &window).0.as_deref(), Some(conflict_message("Plan", &copy.title).as_str()));
}

#[gpui_kit::test]
fn a_waiting_note_whose_copy_cannot_be_saved_keeps_its_text_for_the_next_retry(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.note("Plan", "Plan\nflights");
    let other = f.note("Other", "Other\nnothing");
    let (cx, window) = window_on(cx, f.opened());
    let (view, live) = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    f.fail(&["file writes"], true);
    type_at_end(cx, &live, " and a car");
    wait(cx, SAVE_PAUSE);
    open_note(cx, &window, &other);
    change_outside(&path, "Plan\nhotel booked by phone");
    f.fail(&["file writes"], false);
    f.refuse_new_files(true);
    wait(cx, SAVE_RETRY);
    assert!(copies(cx, &window).is_empty());
    assert!(unsaved(cx, &view), "the typed text still waits");
    f.refuse_new_files(false);
    wait(cx, SAVE_RETRY);
    assert_eq!(the_copy(cx, &window).body, "Plan\nflights and a car");
    assert_eq!(read(&path), "Plan\nhotel booked by phone");
    assert!(!unsaved(cx, &view));
}

#[gpui_kit::test]
fn a_copy_that_cannot_be_saved_keeps_the_text_and_the_retry_makes_exactly_one(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let (view, live) = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    type_at_end(cx, &live, " and a car");
    change_outside(&path, "Plan\nhotel booked by phone");
    f.refuse_new_files(true);
    wait(cx, SAVE_PAUSE);
    assert!(copies(cx, &window).is_empty());
    assert!(unsaved(cx, &view), "the typed text is kept");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    assert!(view.read_with(cx, |v, _| v.save_error().map(str::to_owned)).is_some_and(|e| e.starts_with("Could not save: ")));
    assert_eq!(read(&path), "Plan\nhotel booked by phone");
    wait(cx, SAVE_RETRY);
    assert!(copies(cx, &window).is_empty(), "the retry runs again while the disk still refuses");
    assert_eq!(read(&path), "Plan\nhotel booked by phone", "the retry never overwrites the edit made outside");
    f.refuse_new_files(false);
    wait(cx, SAVE_RETRY);
    let copy = the_copy(cx, &window);
    assert_eq!(copy.body, "Plan\nflights and a car");
    assert_eq!(read(&path), "Plan\nhotel booked by phone");
    assert_eq!(note_of(cx, &window, &plan).body, "Plan\nhotel booked by phone");
    assert!(!unsaved(cx, &view));
}

#[gpui_kit::test]
fn a_reread_that_fails_after_the_copy_never_makes_a_second_copy(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let (view, live) = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    type_at_end(cx, &live, " and a car");
    change_outside(&path, "Plan\nhotel booked by phone");
    f.fail(&["reads"], true);
    wait(cx, SAVE_PAUSE);
    assert_eq!(the_copy(cx, &window).body, "Plan\nflights and a car");
    assert!(unsaved(cx, &view), "the text waits until the reread works");
    wait(cx, SAVE_RETRY);
    assert_eq!(copies(cx, &window).len(), 1, "a retry with the reread still failing makes no second copy");
    f.fail(&["reads"], false);
    wait(cx, SAVE_RETRY);
    let copy = the_copy(cx, &window);
    assert_eq!(copy.body, "Plan\nflights and a car");
    assert_eq!(note_of(cx, &window, &plan).body, "Plan\nhotel booked by phone");
    assert!(!unsaved(cx, &view));
}

#[gpui_kit::test]
fn text_typed_after_a_failed_reread_reaches_the_copy_too(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let (view, live) = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    type_at_end(cx, &live, " and a car");
    change_outside(&path, "Plan\nhotel booked by phone");
    f.fail(&["reads"], true);
    wait(cx, SAVE_PAUSE);
    assert_eq!(the_copy(cx, &window).body, "Plan\nflights and a car");
    type_at_end(cx, &live, " and a boat");
    f.fail(&["reads"], false);
    wait(cx, SAVE_PAUSE);
    let copy = the_copy(cx, &window);
    assert_eq!(copy.body, "Plan\nflights and a car and a boat", "the copy holds everything typed");
    assert_eq!(read(Path::new(copy.file_path.as_deref().expect("the copy's file"))), "Plan\nflights and a car and a boat");
    assert_eq!(note_of(cx, &window, &plan).body, "Plan\nhotel booked by phone");
    assert!(!unsaved(cx, &view));
}

#[gpui_kit::test]
fn a_trashed_copy_is_not_reused_for_text_still_waiting(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let (view, live) = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    type_at_end(cx, &live, " and a car");
    change_outside(&path, "Plan\nhotel booked by phone");
    f.fail(&["reads"], true);
    wait(cx, SAVE_PAUSE);
    let first = the_copy(cx, &window);
    window.update_in(cx, |w, window, cx| w.trash_note(&first.id, window, cx));
    cx.run_until_parked();
    assert!(note_of(cx, &window, &first.id).is_trashed());
    f.fail(&["reads"], false);
    wait(cx, SAVE_RETRY);
    let live_copies: Vec<Arc<Note>> = copies(cx, &window).into_iter().filter(|n| !n.is_trashed()).collect();
    assert_eq!(live_copies.len(), 1, "a new copy holds the text");
    assert_eq!(live_copies[0].body, "Plan\nflights and a car");
    assert!(!unsaved(cx, &view));
}

#[gpui_kit::test]
fn a_save_that_fails_for_another_reason_keeps_the_text_and_makes_no_copy(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let (view, live) = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    f.fail(&["file writes"], true);
    type_at_end(cx, &live, " and a car");
    wait(cx, SAVE_PAUSE);
    wait(cx, SAVE_RETRY);
    assert!(copies(cx, &window).is_empty());
    assert!(unsaved(cx, &view));
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    assert_eq!(read(&path), "Plan\nflights");
    f.fail(&["file writes"], false);
    wait(cx, SAVE_RETRY);
    assert_eq!(read(&path), "Plan\nflights and a car");
    assert!(copies(cx, &window).is_empty());
}

#[gpui_kit::test]
fn quit_saves_every_waiting_note_not_only_the_open_one(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.note("Plan", "Plan\nflights");
    let list = f.note("List", "List\neggs");
    let (cx, window) = window_on(cx, f.opened());
    let plan_file = file_of(cx, &window, &plan);
    let list_file = file_of(cx, &window, &list);
    f.fail(&["file writes"], true);
    let (view, live) = open_note(cx, &window, &plan);
    type_at_end(cx, &live, " and a car");
    wait(cx, SAVE_PAUSE);
    let (_, live) = open_note(cx, &window, &list);
    type_at_end(cx, &live, " and milk");
    wait(cx, SAVE_PAUSE);
    assert!(unsaved(cx, &view));
    f.fail(&["file writes"], false);
    quit_now(cx, &window);
    assert_eq!(read(&plan_file), "Plan\nflights and a car", "the note that is no longer open is saved at quit");
    assert_eq!(read(&list_file), "List\neggs and milk");
    assert!(!unsaved(cx, &view));
}

fn two_waiting<'a>(cx: &'a mut TestAppContext, f: &Fixture) -> (&'a mut VisualTestContext, Entity<NotesWindow>, PathBuf, PathBuf) {
    let plan = f.note("Plan", "Plan\nflights");
    let list = f.note("List", "List\neggs");
    let (cx, window) = window_on(cx, f.opened());
    let plan_file = file_of(cx, &window, &plan);
    let list_file = file_of(cx, &window, &list);
    f.fail(&["file writes"], true);
    let (_, live) = open_note(cx, &window, &plan);
    type_at_end(cx, &live, " and a car");
    wait(cx, SAVE_PAUSE);
    let (_, live) = open_note(cx, &window, &list);
    type_at_end(cx, &live, " and milk");
    wait(cx, SAVE_PAUSE);
    f.fail(&["file writes"], false);
    (cx, window, plan_file, list_file)
}

#[gpui_kit::test]
fn closing_the_window_saves_every_waiting_note(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (cx, _window, plan_file, list_file) = two_waiting(cx, &f);
    cx.simulate_close();
    assert_eq!(read(&plan_file), "Plan\nflights and a car");
    assert_eq!(read(&list_file), "List\neggs and milk");
}

#[gpui_kit::test]
fn quitting_the_app_saves_every_waiting_note(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (cx, _window, plan_file, list_file) = two_waiting(cx, &f);
    cx.quit();
    assert_eq!(read(&plan_file), "Plan\nflights and a car");
    assert_eq!(read(&list_file), "List\neggs and milk");
}

#[gpui_kit::test]
fn quitting_right_after_the_outside_change_leaves_both_texts_on_disk(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let (_, live) = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    type_at_end(cx, &live, " and a car");
    change_outside(&path, "Plan\nhotel booked by phone");
    quit_now(cx, &window);
    assert_eq!(read(&path), "Plan\nhotel booked by phone");
    let copy = the_copy(cx, &window);
    assert_eq!(read(Path::new(copy.file_path.as_deref().expect("the copy's file"))), "Plan\nflights and a car");
}

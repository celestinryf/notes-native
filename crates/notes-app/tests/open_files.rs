use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use gpui_kit::{Entity, ExternalPaths, FileDropEvent, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::editor::{SAVE_PAUSE, SAVE_RETRY};
use notes_app::library::{OpenLibrary, open};
use notes_app::open_files::{FOLDER_REASON, LINKED_POLL, NO_VIEW_YET, RELOADED, missing_text};
use notes_app::sidebar::View;
use notes_app::window::{FileCall, NotesWindow};
use notes_core::model::Note;
use notes_core::store::{LinkOpts, Store};

#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

const NOW: i64 = 1_797_724_800_000;
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00,
    0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

struct Fixture {
    dir: tempfile::TempDir,
    data: PathBuf,
    faults: Arc<Faults>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let data = dir.path().join("data");
        drop(Store::new(&data).load());
        Self { dir, data, faults: Arc::default() }
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join("elsewhere").join(name);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
        std::fs::write(&path, bytes).expect("the file");
        path
    }

    fn linked(&self, name: &str, bytes: &[u8]) -> (String, PathBuf) {
        let path = self.file(name, bytes);
        let mut store = Store::new(&self.data).load().with_clock(Arc::new(|| NOW));
        let id = store.link_file(&path.to_string_lossy(), LinkOpts::default()).expect("linked").id.clone();
        (id, path)
    }

    fn opened(&self) -> OpenLibrary {
        let mut opened = open(&self.data, false);
        opened.store = Store::new(&self.data).with_disk(Arc::new(FaultyDisk(Arc::clone(&self.faults)))).with_clock(Arc::new(|| NOW)).load();
        opened
    }
}

type Calls = Rc<RefCell<Vec<FileCall>>>;

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>, Calls) {
    cx.update(gpui_kit::init);
    let calls: Calls = Rc::default();
    let seen = Rc::clone(&calls);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx).with_file_calls(move |call, _| seen.borrow_mut().push(call)));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (cx, view, calls)
}

fn wait(cx: &mut VisualTestContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn secondary(cx: &mut VisualTestContext) -> &'static str {
    cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd" } else { "ctrl" })
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn notes(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Vec<Arc<Note>> {
    window.read_with(cx, |w, _| w.library().store.library.notes.clone())
}

fn note_at(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, path: &Path) -> Option<Arc<Note>> {
    notes(cx, window).into_iter().find(|n| n.file_path.as_deref().map(Path::new) == Some(path))
}

fn current(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned))
}

fn shown_text(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> String {
    window.read_with(cx, |w, cx| {
        let view = w.note_view().read(cx);
        match view.live_note() {
            Some(live) => live.read(cx).text().to_owned(),
            None if view.shows_source() => view.source().read(cx).value().to_string(),
            None => view.body().read(cx).value().to_string(),
        }
    })
}

fn banner(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.note_view().read(cx).banner().map(str::to_owned))
}

fn open_paths(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, paths: Vec<PathBuf>) {
    window.update_in(cx, |w, window, cx| w.open_paths(paths, window, cx));
    cx.run_until_parked();
}

fn change_outside(path: &Path, bytes: &[u8]) {
    std::fs::write(path, bytes).expect("an edit made in another program");
    let file = std::fs::OpenOptions::new().write(true).open(path).expect("open");
    file.set_modified(SystemTime::now() + Duration::from_secs(5)).expect("a newer time");
}

fn drop_at(cx: &mut VisualTestContext, at: gpui_kit::Point<gpui_kit::Pixels>, paths: Vec<PathBuf>) {
    cx.simulate_event(FileDropEvent::Entered { position: at, paths: ExternalPaths(paths.into()) });
    cx.run_until_parked();
    cx.simulate_event(FileDropEvent::Submit { position: at });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn ctrl_o_asks_for_several_files_and_opens_the_one_chosen_without_copying_it(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let todo = f.file("todo.txt", b"milk\r\neggs\r\n");
    let (cx, window, _) = window_on(cx, f.opened());
    let key = secondary(cx);
    keys(cx, &format!("{key}-o"));
    assert!(cx.did_prompt_for_paths(), "the file picker opens");
    let chosen = todo.clone();
    cx.simulate_path_prompt_response(move |options| {
        assert!(options.files && !options.directories && options.multiple, "several files at once");
        Some(vec![chosen])
    });
    cx.run_until_parked();
    let note = note_at(cx, &window, &todo).expect("the file is a note");
    assert_eq!(note.body, "milk\neggs\n");
    assert_eq!(current(cx, &window).as_deref(), Some(note.id.as_str()), "the note opens");
    assert_eq!(toast(cx, &window).as_deref(), Some("Opened 1 file"));
    assert_eq!(std::fs::read(&todo).expect("the file"), b"milk\r\neggs\r\n", "the file stays where it is, as it was");
    assert_eq!(std::fs::read_dir(todo.parent().expect("a folder")).expect("the folder").count(), 1, "nothing is copied beside it");
    window.update_in(cx, |w, window, cx| w.close_tab(0, window, cx));
    cx.run_until_parked();
    assert_eq!(std::fs::read(&todo).expect("the file"), b"milk\r\neggs\r\n", "closing it leaves it byte for byte the same");
}

#[gpui_kit::test]
fn cancelling_the_file_picker_does_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (cx, window, _) = window_on(cx, f.opened());
    let key = secondary(cx);
    keys(cx, &format!("{key}-o"));
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
    assert!(notes(cx, &window).is_empty());
    assert_eq!(toast(cx, &window), None);
}

#[gpui_kit::test]
fn several_files_open_the_first_and_name_each_one_that_could_not_be_opened(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let first = f.file("first.txt", b"one");
    let second = f.file("plan.md", b"# Plan\n");
    let big = f.file("big.log", &vec![b'a'; 5 * 1024 * 1024]);
    let gone = f.dir.path().join("elsewhere").join("gone.txt");
    let folder = f.dir.path().join("Work");
    std::fs::create_dir_all(&folder).expect("a folder");
    let (cx, window, _) = window_on(cx, f.opened());
    open_paths(cx, &window, vec![first.clone(), gone, big, second.clone(), folder]);
    assert_eq!(
        toast(cx, &window).as_deref(),
        Some(format!("Opened 2 files Could not open: gone.txt (ENOENT), big.log (File is larger than 4 MB), Work ({FOLDER_REASON})").as_str())
    );
    assert!(FOLDER_REASON.contains("Settings › Vaults"));
    let opened = note_at(cx, &window, &first).expect("the first file");
    assert!(note_at(cx, &window, &second).is_some());
    assert_eq!(current(cx, &window).as_deref(), Some(opened.id.as_str()), "the first file that opened is shown");
    assert_eq!(notes(cx, &window).len(), 2);
}

#[gpui_kit::test]
fn nothing_opened_says_so_with_the_reason(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let folder = f.dir.path().join("Photos");
    std::fs::create_dir_all(&folder).expect("a folder");
    let (cx, window, _) = window_on(cx, f.opened());
    open_paths(cx, &window, vec![folder]);
    assert_eq!(toast(cx, &window).as_deref(), Some(format!("Nothing opened Could not open: Photos ({FOLDER_REASON})").as_str()));
    assert!(notes(cx, &window).is_empty());
}

#[gpui_kit::test]
fn a_file_already_open_or_in_the_trash_is_the_same_note_again(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (trashed, trashed_path) = f.linked("old.txt", b"old\n");
    Store::new(&f.data).load().trash(&trashed).expect("trashed");
    let (cx, window, _) = window_on(cx, f.opened());
    open_paths(cx, &window, vec![path.clone()]);
    assert_eq!(current(cx, &window).as_deref(), Some(id.as_str()));
    change_outside(&path, b"milk\nbread\n");
    open_paths(cx, &window, vec![path]);
    assert_eq!(notes(cx, &window).iter().filter(|n| n.id == id).count(), 1, "no second note");
    assert_eq!(shown_text(cx, &window), "milk\nbread\n", "opening it again shows the file as it is now");
    window.update_in(cx, |w, _, cx| w.sidebar().update(cx, |s, cx| s.set_view(View::Trash, cx)));
    cx.run_until_parked();
    open_paths(cx, &window, vec![trashed_path]);
    let back = notes(cx, &window).into_iter().find(|n| n.id == trashed).expect("the note");
    assert!(!back.is_trashed(), "it comes out of the trash");
    assert_eq!(window.read_with(cx, |w, cx| w.sidebar().read(cx).view().clone()), View::All, "the Trash view is left");
    assert_eq!(current(cx, &window).as_deref(), Some(trashed.as_str()));
}

#[gpui_kit::test]
fn an_empty_file_one_with_no_ending_and_one_with_an_emoji_name_open(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let empty = f.file("empty.txt", b"");
    let bare = f.file("README", b"read me\n");
    let emoji = f.file("trip \u{1f3d4}.md", b"# Trip\n");
    let (cx, window, _) = window_on(cx, f.opened());
    open_paths(cx, &window, vec![empty.clone(), bare.clone(), emoji.clone()]);
    assert_eq!(toast(cx, &window).as_deref(), Some("Opened 3 files"));
    assert_eq!(note_at(cx, &window, &bare).map(|n| n.body.clone()).as_deref(), Some("read me\n"));
    assert_eq!(note_at(cx, &window, &emoji).map(|n| n.title.clone()).as_deref(), Some("trip \u{1f3d4}.md"));
    assert!(!window.read_with(cx, |w, cx| w.note_view().read(cx).shows_no_view()), "an empty text file is still a text box");
}

#[gpui_kit::test]
fn a_path_longer_than_260_characters_opens(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut name = PathBuf::new();
    for _ in 0..6 {
        name.push("a folder name that is long enough to add up");
    }
    let path = f.file(&name.join("deep.txt").to_string_lossy(), b"far down\n");
    assert!(path.to_string_lossy().len() > 260);
    let (cx, window, _) = window_on(cx, f.opened());
    open_paths(cx, &window, vec![path.clone()]);
    assert_eq!(note_at(cx, &window, &path).map(|n| n.body.clone()).as_deref(), Some("far down\n"));
}

#[gpui_kit::test]
fn a_file_the_port_cannot_show_offers_its_kind_and_the_default_app(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let pdf = f.file("report.pdf", b"%PDF-1.7\n");
    let odd = f.file("notes.txt", b"\xff\xfe\x00not text");
    let (cx, window, calls) = window_on(cx, f.opened());
    for path in [pdf.clone(), odd] {
        open_paths(cx, &window, vec![path]);
        assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).shows_no_view()), "never an empty editor");
        assert!(cx.debug_bounds("no-view").is_some());
    }
    open_paths(cx, &window, vec![pdf.clone()]);
    assert!(cx.debug_bounds("file-row").is_some(), "the file row shows");
    let kind = cx.debug_bounds("file-kind").expect("the kind");
    assert!(kind.size.width > px(0.0));
    assert_eq!(NO_VIEW_YET, "Notes cannot show this kind of file yet.");
    let button = cx.debug_bounds("open-in-default-app").expect("the button");
    cx.simulate_click(button.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(calls.borrow().last(), Some(&FileCall::Open(pdf)));
}

#[gpui_kit::test]
fn a_file_dropped_outside_the_text_or_a_non_picture_dropped_on_it_opens(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (plan, _) = f.linked("plan.md", b"# Plan\n\nflights\n");
    let todo = f.file("todo.txt", b"milk\n");
    let report = f.file("report.pdf", b"%PDF-1.7\n");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let sidebar = cx.debug_bounds("sidebar").expect("the sidebar");
    drop_at(cx, sidebar.center(), vec![todo.clone()]);
    let opened = note_at(cx, &window, &todo).expect("dropped outside the text, it opens");
    assert_eq!(current(cx, &window).as_deref(), Some(opened.id.as_str()));
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let text = cx.debug_bounds("note-body").expect("the note's text");
    drop_at(cx, text.center(), vec![report.clone()]);
    assert!(note_at(cx, &window, &report).is_some(), "a file that is not a picture opens even on the text");
    assert_eq!(std::fs::read_to_string(f.dir.path().join("elsewhere").join("plan.md")).expect("the note's file"), "# Plan\n\nflights\n", "nothing is put in the note");
}

#[gpui_kit::test]
fn the_open_file_is_read_again_every_three_seconds_with_a_toast(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("file-row").is_some(), "a linked file shows its row");
    change_outside(&path, b"milk\neggs\n");
    wait(cx, LINKED_POLL - Duration::from_millis(10));
    assert_eq!(shown_text(cx, &window), "milk\n", "not before three seconds");
    wait(cx, Duration::from_millis(10));
    assert_eq!(shown_text(cx, &window), "milk\neggs\n");
    assert_eq!(toast(cx, &window).as_deref(), Some(RELOADED));
    assert_eq!(std::fs::read(&path).expect("the file"), b"milk\neggs\n", "reading never writes");
}

#[gpui_kit::test]
fn the_open_file_is_read_when_the_window_gets_focus_and_not_while_it_is_hidden(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    cx.deactivate_window();
    change_outside(&path, b"bread\n");
    wait(cx, LINKED_POLL);
    assert_eq!(shown_text(cx, &window), "bread\n", "a window beside another program is still read, as in notes-app");
    cx.simulate_visibility_change(gpui_kit::WindowVisibility::Hidden);
    change_outside(&path, b"tea\n");
    wait(cx, LINKED_POLL * 2);
    assert_eq!(shown_text(cx, &window), "bread\n", "a hidden window is not read again");
    cx.simulate_visibility_change(gpui_kit::WindowVisibility::Visible);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(shown_text(cx, &window), "tea\n", "focus reads it at once");
}

#[gpui_kit::test]
fn a_file_saved_again_with_the_same_text_is_not_announced(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    change_outside(&path, b"milk\n");
    wait(cx, LINKED_POLL);
    assert_eq!(toast(cx, &window), None, "a touched file says nothing");
    let stored = notes(cx, &window).into_iter().find(|n| n.id == id).and_then(|n| n.file_mtime);
    let on_disk = std::fs::metadata(&path).expect("the file").modified().expect("a time").duration_since(SystemTime::UNIX_EPOCH).expect("after 1970").as_millis();
    assert_eq!(stored.map(|t| t as u128), Some(on_disk), "its new time is kept, so a later save does not conflict");
}

#[gpui_kit::test]
fn a_reread_keeps_the_caret_and_the_scroll(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let long: String = (1..=200).map(|n| format!("line {n}\n")).collect();
    let (id, path) = f.linked("log.txt", long.as_bytes());
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    let body = window.read_with(cx, |w, cx| w.note_view().read(cx).body().clone());
    body.update(cx, |b, cx| {
        b.set_selected_range(40..44, cx);
        b.set_scroll_y_f64(-600.0, cx);
    });
    cx.run_until_parked();
    let before = body.read_with(cx, |b, _| b.scroll_y_f64());
    assert!(before < 0.0, "the text is scrolled away from the top: {before}");
    change_outside(&path, format!("{long}line 201\n").as_bytes());
    wait(cx, LINKED_POLL);
    assert!(shown_text(cx, &window).ends_with("line 201\n"));
    assert_eq!(body.read_with(cx, |b, _| b.selected_range()), 40..44, "the caret stays");
    assert_eq!(body.read_with(cx, |b, _| b.scroll_y_f64()), before, "the scroll stays");
}

#[gpui_kit::test]
fn opening_files_saves_the_typing_first_and_clears_the_list_filter(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (plan, plan_path) = f.linked("plan.md", b"Plan\nflights");
    let todo = f.file("todo.txt", b"milk\n");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| {
        let end = live.text().len();
        live.set_selection(end..end, cx);
        live.type_text(" and a car", cx);
    });
    let list = window.read_with(cx, |w, _| w.note_list().clone());
    list.update_in(cx, |l, window, cx| l.search_list(window, cx));
    cx.run_until_parked();
    cx.simulate_input("zzz");
    cx.run_until_parked();
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).has_unsaved()), "the typing still waits to be saved");
    open_paths(cx, &window, vec![todo]);
    assert_eq!(std::fs::read_to_string(&plan_path).expect("the note's file"), "Plan\nflights and a car", "the typing is saved before the file opens");
    assert_eq!(list.read_with(cx, |l, cx| l.filter().read(cx).value().to_string()), "", "the filter is cleared so the new note shows");
}

#[gpui_kit::test]
fn a_picture_and_a_document_dropped_together_on_the_text_go_in_and_open(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (plan, plan_path) = f.linked("plan.md", b"Plan\n");
    let picture = f.file("map.png", PNG);
    let report = f.file("report.pdf", b"%PDF-1.7\n");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let text = cx.debug_bounds("note-body").expect("the note's text");
    drop_at(cx, text.center(), vec![picture, report.clone()]);
    wait(cx, SAVE_PAUSE);
    assert!(std::fs::read_to_string(&plan_path).expect("the note's file").contains("map.png"), "the picture goes into the note");
    let opened = note_at(cx, &window, &report).expect("the document opens");
    assert_eq!(current(cx, &window).as_deref(), Some(opened.id.as_str()));
}

#[gpui_kit::test]
fn a_picture_dropped_on_a_file_the_port_cannot_show_opens_as_a_note(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (pdf, _) = f.linked("report.pdf", b"%PDF-1.7\n");
    let picture = f.file("map.png", PNG);
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&pdf, false, window, cx));
    cx.run_until_parked();
    let panel = cx.debug_bounds("no-view").expect("the panel");
    drop_at(cx, panel.center(), vec![picture.clone()]);
    assert!(note_at(cx, &window, &picture).is_some(), "with no text to take it, the picture opens");
}

#[gpui_kit::test]
fn only_a_linked_file_shows_the_file_row(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let vault = f.dir.path().join("Work");
    std::fs::create_dir_all(&vault).expect("a vault folder");
    std::fs::write(vault.join("plan.md"), "# Plan\n").expect("a vault file");
    let in_vault = {
        let mut store = Store::new(&f.data).load().with_clock(Arc::new(|| NOW));
        let added = store.add_vault(&serde_json::json!({ "path": vault.to_string_lossy(), "name": "Work" })).expect("a vault");
        store.scan_vault(&added.id, &notes_core::store::ScanOpts::default()).expect("scan");
        store.library.notes.iter().find(|n| n.vault_id.is_some()).expect("the vault note").id.clone()
    };
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&in_vault, false, window, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("file-row").is_none(), "the ticket asks for the row on linked files; notes-app also shows it on vault files");
}

#[gpui_kit::test]
fn unsaved_typing_is_never_replaced_and_its_save_makes_a_conflict_copy(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("plan.md", b"Plan\nflights");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    f.faults.file_writes.store(true, Ordering::SeqCst);
    live.update(cx, |live, cx| {
        let end = live.text().len();
        live.set_selection(end..end, cx);
        live.type_text(" and a car", cx);
    });
    cx.run_until_parked();
    wait(cx, SAVE_PAUSE);
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).has_unsaved()), "the save failed and the typing waits");
    change_outside(&path, b"Plan\nhotel booked by phone");
    wait(cx, LINKED_POLL - SAVE_PAUSE);
    assert_eq!(shown_text(cx, &window), "Plan\nflights and a car", "the check at three seconds leaves the typing alone");
    assert_eq!(toast(cx, &window), None);
    f.faults.file_writes.store(false, Ordering::SeqCst);
    wait(cx, SAVE_RETRY);
    let copy = notes(cx, &window).into_iter().find(|n| n.title.contains("(conflict ")).expect("a conflict copy");
    assert_eq!(copy.body, "Plan\nflights and a car");
    assert_eq!(std::fs::read_to_string(&path).expect("the file"), "Plan\nhotel booked by phone");
}

#[gpui_kit::test]
fn a_file_that_goes_away_shows_the_banner_is_not_made_again_and_comes_back(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    std::fs::remove_file(&path).expect("removed");
    wait(cx, LINKED_POLL);
    let expected = missing_text(&path.to_string_lossy());
    assert_eq!(banner(cx, &window).as_deref(), Some(expected.as_str()));
    assert!(cx.debug_bounds("file-banner").is_some());
    assert_eq!(shown_text(cx, &window), "milk\n", "the last view is kept");
    wait(cx, LINKED_POLL * 2);
    assert!(!path.exists(), "the checks never make the file again");
    std::fs::write(&path, b"milk\ntea\n").expect("the file comes back");
    wait(cx, LINKED_POLL);
    assert_eq!(banner(cx, &window), None);
    assert_eq!(shown_text(cx, &window), "milk\ntea\n");
}

#[gpui_kit::test]
fn a_read_only_library_opens_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let todo = f.file("todo.txt", b"milk\n");
    let (cx, window, _) = window_on(cx, notes_app::library::open_read_only(&f.data));
    let facts = window.update_in(cx, |w, window, cx| w.facts(window, cx));
    assert!(!notes_app::commands::commands(&facts).iter().any(|c| c.id == "open-file"));
    open_paths(cx, &window, vec![todo]);
    assert!(notes(cx, &window).is_empty());
}

#[gpui_kit::test]
fn typing_that_starts_while_the_file_is_being_read_is_kept(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("plan.md", b"Plan\nflights");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    change_outside(&path, b"Plan\nhotel booked by phone");
    window.update_in(cx, |w, window, cx| {
        w.check_open_file(window, cx);
        live.update(cx, |live, cx| {
            let end = live.text().len();
            live.set_selection(end..end, cx);
            live.type_text(" and a car", cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(shown_text(cx, &window), "Plan\nflights and a car", "the read that finished after the typing is not shown");
    assert_eq!(toast(cx, &window), None);
}

#[gpui_kit::test]
fn a_markdown_file_that_went_away_is_not_made_again_by_a_title_save(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("plan.md", b"# Plan\n\nflights\n");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&id, false, window, cx));
    cx.run_until_parked();
    std::fs::remove_file(&path).expect("removed");
    wait(cx, LINKED_POLL);
    assert!(banner(cx, &window).is_some());
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    view.update_in(cx, |v, window, cx| v.focus_title(window, cx));
    cx.run_until_parked();
    keys(cx, "end");
    cx.simulate_input(" now");
    cx.run_until_parked();
    wait(cx, SAVE_PAUSE);
    assert!(notes(cx, &window).iter().any(|n| n.id == id && n.title.ends_with(" now")), "the title is saved");
    assert!(!path.exists(), "a save without typing in the text does not make the file again");
}

#[gpui_kit::test]
fn a_read_that_never_came_back_does_not_stop_later_checks_of_that_note(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (other, _) = f.linked("other.md", b"# Other\n");
    let (cx, window, _) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| {
        w.open_note(&id, false, window, cx);
        w.check_open_file(window, cx);
        w.open_note(&other, false, window, cx);
    });
    window.update_in(cx, |w, window, cx| {
        w.check_open_file(window, cx);
        w.open_note(&id, false, window, cx);
    });
    cx.run_until_parked();
    change_outside(&path, b"milk\nbread\n");
    wait(cx, LINKED_POLL);
    assert_eq!(shown_text(cx, &window), "milk\nbread\n", "the note is read again after coming back to it");
}

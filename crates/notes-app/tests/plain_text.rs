use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use gpui_kit::base::input::TextareaState;
use gpui_kit::{Entity, TestAppContext, VisualTestContext, px, size};
use notes_app::background::QuitStep;
use notes_app::editor::{NoteView, PLAIN_PLACEHOLDER, SAVE_PAUSE, SAVE_RETRY, SaveState};
use notes_app::library::{OpenLibrary, open, open_read_only};
use notes_app::window::NotesWindow;
use notes_core::model::Note;
use notes_core::store::{LinkOpts, NoteInput, ScanOpts, Store};
use serde_json::json;

#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

const NOW: i64 = 1_797_724_800_000;
const BOM: &[u8] = b"\xEF\xBB\xBF";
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

    fn with<T>(&self, change: impl FnOnce(&mut Store) -> T) -> T {
        let mut store = Store::new(&self.data).load().with_clock(Arc::new(|| NOW));
        change(&mut store)
    }

    fn outside(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join("elsewhere").join(name);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
        std::fs::write(&path, bytes).expect("the file");
        path
    }

    fn linked(&self, name: &str, bytes: &[u8]) -> (String, PathBuf) {
        let path = self.outside(name, bytes);
        let id = self.with(|store| store.link_file(&path.to_string_lossy(), LinkOpts { title: None, tags: None, folder_id: None }).expect("a linked file").id.clone());
        (id, path)
    }

    fn in_folder(&self, folder: &str, name: &str, bytes: &[u8], add: impl FnOnce(&mut Store, &Path) -> String) -> (String, PathBuf) {
        let dir = self.dir.path().join(folder);
        std::fs::create_dir_all(&dir).expect("the folder");
        let path = dir.join(name);
        std::fs::write(&path, bytes).expect("the file");
        let id = self.with(|store| {
            let vault = add(store, &dir);
            store.scan_vault(&vault, &ScanOpts::default()).expect("scan");
            let found = store.library.notes.iter().find(|n| n.file_path.as_deref().is_some_and(|p| Path::new(p) == path)).map(|n| n.id.clone());
            found.unwrap_or_else(|| {
                panic!("the scanned file {}: {:?}", path.display(), store.library.notes.iter().map(|n| (n.file_path.clone(), n.file_kind.clone())).collect::<Vec<_>>())
            })
        });
        (id, path)
    }

    fn home(&self, name: &str, bytes: &[u8]) -> (String, PathBuf) {
        self.in_folder("Notes", name, bytes, |store, dir| store.add_home_vault(&dir.to_string_lossy()).expect("a notes folder").id)
    }

    fn vault(&self, name: &str, bytes: &[u8]) -> (String, PathBuf) {
        self.in_folder("Work", name, bytes, |store, dir| store.add_vault(&json!({ "path": dir.to_string_lossy(), "name": "Work" })).expect("a vault").id)
    }

    fn markdown(&self, title: &str, body: &str) -> String {
        self.with(|store| store.create(NoteInput { title: Some(title.into()), body: Some(body.into()), ..NoteInput::default() }).expect("a note").id.clone())
    }

    fn opened(&self) -> OpenLibrary {
        let mut opened = open(&self.data, false);
        opened.store = Store::new(&self.data).with_disk(Arc::new(FaultyDisk(Arc::clone(&self.faults)))).with_clock(Arc::new(|| NOW)).load();
        opened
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

fn open_text(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> (Entity<NoteView>, Entity<TextareaState>) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    view.update_in(cx, |v, window, cx| v.focus_body(window, cx));
    cx.run_until_parked();
    let body = view.read_with(cx, |v, _| v.body().clone());
    (view, body)
}

fn type_at(cx: &mut VisualTestContext, body: &Entity<TextareaState>, at: usize, text: &str) {
    body.update(cx, |body, cx| body.set_selected_range(at..at, cx));
    cx.run_until_parked();
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn secondary(cx: &mut VisualTestContext) -> &'static str {
    cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd" } else { "ctrl" })
}

fn shown(cx: &mut VisualTestContext, body: &Entity<TextareaState>) -> String {
    body.read_with(cx, |b, _| b.value().to_string())
}

fn bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).expect("the file")
}

fn note_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Arc<Note> {
    window.read_with(cx, |w, _| w.library().store.get(id).cloned()).expect("the note")
}

fn saves(cx: &mut VisualTestContext, view: &Entity<NoteView>) {
    wait(cx, SAVE_PAUSE);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
}

#[gpui_kit::test]
fn typing_in_a_linked_txt_writes_exactly_the_typed_text_and_nothing_else(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"buy milk\nfeed the cat\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    assert!(view.read_with(cx, |v, _| v.is_editable() && !v.shows_source()), "the plain text box, open for writing");
    type_at(cx, &body, "buy milk".len(), " and eggs");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saving, "a key starts the save wait");
    saves(cx, &view);
    assert_eq!(bytes(&path), b"buy milk and eggs\nfeed the cat\n");
    assert_eq!(note_of(cx, &window, &id).body, "buy milk and eggs\nfeed the cat\n");
    let reopened = Store::new(&f.data).load();
    assert_eq!(reopened.get(&id).map(|n| n.body.clone()).as_deref(), Some("buy milk and eggs\nfeed the cat\n"), "the save reached the library");
}

#[gpui_kit::test]
fn a_home_folder_txt_and_a_vault_txt_are_written_in_place(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (home, home_path) = f.home("list.txt", b"eggs\n");
    let (work, work_path) = f.vault("plan.txt", b"call Ana\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &home);
    type_at(cx, &body, 4, " and milk");
    saves(cx, &view);
    assert_eq!(bytes(&home_path), b"eggs and milk\n");
    let (view, body) = open_text(cx, &window, &work);
    type_at(cx, &body, 0, "Today: ");
    saves(cx, &view);
    assert_eq!(bytes(&work_path), b"Today: call Ana\n");
    assert_eq!(note_of(cx, &window, &work).file_path.as_deref().map(Path::new), Some(work_path.as_path()), "the file keeps its name");
}

#[gpui_kit::test]
fn a_linked_log_and_an_empty_file_take_typing(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (log, log_path) = f.linked("build.log", b"started\n");
    let (empty, empty_path) = f.linked("empty.txt", b"");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &log);
    type_at(cx, &body, "started\n".len(), "done\n");
    saves(cx, &view);
    assert_eq!(bytes(&log_path), b"started\ndone\n");
    let (view, body) = open_text(cx, &window, &empty);
    assert_eq!(shown(cx, &body), "");
    type_at(cx, &body, 0, "first words");
    saves(cx, &view);
    assert_eq!(bytes(&empty_path), b"first words");
}

#[gpui_kit::test]
fn a_crlf_file_keeps_crlf_on_every_line_and_on_a_new_one(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("notepad.txt", b"one\r\ntwo\r\nthree\r\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    assert_eq!(shown(cx, &body), "one\ntwo\nthree\n", "the box shows plain line breaks");
    type_at(cx, &body, 3, "!");
    keys(cx, "enter");
    cx.simulate_input("one and a half");
    cx.run_until_parked();
    saves(cx, &view);
    assert_eq!(bytes(&path), b"one!\r\none and a half\r\ntwo\r\nthree\r\n");
}

#[gpui_kit::test]
fn a_byte_order_mark_and_a_missing_last_newline_stay_as_they_were(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let with_bom = [BOM, b"milk\nbread"].concat();
    let (id, path) = f.linked("shop.txt", &with_bom);
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    assert_eq!(shown(cx, &body), "milk\nbread", "the mark is not shown");
    type_at(cx, &body, 4, "s");
    saves(cx, &view);
    assert_eq!(bytes(&path), [BOM, b"milks\nbread"].concat(), "the mark is kept and no newline is added");
}

#[gpui_kit::test]
fn a_file_with_mixed_line_endings_comes_back_with_its_main_one_as_markdown_does(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (text, text_path) = f.linked("mixed.txt", b"a\r\nb\nc\r\n");
    let (markdown, markdown_path) = f.linked("mixed.md", b"a\r\nb\nc\r\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &text);
    type_at(cx, &body, 1, "!");
    saves(cx, &view);
    assert_eq!(bytes(&text_path), b"a!\r\nb\r\nc\r\n", "today's store writes one ending for the whole file");
    window.update_in(cx, |w, window, cx| w.open_note(&markdown, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    let restored = view.update_in(cx, |v, window, cx| v.restore_text("a!\nb\nc\n", window, cx));
    assert_eq!(restored, Some(true));
    assert_eq!(bytes(&markdown_path), b"a!\r\nb\r\nc\r\n", "a Markdown file is written the same way");
}

#[gpui_kit::test]
fn switching_between_a_markdown_note_and_a_text_note_keeps_each_ones_typing(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.markdown("Plan", "Plan\nflights");
    let (text, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    let live = view.read_with(cx, |v, _| v.live_note().cloned()).expect("the Markdown note opens to edit");
    live.update(cx, |live, cx| {
        let end = live.text().len();
        live.set_selection(end..end, cx);
        live.type_text(" and a car", cx);
    });
    cx.run_until_parked();
    let (_, body) = open_text(cx, &window, &text);
    assert_eq!(note_of(cx, &window, &plan).body, "Plan\nflights and a car", "leaving the Markdown note saves it");
    assert_eq!(shown(cx, &body), "milk\n");
    type_at(cx, &body, 4, " and eggs");
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    assert_eq!(bytes(&path), b"milk and eggs\n", "leaving the text note saves it");
    assert_eq!(view.read_with(cx, |v, cx| v.text_now(cx)), "Plan\nflights and a car");
    let (_, body) = open_text(cx, &window, &text);
    assert_eq!(shown(cx, &body), "milk and eggs\n");
}

#[gpui_kit::test]
fn undo_never_reaches_into_the_note_shown_before(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (first, first_path) = f.linked("first.txt", b"one");
    let (second, second_path) = f.linked("second.txt", b"two");
    let (cx, window) = window_on(cx, f.opened());
    let (_, body) = open_text(cx, &window, &first);
    type_at(cx, &body, 3, " plus");
    let (view, body) = open_text(cx, &window, &second);
    let key = secondary(cx);
    keys(cx, &format!("{key}-z"));
    assert_eq!(shown(cx, &body), "two", "nothing to undo in this note");
    wait(cx, SAVE_PAUSE);
    assert_eq!(bytes(&second_path), b"two");
    assert_eq!(bytes(&first_path), b"one plus");
    type_at(cx, &body, 3, "!");
    keys(cx, &format!("{key}-z"));
    assert_eq!(shown(cx, &body), "two", "undo takes back this note's own typing");
    saves(cx, &view);
    assert_eq!(bytes(&second_path), b"two");
}

#[gpui_kit::test]
fn a_failed_save_keeps_the_text_shows_the_error_and_tries_again(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    f.faults.file_writes.store(true, Ordering::SeqCst);
    type_at(cx, &body, 4, " and eggs");
    wait(cx, SAVE_PAUSE);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    let error = view.read_with(cx, |v, _| v.save_error().map(str::to_owned)).expect("the error is shown");
    assert_eq!(error, "Could not save: EPERM: locked. Retrying.");
    assert_eq!(shown(cx, &body), "milk and eggs\n", "the text is kept");
    assert_eq!(bytes(&path), b"milk\n");
    f.faults.file_writes.store(false, Ordering::SeqCst);
    wait(cx, SAVE_RETRY);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    assert_eq!(bytes(&path), b"milk and eggs\n");
}

#[gpui_kit::test]
fn a_file_marked_read_only_on_disk_keeps_the_text_and_says_why(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("locked.txt", b"milk\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    let original = std::fs::metadata(&path).expect("the file").permissions();
    let mut marked = original.clone();
    marked.set_readonly(true);
    std::fs::set_permissions(&path, marked).expect("marked read only");
    let ignores_the_mark = std::fs::OpenOptions::new().append(true).open(&path).is_ok();
    f.faults.file_writes.store(ignores_the_mark, Ordering::SeqCst);
    type_at(cx, &body, 4, "!");
    wait(cx, SAVE_PAUSE);
    let error = view.read_with(cx, |v, _| v.save_error().map(str::to_owned)).expect("the error is shown");
    assert!(error.starts_with("Could not save: ") && error.ends_with(". Retrying."), "{error}");
    assert!(cx.debug_bounds("status-error").is_some(), "the status line shows it");
    assert!(view.read_with(cx, |v, _| v.has_unsaved()));
    assert_eq!(shown(cx, &body), "milk!\n");
    assert_eq!(bytes(&path), b"milk\n");
    std::fs::set_permissions(&path, original).expect("the mark is taken off");
    f.faults.file_writes.store(false, Ordering::SeqCst);
    wait(cx, SAVE_RETRY);
    assert_eq!(bytes(&path), b"milk!\n", "once the file can be written the retry saves it");
}

#[gpui_kit::test]
fn a_file_changed_outside_keeps_the_typing_in_a_copy_and_its_own_text(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    type_at(cx, &body, 4, " and eggs");
    std::fs::write(&path, b"bread\n").expect("an edit made in another program");
    std::fs::OpenOptions::new().write(true).open(&path).expect("open").set_modified(SystemTime::now() + Duration::from_secs(5)).expect("a newer time");
    wait(cx, SAVE_PAUSE);
    assert_eq!(bytes(&path), b"bread\n", "the edit made outside is never overwritten");
    let copies: Vec<Arc<Note>> = window.read_with(cx, |w, _| w.library().store.library.notes.iter().filter(|n| n.title.contains("(conflict ")).cloned().collect());
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].body, "milk and eggs\n", "the typing is kept in the copy");
    assert!(!view.read_with(cx, |v, _| v.has_unsaved()));
    assert_eq!(shown(cx, &body), "bread\n", "the version on disk is shown");
}

#[gpui_kit::test]
fn typing_that_waits_is_saved_at_quit(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    f.faults.file_writes.store(true, Ordering::SeqCst);
    type_at(cx, &body, 4, " and eggs");
    wait(cx, SAVE_PAUSE);
    assert!(view.read_with(cx, |v, _| v.has_unsaved()));
    f.faults.file_writes.store(false, Ordering::SeqCst);
    window.update(cx, |w, cx| {
        let _ = w.quit_step(QuitStep::SaveTyping, cx);
    });
    cx.run_until_parked();
    assert_eq!(bytes(&path), b"milk and eggs\n");
    assert!(!view.read_with(cx, |v, _| v.has_unsaved()));
}

#[gpui_kit::test]
fn typing_still_in_its_save_wait_is_saved_at_quit(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    type_at(cx, &body, 4, " and eggs");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saving);
    window.update(cx, |w, cx| {
        let _ = w.quit_step(QuitStep::SaveTyping, cx);
    });
    cx.run_until_parked();
    assert_eq!(bytes(&path), b"milk and eggs\n");
}

#[gpui_kit::test]
fn a_failed_save_waits_while_another_note_is_open_and_comes_back_with_its_text(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let plan = f.markdown("Plan", "Plan\nflights");
    let (text, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &text);
    f.faults.file_writes.store(true, Ordering::SeqCst);
    type_at(cx, &body, 4, " and eggs");
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    assert_eq!(bytes(&path), b"milk\n");
    let (_, body) = open_text(cx, &window, &text);
    assert_eq!(shown(cx, &body), "milk and eggs\n", "the waiting text comes back");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    f.faults.file_writes.store(false, Ordering::SeqCst);
    wait(cx, SAVE_RETRY);
    assert_eq!(bytes(&path), b"milk and eggs\n");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
}

#[gpui_kit::test]
fn tab_and_enter_work_on_lists_as_in_notes_app(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"- milk");
    let (tea, tea_path) = f.linked("tea.txt", b" - tea\tgreen");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    body.update(cx, |body, cx| body.set_selected_range(6..6, cx));
    cx.run_until_parked();
    keys(cx, "enter");
    cx.simulate_input("eggs");
    cx.run_until_parked();
    assert_eq!(shown(cx, &body), "- milk\n- eggs", "Enter continues the list");
    body.update(cx, |body, cx| body.set_selected_range(7..7, cx));
    cx.run_until_parked();
    keys(cx, "tab");
    assert_eq!(shown(cx, &body), "- milk\n  - eggs", "Tab puts two spaces");
    keys(cx, "shift-tab");
    assert_eq!(shown(cx, &body), "- milk\n- eggs", "Shift+Tab takes them back");
    body.update(cx, |body, cx| body.set_selected_range(9..13, cx));
    cx.run_until_parked();
    keys(cx, "tab");
    assert_eq!(shown(cx, &body), "- milk\n-   ", "Tab puts two spaces in place of the selection");
    saves(cx, &view);
    assert_eq!(bytes(&path), b"- milk\n-   ");
    let (view, body) = open_text(cx, &window, &tea);
    body.update(cx, |body, cx| body.set_selected_range(3..3, cx));
    cx.run_until_parked();
    keys(cx, "shift-tab");
    assert_eq!(shown(cx, &body), "- tea\tgreen", "Shift+Tab takes a one-space indent back");
    saves(cx, &view);
    assert_eq!(bytes(&tea_path), b"- tea\tgreen");
}

#[gpui_kit::test]
fn an_empty_text_file_shows_notes_apps_hint_only_while_it_can_be_written(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (empty, _) = f.linked("empty.txt", b"");
    let (table, _) = f.linked("prices.csv", b"");
    let (cx, window) = window_on(cx, f.opened());
    let (_, body) = open_text(cx, &window, &empty);
    assert_eq!(body.read_with(cx, |b, _| b.presentation().placeholder().to_string()), PLAIN_PLACEHOLDER);
    assert_eq!(PLAIN_PLACEHOLDER, "Plain text.");
    let (_, body) = open_text(cx, &window, &table);
    assert_eq!(body.read_with(cx, |b, _| b.presentation().placeholder().to_string()), "", "a table takes no writing");
}

#[gpui_kit::test]
fn the_formatting_keys_leave_a_text_note_as_it_is(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    body.update(cx, |body, cx| body.set_selected_range(0..4, cx));
    cx.run_until_parked();
    let key = secondary(cx);
    for chord in ["b", "i", "k"] {
        keys(cx, &format!("{key}-{chord}"));
    }
    assert_eq!(shown(cx, &body), "milk\n");
    let picture = f.outside("cat.png", PNG);
    let folder: Vec<PathBuf> = std::fs::read_dir(path.parent().expect("a folder")).expect("the folder").map(|e| e.expect("an entry").path()).collect();
    let inserted = view.update_in(cx, |v, window, cx| v.insert_picture(notes_core::attachments::PictureSource::File(picture), None, window, cx));
    assert!(!inserted, "no pictures in a text note");
    wait(cx, SAVE_PAUSE);
    assert_eq!(bytes(&path), b"milk\n");
    let after: Vec<PathBuf> = std::fs::read_dir(path.parent().expect("a folder")).expect("the folder").map(|e| e.expect("an entry").path()).collect();
    assert_eq!(after.len(), folder.len(), "no attachment is written beside the file");
}

#[gpui_kit::test]
fn a_trashed_text_note_and_a_table_stay_read_only(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (gone, _) = f.linked("gone.txt", b"old\n");
    let (table, table_path) = f.linked("prices.csv", b"item,price\nmilk,2\n");
    f.with(|store| store.trash(&gone).expect("trashed"));
    let (cx, window) = window_on(cx, f.opened());
    for id in [&gone, &table] {
        let (view, body) = open_text(cx, &window, id);
        assert!(!view.read_with(cx, |v, _| v.is_editable()), "{id} stays read only");
        let before = shown(cx, &body);
        cx.simulate_input("x");
        cx.run_until_parked();
        assert_eq!(shown(cx, &body), before, "{id} takes no typing");
    }
    wait(cx, SAVE_PAUSE);
    assert_eq!(bytes(&table_path), b"item,price\nmilk,2\n");
}

#[gpui_kit::test]
fn a_read_only_library_shows_a_text_note_without_writing_it(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window) = window_on(cx, open_read_only(&f.data));
    let (view, body) = open_text(cx, &window, &id);
    assert!(!view.read_with(cx, |v, _| v.is_editable()));
    assert_eq!(shown(cx, &body), "milk\n");
    cx.simulate_input("x");
    cx.run_until_parked();
    wait(cx, SAVE_PAUSE);
    assert_eq!(shown(cx, &body), "milk\n", "the box takes no typing");
    assert_eq!(bytes(&path), b"milk\n");
}

#[gpui_kit::test]
fn a_restored_version_goes_through_the_text_box_and_can_be_undone(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let (id, path) = f.linked("todo.txt", b"milk\n");
    let (cx, window) = window_on(cx, f.opened());
    let (view, body) = open_text(cx, &window, &id);
    let restored = view.update_in(cx, |v, window, cx| v.restore_text("bread\n", window, cx));
    assert_eq!(restored, Some(true));
    assert_eq!(shown(cx, &body), "bread\n");
    assert_eq!(bytes(&path), b"bread\n");
    let key = secondary(cx);
    keys(cx, &format!("{key}-z"));
    assert_eq!(shown(cx, &body), "milk\n", "the restore can be undone");
}

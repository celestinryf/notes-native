use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui_kit::base::input::EditorState;
use gpui_kit::{Entity, Focusable as _, TestAppContext, VisualTestContext, px, size};
use notes_app::editor::{NoteView, SAVE_PAUSE, SAVE_RETRY, SaveState};
use notes_app::library::{OpenLibrary, open};
use notes_app::window::NotesWindow;
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;
#[path = "support/libraries.rs"]
mod libraries;

use faulty_disk::{Faults, FaultyDisk};
use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;

fn note(id: &str, title: &str, body: &str) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE })
}

fn file(id: &str, path: &str, body: &str) -> Value {
    let mut n = note(id, path, body);
    n["filePath"] = json!(path);
    n["fileKind"] = json!("text");
    n
}

fn library(notes: Vec<Value>) -> Value {
    json!({ "schemaVersion": 1, "settings": { "editorMode": "source" }, "folders": [], "vaults": [], "notes": notes })
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn faulty(dir: &Path, faults: &Arc<Faults>) -> OpenLibrary {
    let mut opened = open(dir, false);
    opened.store = Store::new(dir).with_disk(Arc::new(FaultyDisk(Arc::clone(faults)))).with_clock(Arc::new(|| NOW)).load();
    opened
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn start(cx: &mut TestAppContext, notes: Vec<Value>) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(notes));
    let opened = writable(dir.path());
    let (cx, window) = window_on(cx, opened);
    (cx, window, dir)
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> (Entity<NoteView>, Entity<EditorState>) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    let source = view.read_with(cx, |v, _| v.source().clone());
    source.update_in(cx, |source, window, cx| source.focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
    (view, source)
}

fn put_caret(cx: &mut VisualTestContext, source: &Entity<EditorState>, range: std::ops::Range<usize>) {
    source.update(cx, |source, cx| source.set_selected_range(range, cx));
    cx.run_until_parked();
}

fn text(cx: &mut VisualTestContext, source: &Entity<EditorState>) -> String {
    source.read_with(cx, |s, _| s.value().to_string())
}

fn stored(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> String {
    window.read_with(cx, |w, _| w.library().store.get(id).map(|n| n.body.clone()).unwrap_or_default())
}

fn secondary(cx: &mut VisualTestContext) -> &'static str {
    cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd" } else { "ctrl" })
}

fn type_keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn wait(cx: &mut VisualTestContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_markdown_note_opens_in_the_source_editor_with_line_numbers_and_can_be_typed_in(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "hello")]);
    let (view, source) = show(cx, &window, "n1");
    assert!(view.read_with(cx, |v, _| v.shows_source() && v.is_editable()));
    assert!(source.read_with(cx, |s, _| s.is_editable()));
    put_caret(cx, &source, 5..5);
    cx.simulate_input(" world");
    cx.run_until_parked();
    assert_eq!(text(cx, &source), "hello world");
}

#[gpui_kit::test]
fn enter_on_a_task_line_starts_an_open_task(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "- [ ] task")]);
    let (_, source) = show(cx, &window, "n1");
    put_caret(cx, &source, 10..10);
    type_keys(cx, "enter");
    assert_eq!(text(cx, &source), "- [ ] task\n- [ ] ");
    type_keys(cx, "enter");
    assert_eq!(text(cx, &source), "- [ ] task\n", "enter on the empty task clears its marker");
}

#[gpui_kit::test]
fn enter_on_a_plain_line_is_the_editors_own(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "plain")]);
    let (_, source) = show(cx, &window, "n1");
    put_caret(cx, &source, 5..5);
    type_keys(cx, "enter");
    assert_eq!(text(cx, &source), "plain\n");
}

#[gpui_kit::test]
fn the_wrap_keys_wrap_and_unwrap_a_selection(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "say hello now")]);
    let (_, source) = show(cx, &window, "n1");
    let key = secondary(cx);
    put_caret(cx, &source, 4..9);
    type_keys(cx, &format!("{key}-b"));
    assert_eq!(text(cx, &source), "say **hello** now");
    assert_eq!(source.read_with(cx, |s, _| s.selected_range()), 6..11);
    type_keys(cx, &format!("{key}-b"));
    assert_eq!(text(cx, &source), "say hello now");
    type_keys(cx, &format!("{key}-i"));
    assert_eq!(text(cx, &source), "say _hello_ now");
    put_caret(cx, &source, 0..3);
    type_keys(cx, &format!("{key}-k"));
    assert_eq!(text(cx, &source), "[say](url) _hello_ now");
}

#[gpui_kit::test]
fn tab_puts_two_spaces_and_shift_tab_takes_them_back(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "line\n\tdeep")]);
    let (_, source) = show(cx, &window, "n1");
    put_caret(cx, &source, 0..0);
    type_keys(cx, "tab");
    assert_eq!(text(cx, &source), "  line\n\tdeep");
    type_keys(cx, "shift-tab");
    assert_eq!(text(cx, &source), "line\n\tdeep");
    put_caret(cx, &source, 7..7);
    type_keys(cx, "shift-tab");
    assert_eq!(text(cx, &source), "line\ndeep");
}

#[gpui_kit::test]
fn a_code_file_keeps_its_text_from_the_wrap_and_list_keys(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let path = dir.path().join("trail.js");
    std::fs::write(&path, "- x").expect("the file");
    let path = path.to_string_lossy().into_owned();
    write(dir.path(), &library(vec![file("n-js", &path, "- x")]));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let (view, source) = show(cx, &window, "n-js");
    assert!(view.read_with(cx, |v, _| v.shows_source()));
    let key = secondary(cx);
    put_caret(cx, &source, 2..3);
    type_keys(cx, &format!("{key}-b"));
    assert_eq!(text(cx, &source), "- x");
    put_caret(cx, &source, 3..3);
    type_keys(cx, "enter");
    assert_eq!(text(cx, &source), "- x\n", "no list in a code file");
    assert_eq!(view.read_with(cx, |v, _| v.status()).map(|s| s.count), Some("1 line".to_owned()), "a code file counts lines as notes-app does");
}

#[gpui_kit::test]
fn the_status_line_follows_the_caret(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "ab\nc日😀d")]);
    let (view, source) = show(cx, &window, "n1");
    let at = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.position(cx));
    assert_eq!(at(cx).as_deref(), Some("Ln 1, Col 1"));
    type_keys(cx, "down");
    assert_eq!(at(cx).as_deref(), Some("Ln 2, Col 1"));
    put_caret(cx, &source, "ab\nc日😀".len().."ab\nc日😀".len());
    assert_eq!(at(cx).as_deref(), Some("Ln 2, Col 5"));
}

#[gpui_kit::test]
fn an_edit_saves_350_ms_after_the_last_key(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx, vec![note("n1", "One", "hello")]);
    let (view, source) = show(cx, &window, "n1");
    put_caret(cx, &source, 5..5);
    cx.simulate_input("!");
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saving);
    wait(cx, SAVE_PAUSE - Duration::from_millis(1));
    cx.simulate_input("!");
    cx.run_until_parked();
    wait(cx, SAVE_PAUSE - Duration::from_millis(1));
    assert_eq!(stored(cx, &window, "n1"), "hello", "each key restarts the wait");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saving);
    wait(cx, Duration::from_millis(1));
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    assert_eq!(stored(cx, &window, "n1"), "hello!!");
    let reopened = Store::new(dir.path()).load();
    assert_eq!(reopened.get("n1").map(|n| n.body.as_str()), Some("hello!!"), "the save reached the disk");
    let words = view.read_with(cx, |v, _| v.status()).map(|s| s.count);
    assert_eq!(words, Some("1 word".to_owned()));
}

#[gpui_kit::test]
fn switching_notes_saves_the_pending_edit(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "first"), note("n2", "Two", "second")]);
    let (_, source) = show(cx, &window, "n1");
    put_caret(cx, &source, 5..5);
    cx.simulate_input(" draft");
    cx.run_until_parked();
    show(cx, &window, "n2");
    assert_eq!(stored(cx, &window, "n1"), "first draft");
    assert_eq!(text(cx, &source), "second");
}

#[gpui_kit::test]
fn a_failed_save_keeps_the_text_shows_the_error_and_tries_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n1", "One", "hello")]));
    let faults = Arc::new(Faults::default());
    let (cx, window) = window_on(cx, faulty(dir.path(), &faults));
    let (view, source) = show(cx, &window, "n1");
    faults.writes.store(true, Ordering::SeqCst);
    faults.appends.store(true, Ordering::SeqCst);
    put_caret(cx, &source, 5..5);
    cx.simulate_input("!");
    cx.run_until_parked();
    wait(cx, SAVE_PAUSE);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    let error = view.read_with(cx, |v, _| v.save_error().map(str::to_owned)).expect("the store's error is shown");
    assert!(error.starts_with("Could not save: ") && error.ends_with(". Retrying."), "{error}");
    assert!(cx.debug_bounds("status-error").is_some());
    assert_eq!(text(cx, &source), "hello!");
    assert_eq!(stored(cx, &window, "n1"), "hello");
    faults.writes.store(false, Ordering::SeqCst);
    faults.appends.store(false, Ordering::SeqCst);
    wait(cx, SAVE_RETRY);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    assert_eq!(view.read_with(cx, |v, _| v.save_error().map(str::to_owned)), None);
    assert_eq!(stored(cx, &window, "n1"), "hello!");
}

#[gpui_kit::test]
fn a_failed_edit_comes_back_when_its_note_is_opened_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n1", "One", "hello"), note("n2", "Two", "second")]));
    let faults = Arc::new(Faults::default());
    let (cx, window) = window_on(cx, faulty(dir.path(), &faults));
    let (view, source) = show(cx, &window, "n1");
    faults.writes.store(true, Ordering::SeqCst);
    faults.appends.store(true, Ordering::SeqCst);
    put_caret(cx, &source, 5..5);
    cx.simulate_input("!");
    cx.run_until_parked();
    show(cx, &window, "n2");
    assert_eq!(stored(cx, &window, "n1"), "hello");
    show(cx, &window, "n1");
    assert_eq!(text(cx, &source), "hello!", "the unsaved text is back");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    faults.writes.store(false, Ordering::SeqCst);
    faults.appends.store(false, Ordering::SeqCst);
    wait(cx, SAVE_RETRY);
    assert_eq!(stored(cx, &window, "n1"), "hello!");
    assert!(!view.read_with(cx, |v, _| v.has_unsaved()));
}

#[gpui_kit::test]
fn nothing_saves_in_a_read_only_library(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let path = dir.path().join("one.js").to_string_lossy().into_owned();
    std::fs::write(&path, "hello").expect("the file");
    write(dir.path(), &library(vec![file("n1", &path, "hello"), note("n2", "Two", "hello")]));
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW));
    let (view, source) = show(cx, &window, "n1");
    let refused = |cx: &mut VisualTestContext| window.read_with(cx, |w, _| w.library().disk.as_ref().map(|d| d.refused()).unwrap_or_default());
    let before = refused(cx);
    assert!(!view.read_with(cx, |v, _| v.is_editable()));
    put_caret(cx, &source, 5..5);
    cx.simulate_input("!");
    type_keys(cx, "enter tab");
    wait(cx, SAVE_PAUSE + SAVE_RETRY);
    assert_eq!(text(cx, &source), "hello");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    assert_eq!(refused(cx), before, "typing tried no write");
    let (view, _) = show(cx, &window, "n2");
    assert!(view.read_with(cx, |v, _| v.shows_rendered() && !v.is_editable()));
    cx.simulate_input("!");
    type_keys(cx, "enter tab backspace");
    wait(cx, SAVE_PAUSE + SAVE_RETRY);
    assert_eq!(stored(cx, &window, "n2"), "hello");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    assert_eq!(refused(cx), before, "typing in the rendered view tried no write");
}

#[gpui_kit::test]
fn a_trashed_note_is_read_only(cx: &mut TestAppContext) {
    let mut trashed = note("n1", "One", "hello");
    trashed["trashedAt"] = json!(NOW - MINUTE);
    let (cx, window, _dir) = start(cx, vec![trashed]);
    let (view, _) = show(cx, &window, "n1");
    assert!(view.read_with(cx, |v, _| v.shows_source() && !v.is_editable()));
}

#[gpui_kit::test]
fn the_front_matter_lines_and_only_those_are_dimmed(cx: &mut TestAppContext) {
    let body = "---\ntags:\n  - work\n---\n## Goals\n";
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", body), note("n2", "Two", "## No front\n---\na: b\n---\n")]);
    let (view, source) = show(cx, &window, "n1");
    assert_eq!(view.read_with(cx, |v, cx| v.front_matter_ranges(cx)), vec![0.."---\ntags:\n  - work\n---".len()]);
    put_caret(cx, &source, 0..0);
    type_keys(cx, "delete");
    assert_eq!(view.read_with(cx, |v, cx| v.front_matter_ranges(cx)), Vec::<std::ops::Range<usize>>::new(), "a broken fence is no front matter");
    show(cx, &window, "n2");
    assert_eq!(view.read_with(cx, |v, cx| v.front_matter_ranges(cx)), Vec::<std::ops::Range<usize>>::new());
}

#[gpui_kit::test]
fn a_text_file_stays_in_the_plain_text_box(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let path = dir.path().join("todo.txt").to_string_lossy().into_owned();
    std::fs::write(&path, "milk").expect("the file");
    write(dir.path(), &library(vec![file("n-txt", &path, "milk")]));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let (view, _) = show(cx, &window, "n-txt");
    assert!(view.read_with(cx, |v, _| !v.shows_source() && v.is_editable()), "the plain text box, open for writing");
    assert_eq!(view.read_with(cx, |v, cx| (v.body().read(cx).value().to_string(), v.position(cx))), ("milk".to_owned(), None));
}

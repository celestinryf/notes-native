use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::editor::{NoteView, PLAIN_TEXT_SWITCH, SAVE_PAUSE, SaveState, VIEWER_ONLY_SWITCH};
use notes_app::library::{LIBRARY_FILE, OpenLibrary, open};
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
const BODY: &str = "# Plan\n\nShip the **sync** rewrite.\n\n- one\n- two\n";

fn note(id: &str, title: &str, body: &str) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE })
}

fn file(id: &str, path: &str, body: &str, kind: &str) -> Value {
    let mut n = note(id, path, body);
    n["filePath"] = json!(path);
    n["fileKind"] = json!(kind);
    n
}

fn library(notes: Vec<Value>) -> Value {
    json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes })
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
    let (cx, window) = window_on(cx, writable(dir.path()));
    (cx, window, dir)
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Entity<NoteView> {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    view.update_in(cx, |v, window, cx| v.focus_body(window, cx));
    cx.run_until_parked();
    view
}

fn ctrl_e(cx: &mut VisualTestContext) {
    let key = cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd" } else { "ctrl" });
    cx.simulate_keystrokes(&format!("{key}-e"));
    cx.run_until_parked();
}

fn put_caret(cx: &mut VisualTestContext, view: &Entity<NoteView>, range: Range<usize>) {
    let (live, source) = view.read_with(cx, |v, _| (v.live_note().cloned(), v.source().clone()));
    match live {
        Some(live) => live.update(cx, |live, cx| live.set_selection(range, cx)),
        None => source.update(cx, |source, cx| source.set_selected_range(range, cx)),
    }
    cx.run_until_parked();
}

fn caret(cx: &mut VisualTestContext, view: &Entity<NoteView>) -> Range<usize> {
    view.read_with(cx, |v, cx| v.selection(cx))
}

fn mode(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> String {
    window.read_with(cx, |w, _| w.library().store.settings().editor_mode.clone())
}

fn in_source(cx: &mut VisualTestContext, view: &Entity<NoteView>) -> bool {
    view.read_with(cx, |v, _| {
        let source = v.shows_source() && v.shows_markdown_source();
        assert_eq!(source, !v.shows_rendered(), "one view at a time");
        source
    })
}

fn body_text(cx: &mut VisualTestContext, view: &Entity<NoteView>) -> String {
    view.read_with(cx, |v, cx| match v.live_note() {
        Some(live) => live.read(cx).text().to_owned(),
        None if v.shows_source() => v.source().read(cx).value().to_string(),
        None => v.body().read(cx).value().to_string(),
    })
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn stored(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> String {
    window.read_with(cx, |w, _| w.library().store.get(id).map(|n| n.body.clone()).unwrap_or_default())
}

#[gpui_kit::test]
fn ctrl_e_switches_and_switches_back_with_the_caret_on_the_same_byte(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx, vec![note("n1", "One", BODY), note("n2", "Two", "## Other\n\ntext")]);
    let view = show(cx, &window, "n1");
    assert!(!in_source(cx, &view), "a Markdown note opens rendered");
    let at = BODY.find("sync").expect("the word") + 2;
    put_caret(cx, &view, at..at);
    ctrl_e(cx);
    assert!(in_source(cx, &view));
    assert_eq!(caret(cx, &view), at..at);
    assert_eq!(mode(cx, &window), "source");
    assert_eq!(Store::new(dir.path()).load().settings().editor_mode, "source", "the choice reached the disk");
    ctrl_e(cx);
    assert!(!in_source(cx, &view));
    assert_eq!(caret(cx, &view), at..at);
    assert_eq!(mode(cx, &window), "rendered");
    ctrl_e(cx);
    let next = show(cx, &window, "n2");
    assert!(in_source(cx, &next), "the next Markdown note opens in the saved mode");
    assert_eq!(body_text(cx, &next), "## Other\n\ntext");
}

#[gpui_kit::test]
fn the_band_button_switches_and_shows_pressed_while_the_source_shows(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", BODY)]);
    let view = show(cx, &window, "n1");
    let button = cx.debug_bounds("source-button").expect("the source button is drawn");
    let band = cx.debug_bounds("band").expect("the band");
    assert_eq!((button.top(), button.size.height), (band.top() + px(6.0), px(27.0)), "a rounded button 6px down in the band's top row");
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(in_source(cx, &view));
    assert_eq!(mode(cx, &window), "source");
    let pressed = window.read_with(cx, |w, cx| w.note_view().read(cx).shows_markdown_source());
    assert!(pressed);
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(!in_source(cx, &view));
}

#[gpui_kit::test]
fn a_pending_edit_is_saved_before_the_switch(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "hello")]);
    let view = show(cx, &window, "n1");
    put_caret(cx, &view, 5..5);
    cx.simulate_input(" world");
    cx.run_until_parked();
    assert_eq!(stored(cx, &window, "n1"), "hello", "still inside the save pause");
    ctrl_e(cx);
    assert_eq!(stored(cx, &window, "n1"), "hello world");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    assert_eq!(body_text(cx, &view), "hello world");
    assert_eq!(caret(cx, &view), 11..11);
}

#[gpui_kit::test]
fn a_failed_save_at_the_switch_keeps_the_text_and_shows_the_error(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n1", "One", "hello")]));
    let faults = Arc::new(Faults::default());
    let (cx, window) = window_on(cx, faulty(dir.path(), &faults));
    let view = show(cx, &window, "n1");
    faults.writes.store(true, Ordering::SeqCst);
    faults.appends.store(true, Ordering::SeqCst);
    put_caret(cx, &view, 5..5);
    cx.simulate_input("!");
    cx.run_until_parked();
    ctrl_e(cx);
    assert!(in_source(cx, &view), "the view switches though the setting could not be saved");
    assert_eq!(body_text(cx, &view), "hello!");
    assert_eq!(stored(cx, &window, "n1"), "hello");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    let error = view.read_with(cx, |v, _| v.save_error().map(str::to_owned)).expect("the error shows");
    assert!(error.starts_with("Could not save: "), "{error}");
    assert!(cx.debug_bounds("status-error").is_some());
    faults.writes.store(false, Ordering::SeqCst);
    faults.appends.store(false, Ordering::SeqCst);
    cx.executor().advance_clock(notes_app::editor::SAVE_RETRY);
    cx.run_until_parked();
    assert_eq!(stored(cx, &window, "n1"), "hello!");
}

#[gpui_kit::test]
fn ctrl_e_on_a_code_or_text_file_says_why_and_changes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let js = dir.path().join("trail.js").to_string_lossy().into_owned();
    let txt = dir.path().join("todo.txt").to_string_lossy().into_owned();
    std::fs::write(&js, "- x").expect("the code file");
    std::fs::write(&txt, "milk").expect("the text file");
    write(dir.path(), &library(vec![file("n-js", &js, "- x", "text"), file("n-txt", &txt, "milk", "text")]));
    let (cx, window) = window_on(cx, writable(dir.path()));
    for (id, text) in [("n-js", "- x"), ("n-txt", "milk")] {
        let view = show(cx, &window, id);
        let before = view.read_with(cx, |v, _| (v.shows_source(), v.shows_rendered()));
        assert!(cx.debug_bounds("source-button").is_none(), "{id}: no button where there is nothing to switch to");
        ctrl_e(cx);
        assert_eq!(toast(cx, &window).as_deref(), Some(PLAIN_TEXT_SWITCH), "{id}");
        assert!(cx.debug_bounds("toast").is_some());
        assert_eq!(view.read_with(cx, |v, _| (v.shows_source(), v.shows_rendered())), before, "{id}");
        assert_eq!(body_text(cx, &view), text);
        assert_eq!(mode(cx, &window), "rendered", "{id}: no setting is saved");
    }
}

#[gpui_kit::test]
fn ctrl_e_on_a_file_shown_as_it_is_says_so_and_changes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let pdf = dir.path().join("paper.pdf").to_string_lossy().into_owned();
    std::fs::write(&pdf, "%PDF-1.4").expect("the file");
    write(dir.path(), &library(vec![file("n-pdf", &pdf, "Extracted words", "pdf")]));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let view = show(cx, &window, "n-pdf");
    let before = view.read_with(cx, |v, _| (v.shows_source(), v.shows_rendered()));
    ctrl_e(cx);
    assert_eq!(toast(cx, &window).as_deref(), Some(VIEWER_ONLY_SWITCH));
    assert_eq!(view.read_with(cx, |v, _| (v.shows_source(), v.shows_rendered())), before);
    assert_eq!(mode(cx, &window), "rendered");
}

#[gpui_kit::test]
fn in_a_read_only_library_ctrl_e_switches_the_view_and_saves_no_setting(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n1", "One", BODY), note("n2", "Two", "## Other")]));
    let before = std::fs::read(dir.path().join(LIBRARY_FILE)).expect("the library file");
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW));
    let view = show(cx, &window, "n1");
    assert!(!in_source(cx, &view));
    ctrl_e(cx);
    assert!(in_source(cx, &view));
    assert!(view.read_with(cx, |v, _| !v.is_editable()));
    let next = show(cx, &window, "n2");
    assert!(in_source(cx, &next), "the choice holds while the window is open");
    ctrl_e(cx);
    assert!(!in_source(cx, &next));
    assert_eq!(mode(cx, &window), "rendered");
    assert_eq!(std::fs::read(dir.path().join(LIBRARY_FILE)).expect("the library file"), before, "nothing is written");
}

#[gpui_kit::test]
fn unlike_notes_app_the_rendered_view_never_warns_or_rewrites_formatting_it_cannot_show(cx: &mut TestAppContext) {
    let body = "* star bullet\n\n1) paren list\n\n<div>raw html</div>\n\nTrailing spaces  \nand __bold__ the other way\n";
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", body)]);
    let view = show(cx, &window, "n1");
    ctrl_e(cx);
    assert!(in_source(cx, &view));
    ctrl_e(cx);
    assert!(!in_source(cx, &view), "no forced fallback to the source");
    assert_eq!(toast(cx, &window), None, "no heads-up warning");
    cx.executor().advance_clock(SAVE_PAUSE * 2);
    cx.run_until_parked();
    assert_eq!(body_text(cx, &view), body);
    assert_eq!(stored(cx, &window, "n1"), body, "the note is never rewritten");
}

#[gpui_kit::test]
fn the_switch_keeps_the_caret_text_on_screen_in_a_long_note(cx: &mut TestAppContext) {
    let body = (0..300).map(|n| format!("Paragraph {n} of the long note.")).collect::<Vec<_>>().join("\n\n");
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", &body)]);
    let view = show(cx, &window, "n1");
    let at = body.find("Paragraph 250 ").expect("the paragraph") + 3;
    put_caret(cx, &view, at..at);
    ctrl_e(cx);
    let line = body[..at].matches('\n').count();
    let rows = view.read_with(cx, |v, cx| v.source().read(cx).visible_row_range()).expect("the source is laid out");
    assert!(rows.contains(&line), "line {line} is on screen in {rows:?}");
    ctrl_e(cx);
    let note_body = cx.debug_bounds("note-body").expect("the body");
    let row = cx.debug_bounds("rendered-row-250").expect("the caret's paragraph is drawn");
    assert!(row.top() >= note_body.top() && row.bottom() <= note_body.bottom(), "{row:?} inside {note_body:?}");
}

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use gpui_kit::{ClipboardItem, Entity, TestAppContext, VisualTestContext, px, size};
use notes_app::editor::{NoteView, SAVE_PAUSE, SAVE_RETRY, SaveState};
use notes_app::library::{LIBRARY_FILE, OpenLibrary, open};
use notes_app::live::{LiveNote, rows_for};
use notes_app::window::NotesWindow;
use notes_core::markdown::parse;
use notes_core::source_edit::Edit;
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

fn library(notes: Vec<Value>, settings: Value) -> Value {
    json!({ "schemaVersion": 1, "settings": settings, "folders": [], "vaults": [], "notes": notes })
}

fn writable(dir: &std::path::Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn faulty(dir: &std::path::Path, faults: &Arc<Faults>) -> OpenLibrary {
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
    write(dir.path(), &library(notes, json!({})));
    let (cx, window) = window_on(cx, writable(dir.path()));
    (cx, window, dir)
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> (Entity<NoteView>, Entity<LiveNote>) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    let live = view.read_with(cx, |v, _| v.live_note().cloned()).expect("a writable Markdown note opens rendered");
    live.update_in(cx, |live, window, cx| live.focus(window, cx));
    cx.run_until_parked();
    (view, live)
}

fn put_caret(cx: &mut VisualTestContext, live: &Entity<LiveNote>, range: Range<usize>) {
    live.update(cx, |live, cx| live.set_selection(range, cx));
    cx.run_until_parked();
}

fn text(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> String {
    live.read_with(cx, |l, _| l.text().to_owned())
}

fn caret(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> Range<usize> {
    live.read_with(cx, |l, _| l.selection())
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

fn type_text(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn wait(cx: &mut VisualTestContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

fn edited(cx: &mut TestAppContext, body: &str, at: Range<usize>, keys: &str) -> (String, Range<usize>) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", body)]);
    let (_, live) = show(cx, &window, "n1");
    put_caret(cx, &live, at);
    type_keys(cx, keys);
    (text(cx, &live), caret(cx, &live))
}

#[gpui_kit::test]
fn a_writable_markdown_note_opens_in_the_rendered_view(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "# Title\n\nSome **bold** text")]);
    let (view, live) = show(cx, &window, "n1");
    assert!(view.read_with(cx, |v, _| v.shows_rendered() && !v.shows_source() && v.is_editable()));
    assert_eq!(text(cx, &live), "# Title\n\nSome **bold** text");
}

#[gpui_kit::test]
fn the_source_editor_mode_keeps_markdown_notes_in_the_source_editor(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n1", "One", "# Title")], json!({ "editorMode": "source" })));
    let (cx, window) = window_on(cx, writable(dir.path()));
    window.update_in(cx, |w, window, cx| w.open_note("n1", false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    assert!(view.read_with(cx, |v, _| v.shows_source() && v.live_note().is_none()));
}

#[gpui_kit::test]
fn typing_into_a_paragraph_saves_the_exact_text_350_ms_after_the_last_key(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx, vec![note("n1", "One", "Some **bold** text")]);
    let (view, live) = show(cx, &window, "n1");
    put_caret(cx, &live, 9..9);
    type_text(cx, "er");
    assert_eq!(text(cx, &live), "Some **boerld** text");
    assert_eq!(caret(cx, &live), 11..11);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saving);
    wait(cx, SAVE_PAUSE - Duration::from_millis(1));
    assert_eq!(stored(cx, &window, "n1"), "Some **bold** text");
    wait(cx, Duration::from_millis(1));
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    assert_eq!(stored(cx, &window, "n1"), "Some **boerld** text");
    let reopened = Store::new(dir.path()).load();
    assert_eq!(reopened.get("n1").map(|n| n.body.as_str()), Some("Some **boerld** text"), "the save reached the disk byte for byte");
}

#[gpui_kit::test]
fn enter_starts_a_paragraph(cx: &mut TestAppContext) {
    assert_eq!(edited(cx, "one two", 3..3, "enter"), ("one\n\n two".to_owned(), 5..5));
}

#[gpui_kit::test]
fn enter_in_a_list_item_continues_the_list(cx: &mut TestAppContext) {
    assert_eq!(edited(cx, "- [x] a", 7..7, "enter"), ("- [x] a\n- [ ] ".to_owned(), 14..14));
}

#[gpui_kit::test]
fn enter_in_an_empty_list_item_ends_the_list(cx: &mut TestAppContext) {
    assert_eq!(edited(cx, "- a\n- ", 6..6, "enter"), ("- a\n".to_owned(), 4..4));
}

#[gpui_kit::test]
fn enter_in_a_code_block_breaks_the_line(cx: &mut TestAppContext) {
    assert_eq!(edited(cx, "```\nx\n```", 5..5, "enter"), ("```\nx\n\n```".to_owned(), 6..6));
}

#[gpui_kit::test]
fn shift_enter_writes_a_line_break(cx: &mut TestAppContext) {
    assert_eq!(edited(cx, "ab", 1..1, "shift-enter"), ("a\\\nb".to_owned(), 3..3));
}

#[gpui_kit::test]
fn backspace_at_the_start_of_a_block_joins_it_to_the_one_above(cx: &mut TestAppContext) {
    assert_eq!(edited(cx, "first\n\nsecond", 7..7, "backspace"), ("firstsecond".to_owned(), 5..5));
}

#[gpui_kit::test]
fn backspace_at_an_items_text_takes_its_marker_away(cx: &mut TestAppContext) {
    assert_eq!(edited(cx, "- a\n- b", 6..6, "backspace"), ("- a\nb".to_owned(), 4..4));
}

#[gpui_kit::test]
fn delete_removes_the_next_character(cx: &mut TestAppContext) {
    assert_eq!(edited(cx, "ae\u{301}b", 1..1, "delete"), ("ab".to_owned(), 1..1));
}

#[gpui_kit::test]
fn the_wrap_keys_wrap_and_unwrap_a_selection(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "say hello now")]);
    let (_, live) = show(cx, &window, "n1");
    let key = secondary(cx);
    put_caret(cx, &live, 4..9);
    type_keys(cx, &format!("{key}-b"));
    assert_eq!(text(cx, &live), "say **hello** now");
    assert_eq!(caret(cx, &live), 6..11);
    type_keys(cx, &format!("{key}-b"));
    assert_eq!(text(cx, &live), "say hello now");
    type_keys(cx, &format!("{key}-i"));
    assert_eq!(text(cx, &live), "say _hello_ now");
}

#[gpui_kit::test]
fn tab_nests_an_item_and_shift_tab_lifts_it(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "- a\n- b")]);
    let (_, live) = show(cx, &window, "n1");
    put_caret(cx, &live, 7..7);
    type_keys(cx, "tab");
    assert_eq!(text(cx, &live), "- a\n  - b");
    assert_eq!(caret(cx, &live), 9..9);
    type_keys(cx, "shift-tab");
    assert_eq!(text(cx, &live), "- a\n- b");
}

#[gpui_kit::test]
fn a_run_of_typing_undoes_in_one_step_and_redoes_with_both_keys(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "hello")]);
    let (_, live) = show(cx, &window, "n1");
    let key = secondary(cx);
    put_caret(cx, &live, 5..5);
    for c in [" ", "w", "o", "r", "l", "d"] {
        type_text(cx, c);
    }
    assert_eq!(text(cx, &live), "hello world");
    type_keys(cx, &format!("{key}-z"));
    assert_eq!((text(cx, &live), caret(cx, &live)), ("hello".to_owned(), 5..5), "the run is one step and the caret comes back");
    type_keys(cx, &format!("{key}-shift-z"));
    assert_eq!((text(cx, &live), caret(cx, &live)), ("hello world".to_owned(), 11..11));
    type_keys(cx, &format!("{key}-z"));
    type_keys(cx, &format!("{key}-y"));
    assert_eq!(text(cx, &live), "hello world");
}

#[gpui_kit::test]
fn copy_writes_the_markdown_source_and_paste_inserts_plain_text(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "say **hi** now")]);
    let (_, live) = show(cx, &window, "n1");
    let key = secondary(cx);
    put_caret(cx, &live, 4..10);
    type_keys(cx, &format!("{key}-c"));
    assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()).as_deref(), Some("**hi**"));
    cx.write_to_clipboard(ClipboardItem::new_string("_x_ ".to_owned()));
    put_caret(cx, &live, 0..0);
    type_keys(cx, &format!("{key}-v"));
    assert_eq!(text(cx, &live), "_x_ say **hi** now");
}

#[gpui_kit::test]
fn a_failed_save_keeps_the_text_and_shows_the_error(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n1", "One", "hello")], json!({})));
    let faults = Arc::new(Faults::default());
    let (cx, window) = window_on(cx, faulty(dir.path(), &faults));
    let (view, live) = show(cx, &window, "n1");
    faults.writes.store(true, Ordering::SeqCst);
    faults.appends.store(true, Ordering::SeqCst);
    put_caret(cx, &live, 5..5);
    type_text(cx, "!");
    wait(cx, SAVE_PAUSE);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    let error = view.read_with(cx, |v, _| v.save_error().map(str::to_owned)).expect("the store's error is shown");
    assert!(error.starts_with("Could not save: ") && error.ends_with(". Retrying."), "{error}");
    assert!(cx.debug_bounds("status-error").is_some());
    assert_eq!(text(cx, &live), "hello!");
    assert_eq!(stored(cx, &window, "n1"), "hello");
    faults.writes.store(false, Ordering::SeqCst);
    faults.appends.store(false, Ordering::SeqCst);
    wait(cx, SAVE_RETRY);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    assert_eq!(stored(cx, &window, "n1"), "hello!");
}

#[gpui_kit::test]
fn opening_moving_and_closing_without_typing_never_writes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n1", "One", "# Title\n\nSome **bold** text"), note("n2", "Two", "other")], json!({})));
    let faults = Arc::new(Faults::default());
    let (cx, window) = window_on(cx, faulty(dir.path(), &faults));
    let before = std::fs::read(dir.path().join(LIBRARY_FILE)).expect("the library file");
    faults.writes.store(true, Ordering::SeqCst);
    faults.appends.store(true, Ordering::SeqCst);
    faults.file_writes.store(true, Ordering::SeqCst);
    let (view, live) = show(cx, &window, "n1");
    put_caret(cx, &live, 12..12);
    type_keys(cx, "right right left shift-right home end up down");
    wait(cx, SAVE_PAUSE * 4);
    show_other(cx, &window, "n2");
    wait(cx, SAVE_PAUSE * 4);
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Saved);
    assert!(cx.debug_bounds("status-error").is_none(), "no write was tried");
    assert_eq!(std::fs::read(dir.path().join(LIBRARY_FILE)).expect("the library file"), before);
}

fn show_other(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_read_only_library_keeps_the_rendered_view_without_editing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n1", "One", "Some **bold** text")], json!({})));
    let before = std::fs::read(dir.path().join(LIBRARY_FILE)).expect("the library file");
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW));
    window.update_in(cx, |w, window, cx| w.open_note("n1", false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    assert!(view.read_with(cx, |v, _| v.shows_rendered() && !v.is_editable() && v.live_note().is_none()));
    type_text(cx, "typed");
    wait(cx, SAVE_PAUSE * 2);
    assert_eq!(stored(cx, &window, "n1"), "Some **bold** text");
    assert_eq!(std::fs::read(dir.path().join(LIBRARY_FILE)).expect("the library file"), before);
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % below.max(1)
    }
}

fn snap(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

#[gpui_kit::test]
fn random_edits_through_the_view_equal_the_same_edits_on_a_plain_string(cx: &mut TestAppContext) {
    let start_text = "# Plan\n\nSome **bold** and _em_ text.\n\n- [ ] one\n- two\n\n```\ncode\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", start_text)]);
    let (_, live) = show(cx, &window, "n1");
    let pieces = ["a", "é", "**", "_", "\n", "\n\n", "- ", "# ", "`", "[[x]]", "| c |", "😀", ""];
    let mut rng = Lcg(20_261_222);
    let mut plain = start_text.to_owned();
    for step in 0..400 {
        let a = snap(&plain, rng.next(plain.len() + 1));
        let b = snap(&plain, rng.next(plain.len() + 1));
        let range = a.min(b)..a.max(b);
        let piece = pieces[rng.next(pieces.len())];
        let end = range.start + piece.len();
        let edit = Edit { range: range.clone(), text: piece.to_owned(), selection: end..end };
        plain.replace_range(range, piece);
        live.update(cx, |live, cx| live.apply(edit, true, cx));
        if step % 7 == 0 {
            cx.run_until_parked();
            let (blocks, rows, listed, caret) = live.read_with(cx, |l, _| (l.blocks().to_vec(), l.rows().to_vec(), l.listed_rows(), l.selection().end));
            assert_eq!(blocks, parse(&plain), "the fresh parse replaces the shifted tree");
            assert_eq!(rows, rows_for(&blocks, caret));
            assert_eq!(listed, rows.len(), "the list has a row for each block and gap");
        }
        assert_eq!(text(cx, &live), plain, "step {step}");
    }
    let key = secondary(cx);
    for _ in 0..400 {
        type_keys(cx, &format!("{key}-z"));
    }
    assert_eq!(text(cx, &live), start_text, "undo walks back to the opened text");
}

#[gpui_kit::test]
fn a_keystroke_in_a_20000_line_note_leaves_the_parse_to_the_background(cx: &mut TestAppContext) {
    let section = "## Week notes\n\nA paragraph with **bold**, _emphasis_ and a [[Link]] in it.\n\n- [ ] a task\n- another item\n\n";
    let lines_per = section.matches('\n').count();
    let body: String = section.repeat(20_000 / lines_per + 1);
    assert!(body.matches('\n').count() >= 20_000);
    let (cx, window, _dir) = start(cx, vec![note("n-big", "Big", &body)]);
    let (_, live) = show(cx, &window, "n-big");
    let at = body[..body.len() / 2].rfind("A paragraph").map_or(0, |at| at + 2);
    put_caret(cx, &live, at..at);
    let mut keystrokes = Vec::new();
    let mut parses = Vec::new();
    for c in "very long typing ".chars() {
        let started = Instant::now();
        live.update(cx, |live, cx| live.type_text(&c.to_string(), cx));
        keystrokes.push(started.elapsed());
        assert!(live.read_with(cx, |l, _| l.is_parsing()), "the parse runs off the keystroke");
        let current = text(cx, &live);
        let parsed = Instant::now();
        let _ = parse(&current);
        parses.push(parsed.elapsed());
        cx.run_until_parked();
    }
    keystrokes.sort();
    parses.sort();
    let median = |v: &[Duration]| v[v.len() / 2];
    println!(
        "20,000-line note, {} bytes: keystroke median {:?}, worst {:?}; background parse median {:?}",
        body.len(),
        median(&keystrokes),
        keystrokes[keystrokes.len() - 1],
        median(&parses)
    );
    if !cfg!(debug_assertions) {
        assert!(median(&keystrokes) < Duration::from_millis(16), "a keystroke fits a 60 Hz frame in an optimised build");
    }
    assert!(text(cx, &live).contains("A very long typing paragraph"));
    let (blocks, current) = live.read_with(cx, |l, _| (l.blocks().to_vec(), l.text().to_owned()));
    assert_eq!(blocks, parse(&current));
}

#[gpui_kit::test]
fn the_down_key_walks_past_the_lines_on_screen_one_line_at_a_time(cx: &mut TestAppContext) {
    let body = (0..300).map(|n| format!("Line {n}")).collect::<Vec<_>>().join("\n\n");
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", &body)]);
    let (_, live) = show(cx, &window, "n1");
    put_caret(cx, &live, 0..0);
    for _ in 0..50 {
        type_keys(cx, "down");
    }
    let at = body.find("Line 50").expect("the line");
    assert_eq!(caret(cx, &live), at..at);
    for _ in 0..50 {
        type_keys(cx, "up");
    }
    assert_eq!(caret(cx, &live), 0..0);
}

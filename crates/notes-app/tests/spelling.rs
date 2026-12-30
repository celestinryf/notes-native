use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::input::{CorrectSpelling, EditorState, LearnSpelling, SpellChecker, TextareaState};
use gpui_kit::{Entity, Focusable as _, TestAppContext, VisualTestContext, px, size};
use notes_app::editor::NoteView;
use notes_app::library::{OpenLibrary, open};
use notes_app::spelling::{CHECK_BUDGET, NEXT_PASS, Prose, Spelling, WordSource, Words, system_words};
use notes_app::window::NotesWindow;
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;
const WRONG: [&str; 6] = ["wrod", "Teh", "txet", "cdoe", "inlne", "naïf"];

#[derive(Default)]
struct Fake {
    learned: RefCell<Vec<String>>,
    checks: Cell<usize>,
}

impl Words for Fake {
    fn check(&self, line: &str) -> Vec<Range<usize>> {
        self.checks.set(self.checks.get() + 1);
        let learned = self.learned.borrow();
        let mut found = Vec::new();
        let mut start = None;
        for (at, c) in line.char_indices().chain(std::iter::once((line.len(), ' '))) {
            match (c.is_alphanumeric(), start) {
                (true, None) => start = Some(at),
                (false, Some(from)) => {
                    let word = &line[from..at];
                    if WRONG.contains(&word) && !learned.iter().any(|w| w == word) {
                        found.push(from..at);
                    }
                    start = None;
                }
                _ => {}
            }
        }
        found
    }

    fn guesses(&self, word: &str) -> Vec<String> {
        if word == "wrod" { vec!["word".to_owned(), "wood".to_owned()] } else { Vec::new() }
    }

    fn learn(&self, word: &str) {
        self.learned.borrow_mut().push(word.to_owned());
    }
}

fn note(id: &str, title: &str, body: &str) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE })
}

fn file(id: &str, path: &str, body: &str) -> Value {
    let mut n = note(id, path, body);
    n["filePath"] = json!(path);
    n["fileKind"] = json!("text");
    n
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn start<'a>(cx: &'a mut TestAppContext, notes: Vec<Value>, fake: &Rc<Fake>) -> (&'a mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": { "editorMode": "source" }, "folders": [], "vaults": [], "notes": notes }));
    let opened = writable(dir.path());
    let words: Rc<dyn Words> = Rc::clone(fake) as Rc<dyn Words>;
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(WordSource(Rc::new(move || Some(Rc::clone(&words)))));
    });
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view, dir)
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> (Entity<NoteView>, Entity<EditorState>, Entity<TextareaState>) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    let source = view.read_with(cx, |v, _| v.source().clone());
    let body = view.read_with(cx, |v, _| v.body().clone());
    source.update_in(cx, |source, window, cx| source.focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
    (view, source, body)
}

fn correct_at(cx: &mut VisualTestContext, source: &Entity<EditorState>, at: usize, replacement: &str) -> String {
    source.update(cx, |source, cx| source.set_selected_range(at..at, cx));
    cx.run_until_parked();
    cx.dispatch_action(CorrectSpelling { replacement: replacement.to_owned().into() });
    cx.run_until_parked();
    source.read_with(cx, |s, _| s.value().to_string())
}

fn found(cx: &mut VisualTestContext, spelling: &Rc<Spelling>, text: &str) -> Vec<String> {
    cx.update(|_, cx| spelling.misspelled_words(text, cx)).into_iter().map(|r| text[r].to_owned()).collect()
}

#[gpui_kit::test]
fn markdown_and_text_notes_are_checked_and_code_files_are_not(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let notes = vec![note("n1", "One", "hello"), file("t1", "notes.txt", "plain"), file("c1", "code.js", "const x = 1;"), file("m1", "readme.md", "# Title")];
    let (cx, window, _dir) = start(cx, notes, &fake);
    for (id, prose) in [("n1", Some(Prose::Markdown)), ("t1", Some(Prose::Text)), ("c1", None), ("m1", Some(Prose::Markdown))] {
        let (view, _, _) = show(cx, &window, id);
        assert_eq!(view.read_with(cx, |v, _| v.spelling()), prose, "{id}");
    }
}

#[gpui_kit::test]
fn a_note_that_cannot_be_edited_is_not_checked(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let mut trashed = note("n2", "Gone", "wrod");
    trashed["trashedAt"] = json!(NOW - MINUTE);
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", "wrod"), trashed], &fake);
    let (view, _, _) = show(cx, &window, "n2");
    assert_eq!(view.read_with(cx, |v, _| v.spelling()), None);
    let (view, _, _) = show(cx, &window, "n1");
    assert_eq!(view.read_with(cx, |v, _| v.spelling()), Some(Prose::Markdown));
}

#[gpui_kit::test]
fn a_misspelled_word_after_multi_byte_characters_is_corrected_in_place(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let body = "😀 café wrod end";
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", body)], &fake);
    let (_, source, _) = show(cx, &window, "n1");
    let at = body.find("wrod").expect("the word is there") + 2;
    assert_eq!(correct_at(cx, &source, at, "word"), "😀 café word end");
}

#[gpui_kit::test]
fn words_in_front_matter_code_and_links_are_never_offered_a_correction(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let body = "---\ntag: wrod\n---\n`cdoe` [x](https://a.io/inlne) [[txet]] and\n```\nwrod\n```\nTeh end";
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", body)], &fake);
    let (_, source, _) = show(cx, &window, "n1");
    for word in ["wrod", "cdoe", "inlne", "txet"] {
        let at = body.find(word).expect("the word is there") + 1;
        assert_eq!(correct_at(cx, &source, at, "fixed"), body, "{word}");
    }
    let at = body.find("\nwrod\n").expect("the fenced word is there") + 2;
    assert_eq!(correct_at(cx, &source, at, "fixed"), body);
    let at = body.find("Teh").expect("the prose word is there") + 1;
    assert_eq!(correct_at(cx, &source, at, "The"), body.replace("Teh", "The"));
}

#[gpui_kit::test]
fn a_learned_word_goes_to_the_system_dictionary_and_stops_being_marked(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let body = "a wrod here";
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", body)], &fake);
    let (view, source, _) = show(cx, &window, "n1");
    source.update(cx, |source, cx| source.set_selected_range(4..4, cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, cx| v.misspelled_ranges(cx)), vec![2..6]);
    cx.dispatch_action(LearnSpelling);
    cx.run_until_parked();
    assert_eq!(fake.learned.borrow().clone(), vec!["wrod".to_owned()]);
    assert_eq!(view.read_with(cx, |v, cx| v.misspelled_ranges(cx)), Vec::<Range<usize>>::new());
    assert_eq!(correct_at(cx, &source, 4, "word"), body);
}

#[gpui_kit::test]
fn a_correction_in_a_text_file_is_written_to_the_file(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let path = scratch.path().join("notes.txt");
    std::fs::write(&path, "one wrod here\n").expect("the file");
    let (cx, window, _dir) = start(cx, vec![file("t1", &path.to_string_lossy(), "one wrod here\n")], &fake);
    let (view, _, body) = show(cx, &window, "t1");
    body.update_in(cx, |body, window, cx| body.focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
    body.update(cx, |body, cx| body.set_selected_range(5..5, cx));
    cx.run_until_parked();
    cx.dispatch_action(CorrectSpelling { replacement: "word".into() });
    cx.run_until_parked();
    assert_eq!(body.read_with(cx, |b, _| b.value().to_string()), "one word here\n");
    cx.executor().advance_clock(notes_app::editor::SAVE_PAUSE);
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), notes_app::editor::SaveState::Saved);
    assert_eq!(std::fs::read_to_string(&path).expect("the file"), "one word here\n");
}

#[gpui_kit::test]
fn a_text_file_is_checked_through_its_body(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let (cx, window, _dir) = start(cx, vec![file("t1", "notes.txt", "`cdoe` and https://a.io/wrod")], &fake);
    let (view, _, body) = show(cx, &window, "t1");
    assert_eq!(view.read_with(cx, |v, _| v.spelling()), Some(Prose::Text));
    let checks = fake.checks.get();
    body.update_in(cx, |body, window, cx| body.focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
    let spelling = Spelling::new(Rc::clone(&fake) as Rc<dyn Words>, Prose::Text, Duration::from_secs(1));
    assert_eq!(found(cx, &spelling, "`cdoe` and https://a.io/wrod"), vec!["cdoe"]);
    assert!(fake.checks.get() > checks);
}

#[gpui_kit::test]
fn a_long_note_is_checked_a_little_at_a_time(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let body = "one wrod\ntwo\nthree Teh\nfour";
    let (cx, _window, _dir) = start(cx, vec![note("n1", "One", "x")], &fake);
    let spelling = Spelling::new(Rc::clone(&fake) as Rc<dyn Words>, Prose::Markdown, Duration::ZERO);
    let passes = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&passes);
    spelling.on_recheck(move |me, cx| seen.borrow_mut().push(me.misspelled_words(body, cx).len()));
    spelling.set_active(true);
    assert_eq!(found(cx, &spelling, body), vec!["wrod"]);
    assert_eq!(spelling.checked_lines(), 1);
    assert!(spelling.scheduled());
    for _ in 0..8 {
        cx.executor().advance_clock(NEXT_PASS);
        cx.run_until_parked();
    }
    assert_eq!(passes.borrow().clone(), vec![1, 2, 2]);
    assert_eq!(spelling.checked_lines(), 4);
    assert!(!spelling.scheduled());
    assert_eq!(found(cx, &spelling, body), vec!["wrod", "Teh"]);
}

#[gpui_kit::test]
fn a_checker_that_was_taken_off_is_not_put_back(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let (cx, _window, _dir) = start(cx, vec![note("n1", "One", "x")], &fake);
    let spelling = Spelling::new(Rc::clone(&fake) as Rc<dyn Words>, Prose::Markdown, Duration::ZERO);
    let passes = Rc::new(Cell::new(0));
    let seen = Rc::clone(&passes);
    spelling.on_recheck(move |_, _| seen.set(seen.get() + 1));
    assert_eq!(found(cx, &spelling, "wrod\nTeh"), vec!["wrod"]);
    cx.executor().advance_clock(NEXT_PASS);
    cx.run_until_parked();
    assert_eq!(passes.get(), 0);
}

#[gpui_kit::test]
fn the_markdown_editor_underlines_what_the_checker_finds(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let body = "a wrod here\nTeh end";
    let (cx, window, _dir) = start(cx, vec![note("n1", "One", body)], &fake);
    let (view, source, _) = show(cx, &window, "n1");
    source.update(cx, |source, cx| source.set_selected_range(0..0, cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, cx| v.misspelled_ranges(cx)), vec![2..6, 12..15]);
    source.update(cx, |source, cx| source.set_selected_range(6..6, cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, cx| v.misspelled_ranges(cx)), vec![12..15]);
    source.update(cx, |source, cx| source.set_selected_range(body.len()..body.len(), cx));
    cx.simulate_input(" txet");
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, cx| v.misspelled_ranges(cx)), vec![2..6, 12..15]);
    cx.simulate_input(" ");
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, cx| v.misspelled_ranges(cx)), vec![2..6, 12..15, 20..24]);
}

#[gpui_kit::test]
fn a_code_file_is_never_underlined(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let (cx, window, _dir) = start(cx, vec![file("c1", "code.js", "const wrod = 1;")], &fake);
    let (view, _, _) = show(cx, &window, "c1");
    assert_eq!(view.read_with(cx, |v, cx| v.misspelled_ranges(cx)), Vec::<Range<usize>>::new());
    assert_eq!(fake.checks.get(), 0);
}

#[gpui_kit::test]
fn a_read_only_library_is_not_checked(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": { "editorMode": "source" }, "folders": [], "vaults": [], "notes": [note("n1", "One", "wrod")] }));
    let opened = open_at(dir.path(), NOW);
    let words: Rc<dyn Words> = Rc::clone(&fake) as Rc<dyn Words>;
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(WordSource(Rc::new(move || Some(Rc::clone(&words)))));
    });
    let (window, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.run_until_parked();
    let (view, _, _) = show(cx, &window, "n1");
    assert_eq!(view.read_with(cx, |v, _| v.spelling()), None);
    assert_eq!(view.read_with(cx, |v, cx| v.misspelled_ranges(cx)), Vec::<Range<usize>>::new());
}

#[gpui_kit::test]
fn an_unchanged_line_is_not_checked_again(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let (cx, _window, _dir) = start(cx, vec![note("n1", "One", "x")], &fake);
    let spelling = Spelling::new(Rc::clone(&fake) as Rc<dyn Words>, Prose::Markdown, Duration::from_secs(1));
    assert_eq!(found(cx, &spelling, "a wrod\nb"), vec!["wrod"]);
    let checks = fake.checks.get();
    assert_eq!(found(cx, &spelling, "a wrod\nb Teh"), vec!["wrod", "Teh"]);
    assert_eq!(fake.checks.get(), checks + 1);
}

#[gpui_kit::test]
fn the_system_checker_marks_the_misspelled_words_of_a_fixed_sentence(_cx: &mut TestAppContext) {
    let words = system_words();
    assert_eq!(words.is_some(), cfg!(any(target_os = "macos", windows)));
    let Some(words) = words else { return };
    let sentence = "The quick brown fox jumpd over the lazzy dog.";
    let spelling = Spelling::new(words, Prose::Markdown, Duration::from_secs(5));
    let (found, complete) = spelling.find(sentence);
    assert!(complete);
    let words: Vec<&str> = found.into_iter().map(|r| &sentence[r]).collect();
    assert_eq!(words, vec!["jumpd", "lazzy"]);
    let accented = "Un café très bonn.";
    let (found, _) = spelling.find(accented);
    assert!(found.iter().all(|r| accented.is_char_boundary(r.start) && accented.is_char_boundary(r.end)));
}

#[gpui_kit::test]
fn a_four_megabyte_note_is_measured(_cx: &mut TestAppContext) {
    let words = system_words().unwrap_or_else(|| Rc::new(Fake::default()));
    let mut text = String::new();
    let mut n = 0;
    while text.len() < 4 * 1024 * 1024 {
        n += 1;
        text.push_str(&format!("Line {n} has the quick brown fox jump over the lazy dog, then nap in the sun.\n"));
    }
    let cold = Spelling::new(Rc::clone(&words), Prose::Markdown, CHECK_BUDGET);
    let started = Instant::now();
    let (_, complete) = cold.find(&text);
    let first = started.elapsed();
    let full = Spelling::new(words, Prose::Markdown, Duration::from_secs(3600));
    let started = Instant::now();
    assert!(full.find(&text).1);
    let whole = started.elapsed();
    let started = Instant::now();
    assert!(full.find(&text).1);
    let warm = started.elapsed();
    let system = if system_words().is_some() { "system checker" } else { "no system checker" };
    println!("4 MB note, {} lines, {system}: first pass {first:?} (complete {complete}), every line at once {whole:?}, pass with every line known {warm:?}", text.lines().count());
}

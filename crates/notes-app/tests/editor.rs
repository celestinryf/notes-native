use gpui_kit::{Bounds, Entity, Focusable as _, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, WindowAppearance, px, size};
use notes_app::editor::{EMPTY_SUB, EMPTY_TITLE, NO_FOLDER, Numbers, SOURCE_FONT, crumb, language_for, status};
use notes_app::library::{open as open_folder, sample_library};
use notes_app::theme::{CONTROL_H, DARK, ICON, LIGHT, S1, S2, S4, TAB_MIN};
use notes_app::window::{NEW_TAB, NotesWindow};
use notes_core::dates::Dates;
use notes_core::locale::en_us;
use notes_core::model::{Note, sanitize_note};
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;
#[path = "support/long_folder.rs"]
mod long_folder;

use libraries::{open_at, write};
use long_folder::{MINUTE, with_long_folder};

const NOW: i64 = 1_797_724_800_000;

fn open_library(cx: &mut TestAppContext, library: Value, (w, h): (f32, f32)) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library);
    let opened = open_at(dir.path(), NOW);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(w), px(h)));
    cx.run_until_parked();
    (cx, view, dir)
}

fn open_writable(cx: &mut TestAppContext, library: Value, (w, h): (f32, f32)) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library);
    let mut opened = open_folder(dir.path(), false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir.path()));
    opened.store = store.with_clock(std::sync::Arc::new(|| NOW));
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(w), px(h)));
    cx.run_until_parked();
    (cx, view, dir)
}

fn open(cx: &mut TestAppContext) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    open_library(cx, sample_library(NOW), (1100.0, 720.0))
}

fn close_home(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) {
    window.update_in(cx, |w, window, cx| w.close_dashboard(window, cx));
    cx.run_until_parked();
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.to_owned().leak())
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    drawn(cx, selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn secondary(cx: &mut VisualTestContext) -> (Modifiers, &'static str) {
    cx.update(|_, cx| (Modifiers::secondary_key(cx), if cx.platform_info().is_mac() { "cmd" } else { "ctrl" }))
}

fn click_with(cx: &mut VisualTestContext, selector: &str, modifiers: Modifiers) {
    let at = bounds(cx, selector).center();
    cx.simulate_click(at, modifiers);
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    click_with(cx, selector, Modifiers::default());
}

fn keys(cx: &mut VisualTestContext, chord: &str) {
    let (_, key) = secondary(cx);
    cx.simulate_keystrokes(&chord.replace("secondary", key));
    cx.run_until_parked();
}

fn tabs(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> (Vec<Option<String>>, usize) {
    window.read_with(cx, |w, _| (w.tabs().ids().to_vec(), w.tabs().at()))
}

fn shown(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.note_view().read(cx).note().map(|n| n.id.clone()))
}

fn selected(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.note_list().read(cx).selected().map(str::to_owned))
}

fn close(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 0.01
}

fn near(a: Pixels, b: f32) -> bool {
    (f32::from(a) - b).abs() <= 0.5
}

fn ids(list: &[&str]) -> Vec<Option<String>> {
    list.iter().map(|id| Some((*id).to_owned())).collect()
}

fn with_notes(notes: Vec<Value>, settings: Value) -> Value {
    json!({ "schemaVersion": 1, "settings": settings, "folders": [], "vaults": [], "notes": notes })
}

fn note(id: &str, title: &str, body: &str) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE })
}

#[gpui_kit::test]
fn the_window_says_so_when_nothing_is_open(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx);
    close_home(cx, &window);
    assert_eq!(tabs(cx, &window), (vec![], 0));
    assert_eq!(shown(cx, &window), None);
    assert!(drawn(cx, "editor-empty-title").is_some());
    assert!(drawn(cx, "editor-empty-sub").is_some());
    assert!(drawn(cx, "status-line").is_none(), "no note, no status line");
    assert!(drawn(cx, "tab-add").is_some(), "the empty bar keeps its + button");
    assert!(drawn(cx, "tab-strip").is_some());
    assert!(drawn(cx, "tab-0").is_none());
    assert_eq!((EMPTY_TITLE, EMPTY_SUB), ("Nothing open", "Pick a note from the list, or start a new one."));
}

#[gpui_kit::test]
fn clicking_a_note_in_the_list_opens_it_in_the_current_tab(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx);
    click(cx, "row-p:n-plan");
    assert_eq!(tabs(cx, &window), (ids(&["n-plan"]), 0));
    assert_eq!(shown(cx, &window).as_deref(), Some("n-plan"));
    click(cx, "row-n:n-reading");
    assert_eq!(tabs(cx, &window), (ids(&["n-reading"]), 0), "a plain click replaces the current tab's note");
    assert_eq!(shown(cx, &window).as_deref(), Some("n-reading"));
    assert_eq!(selected(cx, &window).as_deref(), Some("n-reading"));
    assert!(drawn(cx, "editor-empty").is_none());
    assert!(drawn(cx, "note-view").is_some());
}

#[gpui_kit::test]
fn one_open_note_shows_no_pills_and_a_second_tab_shows_both(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx);
    click(cx, "row-p:n-plan");
    assert!(drawn(cx, "tab-strip").is_none(), "one tab holding a note is solo");
    assert!(drawn(cx, "tab-add").is_none(), "the + hides with the pills");
    assert!(drawn(cx, "tab-0").is_none());
    let (modifiers, _) = secondary(cx);
    click_with(cx, "row-n:n-reading", modifiers);
    assert_eq!(tabs(cx, &window), (ids(&["n-plan", "n-reading"]), 1), "Ctrl+click opens a new tab after the current one");
    let first = bounds(cx, "tab-0");
    let second = bounds(cx, "tab-1");
    assert!(first.right() <= second.left());
    assert!(first.size.width >= TAB_MIN && second.size.width >= TAB_MIN);
    assert_eq!(first.size.height, px(27.0));
    assert!(drawn(cx, "tab-add").is_some());
    assert_eq!(window.read_with(cx, |w, _| (w.tab_title(0), w.tab_title(1))), (Some("Q4 planning".to_owned()), Some("Reading list".to_owned())));
}

#[gpui_kit::test]
fn the_lists_selection_follows_the_active_tab(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx);
    let (modifiers, _) = secondary(cx);
    click(cx, "row-p:n-plan");
    click_with(cx, "row-n:n-reading", modifiers);
    assert_eq!(selected(cx, &window).as_deref(), Some("n-reading"));
    click(cx, "tab-0");
    assert_eq!(tabs(cx, &window).1, 0);
    assert_eq!(selected(cx, &window).as_deref(), Some("n-plan"));
    assert_eq!(shown(cx, &window).as_deref(), Some("n-plan"));
    keys(cx, "secondary-t");
    assert_eq!(selected(cx, &window), None, "an empty tab selects nothing");
}

#[gpui_kit::test]
fn the_tab_keys_do_what_the_model_says(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx);
    click(cx, "row-p:n-plan");
    keys(cx, "secondary-t");
    assert_eq!(tabs(cx, &window), (vec![Some("n-plan".to_owned()), None], 1));
    assert_eq!(shown(cx, &window), None);
    assert!(drawn(cx, "editor-empty").is_some());
    assert_eq!(window.read_with(cx, |w, _| w.tab_title(1)), Some(NEW_TAB.to_owned()));
    keys(cx, "secondary-t");
    assert_eq!(tabs(cx, &window).0.len(), 2, "no second empty tab while this one is empty");
    keys(cx, "secondary-tab");
    assert_eq!(tabs(cx, &window).1, 0);
    assert_eq!(shown(cx, &window).as_deref(), Some("n-plan"));
    keys(cx, "secondary-tab");
    assert_eq!(tabs(cx, &window).1, 1, "Ctrl+Tab wraps");
    keys(cx, "secondary-shift-tab");
    assert_eq!(tabs(cx, &window).1, 0);
    keys(cx, "secondary-shift-tab");
    assert_eq!(tabs(cx, &window).1, 1, "Ctrl+Shift+Tab wraps");
    keys(cx, "secondary-w");
    assert_eq!(tabs(cx, &window), (ids(&["n-plan"]), 0), "closing the last tab moves to its left neighbour");
    assert_eq!(shown(cx, &window).as_deref(), Some("n-plan"));
    keys(cx, "secondary-w");
    assert_eq!(tabs(cx, &window), (vec![], 0));
    assert_eq!(shown(cx, &window), None);
    assert!(drawn(cx, "editor-empty").is_some());
}

#[gpui_kit::test]
fn the_tab_keys_work_while_the_note_body_has_focus(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open_writable(cx, sample_library(NOW), (1100.0, 720.0));
    let (modifiers, _) = secondary(cx);
    click(cx, "row-p:n-plan");
    click_with(cx, "row-n:n-reading", modifiers);
    click(cx, "note-body");
    let focused = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned().expect("a writable Markdown note opens rendered"));
    assert!(cx.update(|window, cx| focused.read(cx).focus_handle(cx).is_focused(window)), "a click in the body focuses it");
    keys(cx, "secondary-w");
    assert_eq!(tabs(cx, &window), (ids(&["n-plan"]), 0));
}

#[gpui_kit::test]
fn middle_click_closes_a_tab_and_its_close_button_closes_it_too(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open_library(cx, sample_library(NOW), (1280.0, 720.0));
    let (modifiers, _) = secondary(cx);
    click(cx, "row-p:n-plan");
    click_with(cx, "row-n:n-reading", modifiers);
    click_with(cx, "row-n:n-quick", modifiers);
    assert_eq!(tabs(cx, &window), (ids(&["n-plan", "n-reading", "n-quick"]), 2));
    let middle = bounds(cx, "tab-0").center();
    cx.simulate_mouse_down(middle, MouseButton::Middle, Modifiers::default());
    cx.simulate_mouse_up(middle, MouseButton::Middle, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(tabs(cx, &window), (ids(&["n-reading", "n-quick"]), 1), "a tab left of the current one closes and the current note stays");
    assert_eq!(shown(cx, &window).as_deref(), Some("n-quick"));
    click(cx, "tab-close-0");
    assert_eq!(tabs(cx, &window), (ids(&["n-quick"]), 0), "the close button closes its own tab without showing it first");
    assert_eq!(shown(cx, &window).as_deref(), Some("n-quick"));
}

#[gpui_kit::test]
fn the_tabs_start_from_the_saved_left_side_and_drop_notes_that_are_gone(cx: &mut TestAppContext) {
    let mut library = sample_library(NOW);
    library["settings"]["panes"] =
        json!({ "split": false, "left": { "ids": ["n-groceries", "n-gone", "n-plan"], "current": "n-plan" }, "right": { "ids": ["n-math"], "current": "n-math" } });
    let (cx, window, _dir) = open_library(cx, library, (1100.0, 720.0));
    assert_eq!(tabs(cx, &window), (ids(&["n-groceries", "n-plan"]), 1));
    assert_eq!(shown(cx, &window).as_deref(), Some("n-plan"));
    assert_eq!(selected(cx, &window).as_deref(), Some("n-plan"));
    assert!(drawn(cx, "tab-1").is_some());
}

#[gpui_kit::test]
fn the_note_view_shows_the_crumb_title_tags_body_and_status(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open_writable(cx, sample_library(NOW), (1280.0, 800.0));
    click(cx, "row-p:n-plan");
    let (crumb_text, body, status) = window.read_with(cx, |w, cx| {
        let view = w.note_view().read(cx);
        let note = view.note().expect("a note is open").clone();
        (crumb(&w.library(), &note), view.live_note().expect("a writable Markdown note opens rendered").read(cx).text().to_string(), view.status())
    });
    assert_eq!((crumb_text.path.as_str(), crumb_text.book), ("Work / Project Atlas", false));
    assert!(body.starts_with("## Goals\nShip the sync rewrite"), "the body is the Markdown source");
    let status = status.expect("a status line");
    assert!(status.count.ends_with(" words") && status.characters.ends_with(" characters"));
    assert_eq!(status.when, "Edited just now");
    let crumb_box = bounds(cx, "note-crumb");
    let title = bounds(cx, "note-title");
    let tags = bounds(cx, "note-tags");
    let body_box = bounds(cx, "note-body");
    assert!(crumb_box.bottom() <= title.top() && title.bottom() <= tags.top() && tags.bottom() <= body_box.top());
    assert!(near(title.size.height, 36.0), "30px Fraunces at line height 1.2");
    assert_eq!(tags.size.height, px(28.0));
    let line = bounds(cx, "status-line");
    assert_eq!(line.size.height, px(28.0));
    let editor = bounds(cx, "editor");
    assert_eq!(line.bottom(), editor.bottom());
    assert!(drawn(cx, "status-characters").is_some());
}

#[gpui_kit::test]
fn the_crumb_and_the_status_line_sit_on_the_spacing_scale(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = open_writable(cx, sample_library(NOW), (1280.0, 800.0));
    click(cx, "row-p:n-plan");
    let crumb = bounds(cx, "note-crumb");
    let icon = bounds(cx, "note-crumb-icon");
    let text = bounds(cx, "note-crumb-text");
    assert!(close(crumb.size.height, CONTROL_H));
    assert!(close(icon.size.width, ICON));
    assert!(close(icon.left() - crumb.left(), S2), "the icon sits S2 inside the crumb");
    assert!(close(text.left() - icon.right(), S1), "the path starts S1 after the icon");
    assert!(close(crumb.right() - text.right(), S2), "S2 closes the crumb");
    let title = bounds(cx, "note-title");
    assert!(close(icon.left(), title.left()), "the crumb is pulled out S2 so its icon lines up with the title");
    let line = bounds(cx, "status-line");
    let count = bounds(cx, "status-count");
    let saved = bounds(cx, "status-saved");
    assert!(close(line.size.height, CONTROL_H));
    assert!(close(count.left() - line.left(), S4), "the status line is padded S4");
    assert!(close(line.right() - saved.right(), S4));
}

#[gpui_kit::test]
fn an_empty_window_draws_no_crumb_or_status_line(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx);
    close_home(cx, &window);
    assert!(drawn(cx, "editor-empty").is_some());
    assert!(drawn(cx, "note-crumb").is_none());
    assert!(drawn(cx, "status-line").is_none());
}

#[gpui_kit::test]
fn a_book_page_shows_the_book_icon_and_a_root_note_says_no_folder(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx);
    let (book, root) = window.read_with(cx, |w, _| {
        let get = |id: &str| w.library().store.get(id).expect("in the sample").clone();
        (crumb(&w.library(), &get("b1")), crumb(&w.library(), &get("n-reading")))
    });
    assert_eq!((book.path.as_str(), book.book), ("Field guide", true));
    assert_eq!((root.path.as_str(), root.book), (NO_FOLDER, false));
}

#[gpui_kit::test]
fn in_a_read_only_library_the_body_is_selectable_and_copyable_but_not_editable(cx: &mut TestAppContext) {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let path = scratch.path().join("trail.js").to_string_lossy().into_owned();
    std::fs::write(&path, "const loop = 640;\n").expect("the file");
    let mut js = note("n-js", "trail.js", "const loop = 640;\n");
    js["filePath"] = json!(path);
    js["fileKind"] = json!("text");
    let (cx, window, _dir) = open_library(cx, with_notes(vec![js], json!({})), (1100.0, 720.0));
    click(cx, "row-n:n-js");
    let body = window.read_with(cx, |w, cx| w.note_view().read(cx).source().clone());
    let text = body.read_with(cx, |b, _| b.value().to_string());
    click(cx, "note-body");
    keys(cx, "secondary-a secondary-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(text.as_str()));
    cx.simulate_keystrokes("x backspace enter");
    cx.run_until_parked();
    assert_eq!(body.read_with(cx, |b, _| b.value().to_string()), text, "typing changes nothing");
    assert!(!body.read_with(cx, |b, _| b.is_editable()), "the body is read only");
}

#[gpui_kit::test]
fn opening_a_million_character_note_lays_out_only_the_lines_on_screen(cx: &mut TestAppContext) {
    let line = "A long note keeps every line short enough to fit.";
    let lines = 1_000_000 / (line.len() + 1);
    let body: String = (0..lines).map(|_| line).collect::<Vec<_>>().join("\n");
    let body = format!("{body}{}", "x".repeat(1_000_000 - body.len()));
    assert_eq!(body.len(), 1_000_000);
    let (cx, window, _dir) = open_writable(cx, with_notes(vec![note("n-big", "Big", &body)], json!({ "editorMode": "source" })), (1100.0, 720.0));
    window.update_in(cx, |w, window, cx| w.open_note("n-big", false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    let body_entity = view.read_with(cx, |v, _| v.source().clone());
    let (rows, total) = body_entity.read_with(cx, |b, _| (b.visible_row_range(), b.value().split('\n').count()));
    let rows = rows.expect("the body is laid out");
    assert_eq!(total, lines);
    let height = bounds(cx, "note-body").size.height;
    let fit = (f32::from(height) / (f32::from(SOURCE_FONT) * 1.65)).ceil() as usize;
    assert!(rows.len() <= fit + 2, "laid out {} lines for a {fit} line viewport", rows.len());
    assert_eq!(rows.start, 0);
    view.update(cx, |v, cx| v.scroll_to_end(cx));
    cx.run_until_parked();
    let rows = body_entity.read_with(cx, |b, _| b.visible_row_range()).expect("laid out again");
    assert!(rows.len() <= fit + 2, "laid out {} lines at the end", rows.len());
    assert_eq!(rows.end, total, "the end of the note is on screen");
    let characters = view.read_with(cx, |v, _| v.status()).map(|s| s.characters);
    assert_eq!(characters, Some(format!("{} characters", Numbers::system().format(1_000_000))));
}

fn parsed(raw: Value) -> Note {
    sanitize_note(&raw, NOW).expect("a valid note")
}

#[test]
fn the_status_counts_utf16_characters_like_notes_app() {
    let numbers = Numbers::new(&en_us());
    let dates = Dates::system();
    let emoji = parsed(note("n-emoji", "Faces", "\u{1f642}\u{1f642} ok"));
    let s = status(&emoji, NOW, &dates, &numbers);
    assert_eq!((s.count.as_str(), s.characters.as_str()), ("2 words", "7 characters"), "each emoji is two UTF-16 units");
}

#[test]
fn the_status_says_one_word_and_one_character_in_the_singular() {
    let numbers = Numbers::new(&en_us());
    let dates = Dates::system();
    let one = parsed(note("n-one", "One", "Hello"));
    assert_eq!(status(&one, NOW, &dates, &numbers).count, "1 word");
    let single = parsed(note("n-a", "A", "a"));
    assert_eq!(status(&single, NOW, &dates, &numbers).characters, "1 character");
    let empty = parsed(note("n-empty", "Empty", ""));
    let s = status(&empty, NOW, &dates, &numbers);
    assert_eq!((s.count.as_str(), s.characters.as_str()), ("0 words", "0 characters"));
    assert_eq!(s.when, "Edited 5 min ago");
}

#[test]
fn a_code_file_counts_lines_and_a_text_file_counts_words() {
    let numbers = Numbers::new(&en_us());
    let dates = Dates::system();
    let mut code = note("n-code", "build.py", "import os\nprint(os.name)\n\nprint(1)\n");
    code["filePath"] = json!("/notes/build.py");
    code["fileKind"] = json!("text");
    assert_eq!(status(&parsed(code), NOW, &dates, &numbers).count, "4 lines");
    let mut one_line = note("n-one-line", "x.rs", "fn main() {}");
    one_line["filePath"] = json!("/notes/x.rs");
    one_line["fileKind"] = json!("text");
    assert_eq!(status(&parsed(one_line), NOW, &dates, &numbers).count, "1 line");
    let mut plain = note("n-plain", "todo.txt", "buy milk\n");
    plain["filePath"] = json!("/notes/todo.txt");
    plain["fileKind"] = json!("text");
    assert_eq!(status(&parsed(plain), NOW, &dates, &numbers).count, "2 words", "a .txt file is not code");
    let mut table = note("n-csv", "data.csv", "a,b\n1,2\n");
    table["filePath"] = json!("/notes/data.csv");
    table["fileKind"] = json!("text");
    assert_eq!(status(&parsed(table), NOW, &dates, &numbers).count, "2 words", "a table file is not code");
    let mut markdown = note("n-md", "readme.md", "# Hi\nthere\n");
    markdown["filePath"] = json!("/notes/readme.md");
    markdown["fileKind"] = json!("text");
    assert_eq!(status(&parsed(markdown), NOW, &dates, &numbers).count, "3 words", "Markdown is not a plain text file");
}

#[test]
fn a_trashed_note_says_when_it_was_trashed_and_big_counts_are_grouped() {
    let numbers = Numbers::new(&en_us());
    let dates = Dates::system();
    let mut gone = note("n-gone", "Old", "word ".repeat(1234).as_str());
    gone["trashedAt"] = json!(NOW - 2 * 60 * MINUTE);
    let s = status(&parsed(gone), NOW, &dates, &numbers);
    assert_eq!((s.count.as_str(), s.characters.as_str(), s.when.as_str()), ("1,234 words", "6,170 characters", "Trashed 2 hours ago"));
}

#[test]
fn the_language_table_is_notes_apps() {
    assert_eq!((language_for("py").name, language_for("py").code), ("Python", true));
    assert_eq!((language_for("RS").name, language_for("RS").code), ("Rust", true));
    assert_eq!((language_for("bib").name, language_for("bib").code), ("BibTeX", true));
    assert_eq!((language_for("md").name, language_for("md").code), ("Markdown", false));
    assert_eq!((language_for("txt").name, language_for("txt").code), ("Plain text", false));
    assert_eq!((language_for("").name, language_for("").code), ("Plain text", false));
}

#[gpui_kit::test]
fn a_narrow_editor_drops_the_character_count_and_shrinks_the_title(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = open_library(cx, sample_library(NOW), (760.0, 480.0));
    click(cx, "row-p:n-plan");
    assert!(drawn(cx, "status-characters").is_none(), "under 600px the characters go");
    assert!(drawn(cx, "status-count").is_some() && drawn(cx, "status-when").is_some());
    assert!(near(bounds(cx, "note-title").size.height, 28.8), "24px at line height 1.2");
    let editor = bounds(cx, "editor");
    let crumb = bounds(cx, "note-crumb");
    assert_eq!(crumb.left() + px(8.0), editor.left() + px(16.0), "the column pads 16px when narrow");
}

#[gpui_kit::test]
fn a_wide_editor_pads_the_column_by_five_percent_and_centres_it(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = open_library(cx, sample_library(NOW), (1280.0, 800.0));
    click(cx, "row-p:n-plan");
    let editor = bounds(cx, "editor");
    let column = bounds(cx, "editor-column");
    assert_eq!(editor.size.width, px(748.0));
    assert_eq!(column.size.width, px(738.0), "760px wide at most, inside the 10px gutter");
    let title = bounds(cx, "note-title");
    assert!(near(title.left() - column.left(), 36.9), "5% of the scroll width");
}

#[gpui_kit::test]
fn many_tabs_scroll_sideways_with_a_fade_and_a_clipped_tab_hides_its_close_button(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open_library(cx, with_long_folder(NOW), (1100.0, 720.0));
    let (modifiers, _) = secondary(cx);
    click(cx, "row-f:f-long");
    for i in 6..=12 {
        click_with(cx, &format!("row-n:n-entry-{i}"), modifiers);
    }
    assert_eq!(tabs(cx, &window), ((6..=12).map(|i| Some(format!("n-entry-{i}"))).collect(), 6));
    let strip = bounds(cx, "tab-strip");
    let last = bounds(cx, "tab-6");
    assert!(last.right() <= strip.right() + px(0.5), "the active tab scrolls into view");
    assert!(drawn(cx, "tab-fade-start").is_some(), "a hidden start fades out");
    assert!(drawn(cx, "tab-fade-end").is_none(), "nothing is hidden past the end");
    assert!(drawn(cx, "tab-close-6").is_some());
    assert!(bounds(cx, "tab-0").left() < strip.left(), "the first tab is scrolled out of view");
    assert!(drawn(cx, "tab-close-0").is_none(), "a partly hidden tab hides its close button");
    let widths: Vec<Pixels> = (0..7).map(|i| bounds(cx, &format!("tab-{i}")).size.width).collect();
    assert!(widths.iter().all(|w| *w >= TAB_MIN), "tabs never squash below 120px: {widths:?}");
    keys(cx, "secondary-tab");
    assert_eq!(tabs(cx, &window).1, 0);
    assert!(bounds(cx, "tab-0").left() >= strip.left() - px(0.5), "the first tab scrolls back into view");
    assert!(drawn(cx, "tab-close-0").is_some());
    assert!(drawn(cx, "tab-fade-start").is_none());
    assert!(drawn(cx, "tab-fade-end").is_some(), "now the end fades out");
}

#[gpui_kit::test]
fn opening_a_missing_note_or_a_tab_out_of_range_changes_nothing(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx);
    click(cx, "row-p:n-plan");
    window.update_in(cx, |w, window, cx| {
        w.open_note("n-missing", true, window, cx);
        w.show_tab(4, window, cx);
        w.close_tab(4, window, cx);
        w.cycle_tab(1, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(tabs(cx, &window), (ids(&["n-plan"]), 0));
    assert_eq!(shown(cx, &window).as_deref(), Some("n-plan"));
}

#[gpui_kit::test]
fn the_note_view_follows_the_window_theme(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx);
    click(cx, "row-p:n-plan");
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &LIGHT);
    window.update(cx, |w, cx| w.follow_appearance(WindowAppearance::Dark, cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &DARK);
}

#[gpui_kit::test]
fn the_column_follows_the_saved_width_and_alignment(cx: &mut TestAppContext) {
    let mut library = sample_library(NOW);
    library["settings"]["editorAlign"] = json!("left");
    library["settings"]["editorWidth"] = json!(480);
    let (cx, _window, _dir) = open_library(cx, library, (1280.0, 800.0));
    click(cx, "row-p:n-plan");
    let editor = bounds(cx, "editor");
    let column = bounds(cx, "editor-column");
    assert_eq!((column.left(), column.size.width), (editor.left(), px(480.0)));
}

#[gpui_kit::test]
fn a_full_width_column_fills_the_editor_and_a_right_one_hugs_its_right_side(cx: &mut TestAppContext) {
    let mut library = sample_library(NOW);
    library["settings"]["editorAlign"] = json!("right");
    library["settings"]["editorWidth"] = json!(0);
    library["settings"]["columnLayout"] = json!(3);
    let (cx, _window, _dir) = open_library(cx, library, (1280.0, 800.0));
    click(cx, "row-p:n-plan");
    let editor = bounds(cx, "editor");
    let column = bounds(cx, "editor-column");
    assert_eq!(column.size.width, editor.size.width - px(10.0));
    assert_eq!(column.right(), editor.right() - px(10.0));
}

#[gpui_kit::test]
fn ctrl_clicking_a_card_opens_it_in_a_new_tab(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx);
    let list = window.read_with(cx, |w, _| w.note_list().clone());
    list.update(cx, |l, cx| l.set_mode(notes_app::note_list::ListMode::Cards, cx));
    cx.run_until_parked();
    let (modifiers, _) = secondary(cx);
    click(cx, "card-n-plan");
    click_with(cx, "card-n-1on1", modifiers);
    assert_eq!(tabs(cx, &window), (ids(&["n-plan", "n-1on1"]), 1));
    click(cx, "card-n-groceries");
    assert_eq!(tabs(cx, &window), (ids(&["n-plan", "n-groceries"]), 1));
    assert_eq!(selected(cx, &window).as_deref(), Some("n-groceries"));
}

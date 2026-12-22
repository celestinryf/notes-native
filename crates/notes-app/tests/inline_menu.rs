use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::inline_menu::Choice;
use notes_app::library::{OpenLibrary, open};
use notes_app::live::{CREATE_FAILED, LiveNote, created_message};
use notes_app::window::NotesWindow;
use notes_core::inline_menu::BlockItem;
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

fn note(id: &str, title: &str, body: &str, updated: i64) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": updated })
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

fn garden() -> Vec<Value> {
    vec![
        note("n-ideas", "Ideas for the garden", "Ask the neighbour about the fence.\n\n", NOW - MINUTE),
        note("n-groceries", "Groceries", "- Milk", NOW - 7 * 60 * MINUTE),
        note("n-reading", "Reading list", "Books", NOW - 9 * 60 * MINUTE),
        json!({ "id": "n-gone", "title": "Grout repair", "body": "x", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW, "trashedAt": NOW }),
    ]
}

fn live_on(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Entity<LiveNote> {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    let live = view.read_with(cx, |v, _| v.live_note().cloned()).expect("a writable Markdown note opens rendered");
    live.update_in(cx, |live, window, cx| live.focus(window, cx));
    cx.run_until_parked();
    live
}

fn put_caret(cx: &mut VisualTestContext, live: &Entity<LiveNote>, at: usize) {
    live.update(cx, |live, cx| live.set_selection(at..at, cx));
    cx.run_until_parked();
}

fn end(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> usize {
    live.read_with(cx, |l, _| l.text().len())
}

fn type_text(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn text(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> String {
    live.read_with(cx, |l, _| l.text().to_owned())
}

fn caret(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> Range<usize> {
    live.read_with(cx, |l, _| l.selection())
}

fn titles(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> Option<Vec<String>> {
    live.read_with(cx, |l, _| l.menu().map(|m| m.items.iter().map(|i| i.title.to_string()).collect()))
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn open_menu_at_end(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, typed: &str) -> Entity<LiveNote> {
    let live = live_on(cx, window, "n-ideas");
    let at = end(cx, &live);
    put_caret(cx, &live, at);
    type_text(cx, typed);
    live
}

#[gpui_kit::test]
fn a_slash_opens_the_menu_and_down_down_enter_makes_a_heading_3(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "/");
    let shown = titles(cx, &live).expect("the block menu opens");
    assert_eq!(shown.len(), 13);
    assert_eq!(shown[0], "Heading 1");
    assert!(cx.debug_bounds("inline-menu").is_some(), "the menu is drawn");
    assert!(cx.debug_bounds("inline-item-0").is_some());
    keys(cx, "down down enter");
    assert_eq!(text(cx, &live), "Ask the neighbour about the fence.\n\n### ");
    assert_eq!(caret(cx, &live), 40..40);
    assert!(titles(cx, &live).is_none(), "choosing closes the menu");
    assert!(cx.debug_bounds("inline-menu").is_none());
}

#[gpui_kit::test]
fn typing_a_query_filters_and_up_wraps_to_the_last_item(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "/che");
    assert_eq!(titles(cx, &live).and_then(|t| t.first().cloned()).as_deref(), Some("Checklist"));
    keys(cx, "tab");
    assert_eq!(text(cx, &live), "Ask the neighbour about the fence.\n\n- [ ] ");
    type_text(cx, " /");
    let count = titles(cx, &live).map(|t| t.len()).unwrap_or_default();
    keys(cx, "up");
    let last = live.read_with(cx, |l, _| l.menu().map(|m| (m.active, m.items[m.active].choice.clone())));
    assert_eq!(last, Some((count - 1, Choice::Block(BlockItem::Link))));
}

#[gpui_kit::test]
fn escape_keeps_the_menu_closed_at_the_same_slash(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "/");
    keys(cx, "escape");
    assert!(titles(cx, &live).is_none());
    type_text(cx, "he");
    assert!(titles(cx, &live).is_none(), "the same slash stays dismissed");
    keys(cx, "enter");
    assert_eq!(text(cx, &live), "Ask the neighbour about the fence.\n\n/he\n\n", "Enter starts a new block while the menu is closed");
    type_text(cx, "/");
    assert!(titles(cx, &live).is_some(), "a new slash opens the menu again");
}

#[gpui_kit::test]
fn double_brackets_list_notes_and_enter_links_groceries(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "[[gro");
    assert_eq!(titles(cx, &live), Some(vec!["Groceries".to_owned(), "New note \"gro\"".to_owned()]), "the trashed Grout repair never shows");
    keys(cx, "enter");
    assert_eq!(text(cx, &live), "Ask the neighbour about the fence.\n\n[Groceries](note://n-groceries) ");
    assert!(titles(cx, &live).is_none());
}

#[gpui_kit::test]
fn an_empty_picker_lists_other_notes_by_last_edit(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "[[");
    assert_eq!(titles(cx, &live), Some(vec!["Groceries".to_owned(), "Reading list".to_owned()]));
    let keys_shown = live.read_with(cx, |l, _| l.menu().map(|m| m.items[0].keys.to_string()));
    assert_eq!(keys_shown.as_deref(), Some("7 hours ago"));
}

#[gpui_kit::test]
fn the_link_item_opens_the_picker(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "/link");
    keys(cx, "enter");
    assert_eq!(text(cx, &live), "Ask the neighbour about the fence.\n\n[[");
    assert_eq!(titles(cx, &live).map(|t| t.len()), Some(2), "the picker shows the other notes");
}

#[gpui_kit::test]
fn a_click_on_a_row_chooses_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "/");
    let quote = titles(cx, &live).and_then(|t| t.iter().position(|x| x == "Quote")).expect("Quote is listed");
    cx.run_until_parked();
    let row = cx.debug_bounds(Box::leak(format!("inline-item-{quote}").into_boxed_str())).expect("the Quote row is drawn");
    cx.simulate_click(row.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(text(cx, &live), "Ask the neighbour about the fence.\n\n> ");
}

#[gpui_kit::test]
fn the_new_note_row_creates_the_note_links_it_and_says_so(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "[[Compost");
    keys(cx, "up enter");
    let created = window.read_with(cx, |w, _| w.library().store.list(&Default::default(), None).into_iter().find(|n| n.title == "Compost").map(|n| n.id.clone()));
    let id = created.expect("the note is created");
    assert_eq!(text(cx, &live), format!("Ask the neighbour about the fence.\n\n[Compost](note://{id}) "));
    assert_eq!(toast(cx, &window), Some(created_message("Compost")));
    assert!(created_message("Compost").contains("click the link to open it."));
}

#[gpui_kit::test]
fn a_failed_create_closes_the_menu_shows_the_error_and_keeps_the_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let faults = Arc::new(Faults::default());
    let (cx, window) = window_on(cx, faulty(dir.path(), &faults));
    let live = open_menu_at_end(cx, &window, "[[Compost");
    let before = text(cx, &live);
    faults.writes.store(true, Ordering::SeqCst);
    faults.file_writes.store(true, Ordering::SeqCst);
    keys(cx, "up enter");
    assert!(titles(cx, &live).is_none(), "the menu closes");
    assert_eq!(text(cx, &live), before, "the text is unchanged");
    let shown = toast(cx, &window).unwrap_or_default();
    assert!(shown.starts_with(CREATE_FAILED), "{shown}");
    let left = window.read_with(cx, |w, _| w.library().store.list(&Default::default(), None).into_iter().any(|n| n.title == "Compost"));
    assert!(!left, "no half-made note is left in the library");
}

#[gpui_kit::test]
fn nothing_opens_inside_code(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n-code", "Code", "```\nls\n```\n", NOW)]));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = live_on(cx, &window, "n-code");
    put_caret(cx, &live, 6);
    type_text(cx, " /");
    assert!(titles(cx, &live).is_none());
}

#[gpui_kit::test]
fn a_read_only_library_has_no_editable_view_to_open_a_menu_in(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW));
    window.update_in(cx, |w, window, cx| w.open_note("n-ideas", false, window, cx));
    cx.run_until_parked();
    cx.simulate_input("/");
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    assert!(view.read_with(cx, |v, _| v.live_note().is_none()));
    assert!(cx.debug_bounds("inline-menu").is_none());
}

#[gpui_kit::test]
fn a_vault_note_links_with_a_wiki_link(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let root = dir.path().join("Garden vault");
    std::fs::create_dir_all(root.join("projects")).expect("the vault folders");
    let file = |id: &str, rel: &str, body: &str, folder: &str| {
        let path = root.join(rel);
        std::fs::write(&path, body).expect("the note file");
        let title = Path::new(rel).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": folder, "pinned": false, "vaultId": "v", "filePath": path.to_string_lossy(), "fileKind": "text", "createdAt": NOW, "updatedAt": NOW })
    };
    let folder = |id: &str, name: &str, parent: Option<&str>, path: &Path| json!({ "id": id, "name": name, "parentId": parent, "vaultId": "v", "dirPath": path.to_string_lossy(), "createdAt": NOW });
    let doc = json!({
        "schemaVersion": 2,
        "settings": {},
        "folders": [folder("f-v", "Garden vault", None, &root), folder("f-p", "projects", Some("f-v"), &root.join("projects"))],
        "vaults": [{ "id": "v", "name": "Garden vault", "path": root.to_string_lossy(), "remote": "", "autoSync": false, "syncMinutes": 5, "createdAt": NOW }],
        "notes": [file("n-home", "Garden home.md", "Beds: ", "f-v"), file("n-plan", "projects/Bed plan.md", "Four beds.", "f-p")]
    });
    write(dir.path(), &doc);
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = live_on(cx, &window, "n-home");
    let at = end(cx, &live);
    put_caret(cx, &live, at);
    type_text(cx, "[[bed");
    assert_eq!(titles(cx, &live).and_then(|t| t.first().cloned()).as_deref(), Some("Bed plan"));
    keys(cx, "enter");
    assert_eq!(text(cx, &live), "Beds: [[Bed plan]] ");
}

#[gpui_kit::test]
fn the_picker_shows_eight_notes_and_the_new_note_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let mut notes = garden();
    notes.extend((0..10).map(|i| note(&format!("n-bed-{i}"), &format!("Bed {i}"), "x", NOW - (20 + i) * MINUTE)));
    write(dir.path(), &library(notes));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "[[bed");
    let shown = titles(cx, &live).expect("the picker opens");
    assert_eq!(shown.len(), 9);
    assert_eq!(shown.last().map(String::as_str), Some("New note \"bed\""));
}

#[gpui_kit::test]
fn shift_enter_chooses_like_enter(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "/");
    keys(cx, "shift-down shift-enter");
    assert_eq!(text(cx, &live), "Ask the neighbour about the fence.\n\n## ");
}

#[gpui_kit::test]
fn a_stale_menu_changes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = open_menu_at_end(cx, &window, "/");
    let typed = end(cx, &live);
    live.update_in(cx, |live, window, cx| {
        live.apply(notes_core::source_edit::Edit { range: typed - 1..typed, text: "x".to_owned(), selection: typed..typed }, true, cx);
        live.choose(0, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(text(cx, &live), "Ask the neighbour about the fence.\n\nx", "the slash is gone, so no item is applied");
    assert!(titles(cx, &live).is_none());
}

#[gpui_kit::test]
fn a_table_cell_offers_only_date_and_link(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n-t", "Times", "| a | b |\n| --- | --- |\n| c | d |", NOW)]));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let live = live_on(cx, &window, "n-t");
    let at = text(cx, &live).len() - 2;
    put_caret(cx, &live, at);
    type_text(cx, " /");
    assert_eq!(titles(cx, &live), Some(vec!["Today's date".to_owned(), "Link to a note".to_owned()]));
}

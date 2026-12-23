use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui_kit::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::editor::{NoteView, SAVE_PAUSE, SaveState};
use notes_app::library::{OpenLibrary, open};
use notes_app::link_dialog::{LinkDialog, NO_MATCH, ONE_BLOCK, SELECT_FIRST};
use notes_app::live::LiveNote;
use notes_app::window::NotesWindow;
use notes_core::link_dialog::CURRENT_LINK_KEYS;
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
const BODY: &str = "Move the herbs before spring.";

fn note(id: &str, title: &str, body: &str, updated: i64) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": updated })
}

fn library(notes: Vec<Value>) -> Value {
    json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes })
}

fn garden() -> Vec<Value> {
    vec![
        note("n-ideas", "Ideas for the garden", BODY, NOW - MINUTE),
        note("n-groceries", "Groceries", "- Milk", NOW - 7 * 60 * MINUTE),
        note("n-reading", "Reading list", "Books", NOW - 9 * 60 * MINUTE),
        json!({ "id": "n-gone", "title": "Grout repair", "body": "x", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW, "trashedAt": NOW }),
    ]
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

fn live_on(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> (Entity<NoteView>, Entity<LiveNote>) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    let live = view.read_with(cx, |v, _| v.live_note().cloned()).expect("a writable Markdown note opens rendered");
    live.update_in(cx, |live, window, cx| live.focus(window, cx));
    cx.run_until_parked();
    (view, live)
}

fn select(cx: &mut VisualTestContext, live: &Entity<LiveNote>, range: Range<usize>) {
    live.update(cx, |live, cx| live.set_selection(range, cx));
    cx.run_until_parked();
}

fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn type_text(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn link_key(cx: &mut VisualTestContext) {
    let primary = cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd" } else { "ctrl" });
    keys(cx, &format!("{primary}-k"));
}

fn text(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> String {
    live.read_with(cx, |l, _| l.text().to_owned())
}

fn dialog(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> Option<Entity<LinkDialog>> {
    live.read_with(cx, |l, _| l.link_dialog().cloned()).filter(|d| d.read_with(cx, |d, _| d.is_open()))
}

fn labels(cx: &mut VisualTestContext, dialog: &Entity<LinkDialog>) -> Vec<String> {
    dialog.read_with(cx, |d, _| d.choices().iter().map(|c| c.label.clone()).collect())
}

fn field(cx: &mut VisualTestContext, dialog: &Entity<LinkDialog>) -> String {
    dialog.read_with(cx, |d, cx| d.input().read(cx).value().to_string())
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn words(word: &str) -> Range<usize> {
    let at = BODY.find(word).expect("the words");
    at..at + word.len()
}

#[gpui_kit::test]
fn ctrl_k_with_no_selection_and_no_link_shows_the_toast(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let (_, live) = live_on(cx, &window, "n-ideas");
    select(cx, &live, 3..3);
    link_key(cx);
    assert!(dialog(cx, &live).is_none());
    assert_eq!(toast(cx, &window).as_deref(), Some(SELECT_FIRST));
    assert_eq!(text(cx, &live), BODY);
}

#[gpui_kit::test]
fn a_selection_links_to_groceries_and_remove_link_restores_the_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let (_, live) = live_on(cx, &window, "n-ideas");
    select(cx, &live, words("before spring"));
    link_key(cx);
    let open = dialog(cx, &live).expect("the dialog opens");
    assert!(cx.debug_bounds("link-dialog").is_some());
    assert_eq!(field(cx, &open), "");
    assert_eq!(labels(cx, &open), ["Groceries", "Reading list"], "the open note and the trash never show");
    assert_eq!(open.read_with(cx, |d, _| d.active()), None, "nothing is chosen until you pick or type");
    assert!(cx.debug_bounds("link-remove-link").is_none(), "Remove link shows only on a link");
    type_text(cx, "gro");
    assert_eq!(labels(cx, &open), ["Groceries"]);
    assert_eq!(open.read_with(cx, |d, _| d.active()), Some(0));
    keys(cx, "enter");
    assert!(dialog(cx, &live).is_none(), "applying closes the dialog");
    assert_eq!(text(cx, &live), "Move the herbs [before spring](note://n-groceries).");
    assert_eq!(live.read_with(cx, |l, _| l.selection()), 16..29, "the linked text stays selected");
    assert!(cx.update(|window, cx| live.read(cx).focus_handle(cx).is_focused(window)), "the caret goes back to the note");

    select(cx, &live, 20..20);
    link_key(cx);
    let again = dialog(cx, &live).expect("the dialog opens on the link");
    assert_eq!(field(cx, &again), "Groceries", "a note link shows the note's title");
    assert_eq!(again.read_with(cx, |d, _| d.active()), Some(0), "the linked note is the active row");
    click(cx, "link-remove-link");
    assert!(dialog(cx, &live).is_none());
    assert_eq!(text(cx, &live), BODY);
}

#[gpui_kit::test]
fn a_web_address_comes_first_and_reopening_offers_the_current_link(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let (_, live) = live_on(cx, &window, "n-ideas");
    select(cx, &live, words("before spring"));
    link_key(cx);
    let open = dialog(cx, &live).expect("the dialog opens");
    type_text(cx, "https://example.com/trails");
    assert_eq!(labels(cx, &open), ["https://example.com/trails"]);
    keys(cx, "enter");
    assert_eq!(text(cx, &live), "Move the herbs [before spring](https://example.com/trails).");
    select(cx, &live, 18..18);
    link_key(cx);
    let again = dialog(cx, &live).expect("the dialog opens on the link");
    assert_eq!(field(cx, &again), "https://example.com/trails");
    let picked = again.read_with(cx, |d, cx| d.input().read(cx).selected_range());
    assert_eq!(picked, 0.."https://example.com/trails".len(), "the address is selected so typing replaces it");
    let first = again.read_with(cx, |d, _| d.choices().first().map(|c| c.keys.clone()));
    assert_eq!(first.as_deref(), Some(CURRENT_LINK_KEYS));
    assert!(cx.debug_bounds("link-remove-link").is_some());
    type_text(cx, "https://example.com/beds");
    keys(cx, "enter");
    assert_eq!(text(cx, &live), "Move the herbs [before spring](https://example.com/beds).", "only the destination changes");
}

#[gpui_kit::test]
fn escape_and_cancel_change_nothing_and_no_match_says_so(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let (_, live) = live_on(cx, &window, "n-ideas");
    select(cx, &live, words("herbs"));
    link_key(cx);
    let open = dialog(cx, &live).expect("the dialog opens");
    type_text(cx, "qqqq");
    assert!(labels(cx, &open).is_empty());
    assert_eq!(open.read_with(cx, |d, cx| d.empty_text(cx)), Some(NO_MATCH));
    assert!(cx.debug_bounds("link-empty").is_some());
    keys(cx, "enter");
    assert!(dialog(cx, &live).is_some(), "Enter with no row does nothing");
    keys(cx, "escape");
    assert!(dialog(cx, &live).is_none());
    assert_eq!(text(cx, &live), BODY);
    link_key(cx);
    assert!(dialog(cx, &live).is_some());
    keys(cx, "down");
    click(cx, "link-cancel");
    assert!(dialog(cx, &live).is_none());
    assert_eq!(text(cx, &live), BODY);
    assert_eq!(live.read_with(cx, |l, _| l.selection()), words("herbs"));
}

#[gpui_kit::test]
fn down_and_up_move_the_active_row_and_a_click_applies_one(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let (_, live) = live_on(cx, &window, "n-ideas");
    select(cx, &live, words("herbs"));
    link_key(cx);
    let open = dialog(cx, &live).expect("the dialog opens");
    keys(cx, "down");
    assert_eq!(open.read_with(cx, |d, _| d.active()), Some(0));
    keys(cx, "down down");
    assert_eq!(open.read_with(cx, |d, _| d.active()), Some(0), "Down wraps");
    keys(cx, "up");
    assert_eq!(open.read_with(cx, |d, _| d.active()), Some(1));
    click(cx, "link-choice-0");
    assert_eq!(text(cx, &live), "Move the [herbs](note://n-groceries) before spring.");
}

#[gpui_kit::test]
fn a_failed_save_after_applying_keeps_the_new_text_and_shows_the_error(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let faults = Arc::new(Faults::default());
    let (cx, window) = window_on(cx, faulty(dir.path(), &faults));
    let (view, live) = live_on(cx, &window, "n-ideas");
    faults.writes.store(true, Ordering::SeqCst);
    faults.appends.store(true, Ordering::SeqCst);
    faults.file_writes.store(true, Ordering::SeqCst);
    select(cx, &live, words("before spring"));
    link_key(cx);
    type_text(cx, "gro");
    keys(cx, "enter");
    cx.executor().advance_clock(SAVE_PAUSE + Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    let error = view.read_with(cx, |v, _| v.save_error().map(str::to_owned)).expect("the store's error is shown");
    assert!(error.starts_with("Could not save: "), "{error}");
    assert!(cx.debug_bounds("status-error").is_some());
    assert_eq!(text(cx, &live), "Move the herbs [before spring](note://n-groceries).");
}

#[gpui_kit::test]
fn a_read_only_note_has_no_link_dialog(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW));
    window.update_in(cx, |w, window, cx| w.open_note("n-ideas", false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    assert!(view.read_with(cx, |v, _| v.live_note().is_none()), "a read-only note is not edited in place");
    link_key(cx);
    assert!(cx.debug_bounds("link-dialog").is_none());
    assert_ne!(toast(cx, &window).as_deref(), Some(SELECT_FIRST));
}

#[gpui_kit::test]
fn ctrl_k_right_after_typing_a_link_finds_it_before_the_parse_lands(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let (_, live) = live_on(cx, &window, "n-ideas");
    let range = words("before spring");
    live.update_in(cx, |live, window, cx| {
        live.set_selection(range.clone(), cx);
        live.type_text("[before spring](https://example.com/trails)", cx);
        live.set_selection(range.start + 3..range.start + 3, cx);
        live.open_link_dialog(window, cx);
    });
    cx.run_until_parked();
    let open = dialog(cx, &live).expect("the dialog opens on the new link");
    assert_eq!(field(cx, &open), "https://example.com/trails");
    assert!(open.read_with(cx, |d, _| d.has_remove()));
    assert_ne!(toast(cx, &window).as_deref(), Some(SELECT_FIRST));
}

#[gpui_kit::test]
fn note_shortcuts_and_a_backdrop_click_do_nothing_while_the_dialog_is_open(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let (_, live) = live_on(cx, &window, "n-ideas");
    select(cx, &live, 0..0);
    type_text(cx, "So. ");
    let typed = text(cx, &live);
    select(cx, &live, words("herbs").start + 4..words("herbs").end + 4);
    link_key(cx);
    assert!(dialog(cx, &live).is_some());
    let primary = cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd" } else { "ctrl" });
    keys(cx, &format!("{primary}-z {primary}-b {primary}-i alt-enter"));
    assert_eq!(text(cx, &live), typed, "undo, bold, italic and open-link stay with the dialog");
    assert!(dialog(cx, &live).is_some());
    let corner = cx.debug_bounds("link-backdrop").expect("the backdrop is drawn").origin;
    cx.simulate_click(corner + gpui_kit::point(px(4.0), px(4.0)), Modifiers::none());
    cx.run_until_parked();
    assert!(dialog(cx, &live).is_some(), "a click outside does not close it, as in notes-app");
    type_text(cx, "gro");
    keys(cx, "enter");
    assert_eq!(text(cx, &live), "So. Move the [herbs](note://n-groceries) before spring.");
}

#[gpui_kit::test]
fn a_selection_across_paragraphs_says_to_select_inside_one(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n-two", "Two", "First para\n\nSecond para", NOW), note("n-other", "Other", "x", NOW)]));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let (_, live) = live_on(cx, &window, "n-two");
    select(cx, &live, 6..18);
    link_key(cx);
    assert!(dialog(cx, &live).is_none());
    assert_eq!(toast(cx, &window).as_deref(), Some(ONE_BLOCK));
    assert_eq!(text(cx, &live), "First para\n\nSecond para");
}

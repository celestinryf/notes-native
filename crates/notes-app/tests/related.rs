use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::editor::{NoteView, SAVE_PAUSE};
use notes_app::library::{OpenLibrary, open};
use notes_app::live::LiveNote;
use notes_app::related::{REFRESH_PAUSE, RelatedPanel};
use notes_app::window::NotesWindow;
use notes_core::store::{Related, Store};
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;
const PLAN: &str = "aaaa0001-0000-4000-8000-000000000001";
const SEEDS: &str = "aaaa0002-0000-4000-8000-000000000002";
const SHED: &str = "aaaa0003-0000-4000-8000-000000000003";
const BEDS: &str = "aaaa0004-0000-4000-8000-000000000004";
const ALONE: &str = "aaaa0005-0000-4000-8000-000000000005";
const OLD: &str = "aaaa0006-0000-4000-8000-000000000006";
const SECRET: &str = "aaaa0007-0000-4000-8000-000000000007";
const GONE: &str = "aaaa0008-0000-4000-8000-000000000008";
const LOOSE: &str = "aaaa0009-0000-4000-8000-000000000009";

fn note(id: &str, title: &str, body: &str, tags: &[&str], updated: i64) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": tags, "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": updated })
}

fn library(notes: Vec<Value>) -> Value {
    json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes })
}

fn garden() -> Vec<Value> {
    let mut trashed = note(OLD, "Old plan", "See [plan](note://aaaa0001-0000-4000-8000-000000000001)", &["garden"], NOW - 3 * MINUTE);
    trashed["trashedAt"] = json!(NOW);
    let mut secret = note(SECRET, "Seed vault", "", &["garden"], NOW - 4 * MINUTE);
    secret["lock"] = json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" });
    vec![
        note(
            PLAN,
            "Garden plan",
            "Buy [seeds](note://aaaa0002-0000-4000-8000-000000000002) and fix [gate](note://aaaa0008-0000-4000-8000-000000000008).",
            &["garden", "spring"],
            NOW - MINUTE,
        ),
        note(SEEDS, "Seeds", "Tomatoes", &[], NOW - 2 * MINUTE),
        note(SHED, "Shed", "Tools for the [plan](note://aaaa0001-0000-4000-8000-000000000001)", &[], NOW - 5 * MINUTE),
        note(BEDS, "Raised beds", "Cedar", &["garden", "spring"], NOW - 6 * MINUTE),
        note(ALONE, "Alone", "Nothing here", &[], NOW - 7 * MINUTE),
        note(LOOSE, "Loose notes", "See [old](note://aaaa0006-0000-4000-8000-000000000006)", &[], NOW - 8 * MINUTE),
        trashed,
        secret,
    ]
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn start(cx: &mut TestAppContext) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, writable(dir.path()));
    (cx, window, dir)
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Entity<NoteView> {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    window.read_with(cx, |w, _| w.note_view().clone())
}

fn panel(cx: &mut VisualTestContext, view: &Entity<NoteView>) -> Entity<RelatedPanel> {
    view.read_with(cx, |v, _| v.related().clone())
}

fn related(cx: &mut VisualTestContext, view: &Entity<NoteView>) -> Option<Related> {
    let panel = panel(cx, view);
    panel.read_with(cx, |p, _| p.related().cloned())
}

fn titles(items: &[notes_core::store::RelatedItem]) -> Vec<&str> {
    items.iter().map(|i| i.title.as_str()).collect()
}

fn open_id(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.note_view().read(cx).note().map(|n| n.id.clone()))
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn wait(cx: &mut VisualTestContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_panel_lists_links_out_links_in_and_shared_tags(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx);
    let view = show(cx, &window, PLAN);
    let found = related(cx, &view).expect("the panel has rows");
    assert_eq!(titles(&found.outgoing), ["Seeds", "Deleted note"]);
    assert_eq!((found.outgoing[1].id.as_str(), found.outgoing[1].missing), (GONE, Some(true)));
    assert_eq!(titles(&found.incoming), ["Shed"], "the trashed note does not link in");
    assert_eq!(titles(&found.by_tags), ["Raised beds", "Seed vault"], "more shared tags come first");
    assert_eq!(found.by_tags[1].locked, Some(true));
    assert_eq!(found.by_tags[0].shared_tags.as_deref(), Some(&["garden".to_owned(), "spring".to_owned()][..]));
    for selector in ["related-panel", "related-out", "related-in", "related-tags", "related-out-0", "related-out-1", "related-in-0", "related-tags-0", "related-tags-1"] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} is drawn");
    }
}

#[gpui_kit::test]
fn a_click_opens_the_note_and_a_missing_link_does_nothing(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx);
    show(cx, &window, PLAN);
    click(cx, "related-out-1");
    assert_eq!(open_id(cx, &window).as_deref(), Some(PLAN), "a link to a deleted note opens nothing");
    click(cx, "related-out-0");
    assert_eq!(open_id(cx, &window).as_deref(), Some(SEEDS));
}

#[gpui_kit::test]
fn each_group_hides_when_empty_and_the_panel_hides_when_all_are(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx);
    let view = show(cx, &window, SEEDS);
    let found = related(cx, &view).expect("rows");
    assert!(found.outgoing.is_empty() && found.by_tags.is_empty());
    assert_eq!(titles(&found.incoming), ["Garden plan"]);
    assert!(cx.debug_bounds("related-in").is_some());
    assert!(cx.debug_bounds("related-out").is_none());
    assert!(cx.debug_bounds("related-tags").is_none());
    let view = show(cx, &window, ALONE);
    assert!(!panel(cx, &view).read_with(cx, |p, _| p.is_shown()));
    assert!(cx.debug_bounds("related-panel").is_none());
}

#[gpui_kit::test]
fn a_trashed_note_has_no_panel(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx);
    let view = show(cx, &window, OLD);
    assert_eq!(open_id(cx, &window).as_deref(), Some(OLD));
    assert_eq!(related(cx, &view), None);
    assert!(cx.debug_bounds("related-panel").is_none());
}

#[gpui_kit::test]
fn the_panel_refreshes_400_ms_after_the_note_is_saved(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx);
    let view = show(cx, &window, ALONE);
    let live: Entity<LiveNote> = view.read_with(cx, |v, _| v.live_note().cloned()).expect("rendered and writable");
    live.update_in(cx, |live, window, cx| {
        live.focus(window, cx);
        let end = live.text().len();
        live.set_selection(end..end, cx);
        live.type_text(" [beds](note://aaaa0004-0000-4000-8000-000000000004)", cx);
    });
    cx.run_until_parked();
    wait(cx, SAVE_PAUSE);
    assert!(!panel(cx, &view).read_with(cx, |p, _| p.is_shown()), "nothing yet right after the save");
    wait(cx, REFRESH_PAUSE - Duration::from_millis(1));
    assert!(!panel(cx, &view).read_with(cx, |p, _| p.is_shown()), "still waiting");
    wait(cx, Duration::from_millis(1));
    let found = related(cx, &view).expect("rows");
    assert_eq!(titles(&found.outgoing), ["Raised beds"]);
    assert!(cx.debug_bounds("related-out-0").is_some());
}

#[gpui_kit::test]
fn a_read_only_library_shows_the_panel_under_the_rendered_note(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(garden()));
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW));
    let view = show(cx, &window, PLAN);
    assert!(view.read_with(cx, |v, _| v.live_note().is_none()));
    let found = related(cx, &view).expect("rows");
    assert_eq!(titles(&found.outgoing), ["Seeds", "Deleted note"]);
}

#[gpui_kit::test]
fn a_link_to_a_trashed_note_is_marked_in_the_trash_and_still_opens(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx);
    let view = show(cx, &window, LOOSE);
    let found = related(cx, &view).expect("rows");
    assert_eq!(titles(&found.outgoing), ["Old plan"]);
    assert_eq!(found.outgoing[0].trashed, Some(true));
    click(cx, "related-out-0");
    assert_eq!(open_id(cx, &window).as_deref(), Some(OLD));
}

#[gpui_kit::test]
fn a_plain_text_note_gets_the_panel_too(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let mut notes = garden();
    let path = dir.path().join("list.txt");
    std::fs::write(&path, "see note://aaaa0002-0000-4000-8000-000000000002").expect("the text file");
    notes.push(json!({ "id": "aaaa000a-0000-4000-8000-00000000000a", "title": "List", "body": "see note://aaaa0002-0000-4000-8000-000000000002", "tags": [], "folderId": null, "pinned": false, "filePath": path.to_string_lossy(), "fileKind": "text", "createdAt": NOW, "updatedAt": NOW }));
    write(dir.path(), &library(notes));
    let (cx, window) = window_on(cx, writable(dir.path()));
    let view = show(cx, &window, "aaaa000a-0000-4000-8000-00000000000a");
    let found = related(cx, &view).expect("rows");
    assert_eq!(titles(&found.outgoing), ["Seeds"]);
    assert!(cx.debug_bounds("related-panel").is_some());
}

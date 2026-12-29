use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{Bounds, Entity, Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size};
use notes_app::dashboard::{
    CARD_GAP, DashboardPage, PICTURES_KEPT, PageRow, PreviewText, SORT_LABELS, SORTS, Section, columns, kept_places, moved, notes_count, preview_text, slot_across,
};
use notes_app::library::{LIBRARY_FILE, OpenLibrary, SharedLibrary, open};
use notes_app::rendered::LinkTarget;
use notes_app::sidebar::View;
use notes_app::theme::{CARD_LG_W, CARD_MD_W, CARD_SM_W, LIGHT};
use notes_app::window::{NOT_RECORDED, NOT_SAVED, NotesWindow};
use notes_core::attachments::{ATTACHMENTS_DIR, data_uri};
use notes_core::bot::ScopeKind;
use notes_core::dashboard::{CardSize, DashboardSort, DashboardView, Layout, RECENT_FILE, Recent};
use notes_core::store::{NotePatch, Store};
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;
#[path = "support/sample_png.rs"]
mod sample_png;

use libraries::{open_at, write};
use sample_png::{sample_png, write_sample_png};

const NOW: i64 = 1_797_724_800_000;
const HOUR: i64 = 60 * 60 * 1000;
const PRIMARY: Modifiers = if cfg!(target_os = "macos") {
    Modifiers { control: false, alt: false, shift: false, platform: true, function: false }
} else {
    Modifiers { control: true, alt: false, shift: false, platform: false, function: false }
};

fn folder(id: &str, name: &str, parent: Option<&str>) -> Value {
    json!({ "id": id, "name": name, "parentId": parent, "createdAt": NOW - 90 * HOUR })
}

fn note(id: &str, title: &str, folder: &str, body: &str, created: i64, updated: i64) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": folder, "pinned": false, "createdAt": NOW - created * HOUR, "updatedAt": NOW - updated * HOUR })
}

fn trips() -> Value {
    let mut star = note("star", "Season plan", "trips", "Book the hut.", 50, 40);
    star["pinned"] = json!(true);
    json!({
        "schemaVersion": 1,
        "settings": {},
        "folders": [folder("trips", "Trips", None), folder("routes", "Routes", Some("trips")), folder("winter", "Winter", Some("routes")), folder("empty", "Empty", None)],
        "vaults": [],
        "notes": [
            note("b", "Bread", "trips", "Flour and water.", 10, 1),
            note("c", "Costs", "trips", "Hut 240.", 30, 2),
            note("a", "Apples", "trips", "Four of them.", 20, 3),
            star,
            note("north", "North loop", "routes", "Eleven kilometres.", 5, 30),
            note("snow", "Snow gear", "winter", "Skins and wax.", 6, 31),
        ],
    })
}

fn with_notes(mut library: Value, more: Vec<Value>) -> Value {
    if let Some(notes) = library["notes"].as_array_mut() {
        notes.extend(more);
    }
    library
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
    cx.simulate_resize(size(px(1400.0), px(1000.0)));
    cx.run_until_parked();
    (cx, view)
}

fn start(cx: &mut TestAppContext, library: Value) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library);
    let (cx, window) = window_on(cx, writable(dir.path()));
    (cx, window, dir)
}

fn start_on<'a>(cx: &'a mut TestAppContext, library: Value, folder: &str) -> (&'a mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    let (cx, window, dir) = start(cx, library);
    show(cx, &window, folder);
    (cx, window, dir)
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, folder: &str) {
    window.update_in(cx, |w, window, cx| w.open_dashboard(folder, window, cx));
    cx.run_until_parked();
}

fn page(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<DashboardPage> {
    window.read_with(cx, |w, _| w.dashboard().clone())
}

fn folder_shown(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    page(cx, window).read_with(cx, |p, _| p.folder().map(str::to_owned))
}

fn ids(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, section: Section) -> Vec<String> {
    page(cx, window).read_with(cx, |p, _| p.ids(section))
}

fn change(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, edit: impl FnOnce(&mut DashboardPage, &mut gpui_kit::Context<DashboardPage>)) {
    page(cx, window).update(cx, edit);
    cx.run_until_parked();
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.to_owned().leak())
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    drawn(cx, selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn click_with(cx: &mut VisualTestContext, selector: &str, modifiers: Modifiers) {
    let at = bounds(cx, selector).center();
    cx.simulate_click(at, modifiers);
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    click_with(cx, selector, Modifiers::none());
}

fn press(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn primary(key: &str) -> String {
    format!("{}-{key}", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" })
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    pick_up(cx, from, to);
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

fn pick_up(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(from + point(px(12.0), px(12.0)), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

fn saved_view(dir: &Path, folder: &str) -> DashboardView {
    Store::new(dir).load().view_of(folder)
}

fn open_note(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
}

fn note_shown(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| if w.dashboard().read(cx).is_open() { None } else { w.tabs().current().map(str::to_owned) })
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn run(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, command: &str) {
    window.update_in(cx, |w, window, cx| w.run_command(command, window, cx));
    cx.run_until_parked();
}

#[test]
fn as_many_cards_as_fit_make_a_row_and_never_less_than_one() {
    assert_eq!(columns(px(3.0 * 220.0 + 2.0 * 16.0), CARD_MD_W), 3);
    assert_eq!(columns(px(3.0 * 220.0 + 2.0 * 16.0 - 1.0), CARD_MD_W), 2);
    assert_eq!(columns(px(1.0), CARD_LG_W), 1);
}

#[test]
fn a_drop_lands_before_or_after_the_card_by_the_half_it_is_on() {
    let step = CARD_SM_W + CARD_GAP;
    assert_eq!(slot_across(px(-40.0), CARD_SM_W, 3), 0);
    assert_eq!(slot_across(px(79.0), CARD_SM_W, 3), 0);
    assert_eq!(slot_across(px(81.0), CARD_SM_W, 3), 1);
    assert_eq!(slot_across(step + px(79.0), CARD_SM_W, 3), 1);
    assert_eq!(slot_across(step + px(81.0), CARD_SM_W, 3), 2);
    assert_eq!(slot_across(step * 9.0, CARD_SM_W, 3), 3);
}

#[test]
fn moving_an_id_keeps_every_other_one_in_order() {
    let ids: Vec<String> = ["a", "b", "c", "d"].map(str::to_owned).to_vec();
    for from in 0..ids.len() {
        for slot in 0..=ids.len() {
            let next = moved(&ids, &ids[from], slot);
            if slot == from || slot == from + 1 {
                assert_eq!(next, None, "{from} to {slot} stays where it is");
                continue;
            }
            let next = next.unwrap_or_else(|| panic!("{from} to {slot} moves"));
            assert_eq!(next.iter().position(|i| *i == ids[from]), Some(if slot > from { slot - 1 } else { slot }));
            let rest = |list: &[String]| list.iter().filter(|i| **i != ids[from]).cloned().collect::<Vec<_>>();
            assert_eq!(rest(&next), rest(&ids));
        }
    }
    assert_eq!(moved(&ids, "gone", 0), None);
    assert_eq!(moved(&ids, "a", 9), None);
}

#[test]
fn an_order_keeps_the_places_of_what_is_out_of_sight() {
    let list = |text: &str| text.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(kept_places(&list("a gone b c"), list("c a b")), list("c gone a b"));
    assert_eq!(kept_places(&list("gone a"), list("new a")), list("gone new a"), "a note without a place goes in where it was dropped");
    assert_eq!(kept_places(&[], list("b a")), list("b a"));
}

#[test]
fn a_tile_counts_one_note_or_many() {
    assert_eq!([notes_count(0), notes_count(1), notes_count(12)], ["0 notes", "1 note", "12 notes"]);
}

fn note_of(raw: Value) -> notes_core::model::Note {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [raw] }));
    let store = Store::new(dir.path()).load();
    store.library.notes.first().map(|n| (**n).clone()).expect("the note loads")
}

#[test]
fn a_card_shows_prose_for_markdown_lines_for_files_and_nothing_for_a_locked_note() {
    let markdown = note_of(note("m", "Plan", "trips", "# Plan\n\nBook **the hut**.\n\n- one\n- two", 1, 1));
    assert_eq!(preview_text(&markdown), PreviewText::Prose("Book the hut. one, two".into()));
    let mut code = note("k", "trail.js", "trips", "const a = 1;\n  return a;", 1, 1);
    code["filePath"] = json!("/notes/trail.js");
    code["fileKind"] = json!("text");
    assert_eq!(preview_text(&note_of(code.clone())), PreviewText::Code(vec!["const a = 1;".into(), "  return a;".into()]));
    code["filePath"] = json!("/notes/list.txt");
    assert_eq!(preview_text(&note_of(code)), PreviewText::Lines(vec!["const a = 1;".into(), "  return a;".into()]));
    let mut locked = note("l", "Diary", "trips", "", 1, 1);
    locked["lock"] = json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" });
    assert_eq!(preview_text(&note_of(locked)), PreviewText::Prose("".into()));
}

#[gpui_kit::test]
fn clicking_a_folder_in_the_sidebar_shows_its_page_in_place_of_the_note(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, trips());
    open_note(cx, &window, "north");
    assert!(drawn(cx, "note-view").is_some());
    click(cx, "folder-trips");
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("trips"));
    assert!(drawn(cx, "dashboard").is_some());
    assert!(drawn(cx, "note-view").is_none());
    assert!(drawn(cx, "dash-path").is_none(), "a top-level folder has nowhere above it to go");
    assert_eq!(ids(cx, &window, Section::Pinned), ["star"]);
    assert_eq!(ids(cx, &window, Section::Contents), ["routes", "b", "c", "a"]);
    for selector in ["dash-heading-pinned", "dash-heading-recent", "dash-heading-contents", "dash-pinned-star", "dash-contents-routes", "dash-tile-routes", "dash-text-contents-b"]
    {
        assert!(drawn(cx, selector).is_some(), "{selector} is drawn");
    }
    click(cx, "view-all");
    assert_eq!(folder_shown(cx, &window), None, "another view puts the page away");
    assert_eq!(note_shown(cx, &window).as_deref(), Some("north"), "the open note is still there");
    assert!(drawn(cx, "note-view").is_some());
}

#[gpui_kit::test]
fn empty_sections_are_left_out_and_an_empty_folder_says_so(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "winter");
    assert!(drawn(cx, "dash-heading-pinned").is_none());
    assert!(drawn(cx, "dash-heading-contents").is_some());
    show(cx, &window, "empty");
    assert!(drawn(cx, "dash-empty").is_some());
    for selector in ["dash-heading-pinned", "dash-heading-recent", "dash-heading-contents"] {
        assert!(drawn(cx, selector).is_none(), "{selector} is hidden");
    }
}

#[gpui_kit::test]
fn recently_opened_fills_one_row_at_most(cx: &mut TestAppContext) {
    let more = (0..12).map(|i| note(&format!("n{i}"), &format!("Note {i}"), "trips", "", 60, 60)).collect();
    let (cx, window, _dir) = start_on(cx, with_notes(trips(), more), "trips");
    let recent_rows = |cx: &mut VisualTestContext| {
        page(cx, &window).read_with(cx, |p, _| p.rows().iter().filter(|row| matches!(row, PageRow::Cells { section: Section::Recent, .. })).copied().collect::<Vec<_>>())
    };
    let [PageRow::Cells { len, .. }] = recent_rows(cx)[..] else { panic!("one row of recent notes") };
    assert!(len > 1, "the row is as wide as the page");
    change(cx, &window, |p, cx| p.set_layout(Layout::List, cx));
    assert_eq!(recent_rows(cx), [PageRow::Cells { section: Section::Recent, start: 0, len: 1 }]);
}

#[gpui_kit::test]
fn the_size_switch_changes_the_card_widths_and_is_kept(cx: &mut TestAppContext) {
    let (cx, _window, dir) = start_on(cx, trips(), "trips");
    for (button, width, size) in [("dash-small", CARD_SM_W, CardSize::Small), ("dash-large", CARD_LG_W, CardSize::Large), ("dash-medium", CARD_MD_W, CardSize::Medium)] {
        click(cx, button);
        assert_eq!(bounds(cx, "dash-contents-b").size.width, width);
        let preview = bounds(cx, "dash-text-contents-b").size;
        assert_eq!((preview.width, preview.height), (width, width * 0.75), "the preview is 4:3");
        assert_eq!(bounds(cx, "dash-tile-routes").size, preview, "a folder tile is as big as a card");
        assert_eq!(saved_view(dir.path(), "trips").size, size);
    }
    let gap = bounds(cx, "dash-contents-b").left() - bounds(cx, "dash-contents-routes").right();
    assert_eq!(gap, CARD_GAP);
}

#[gpui_kit::test]
fn the_layout_switch_draws_rows_and_is_kept(cx: &mut TestAppContext) {
    let (cx, window, dir) = start_on(cx, trips(), "trips");
    click(cx, "dash-list");
    let (first, second) = (bounds(cx, "dash-contents-b"), bounds(cx, "dash-contents-c"));
    assert_eq!((first.size.height, second.top()), (px(32.0), first.bottom()));
    assert!(drawn(cx, "dash-size").is_none(), "rows have one size, so the size switch goes away");
    assert_eq!(saved_view(dir.path(), "trips").layout, Layout::List);
    assert_eq!(saved_view(dir.path(), "routes").layout, Layout::List, "a subfolder looks like the folder above it");
    assert_eq!(saved_view(dir.path(), "empty").layout, Layout::Grid);
    click(cx, "dash-grid");
    assert_eq!(bounds(cx, "dash-contents-b").size.width, CARD_MD_W);
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("trips"));
}

#[gpui_kit::test]
fn each_sort_orders_the_page_and_is_kept(cx: &mut TestAppContext) {
    let (cx, window, dir) = start_on(cx, trips(), "trips");
    let expected = [
        (DashboardSort::Created, vec!["routes", "b", "a", "c"]),
        (DashboardSort::Title, vec!["routes", "a", "b", "c"]),
        (DashboardSort::TitleDesc, vec!["routes", "c", "b", "a"]),
        (DashboardSort::Updated, vec!["routes", "b", "c", "a"]),
        (DashboardSort::Manual, vec!["b", "c", "a", "routes", "star"]),
    ];
    for (sort, order) in expected {
        let at = SORTS.iter().position(|s| *s == sort).expect("every sort is offered");
        click(cx, "dash-sort-trigger");
        click(cx, &format!("dash-sort-option-{at}"));
        assert_eq!(ids(cx, &window, Section::Contents), order, "{}", SORT_LABELS[at]);
        assert_eq!(saved_view(dir.path(), "trips").sort, sort);
        assert!(drawn(cx, "dash-sort-menu").is_none(), "the menu closes on a choice");
    }
    window.update(cx, |w, _| assert_eq!(w.library().store.view_of("trips").sort, DashboardSort::Manual));
}

#[gpui_kit::test]
fn last_opened_puts_the_note_opened_last_first(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &trips());
    let mut opened = writable(dir.path());
    opened.store.note_opened("c").expect("recorded");
    opened.store.note_opened("a").expect("recorded");
    let (cx, window) = window_on(cx, opened);
    show(cx, &window, "trips");
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Opened, cx));
    assert_eq!(ids(cx, &window, Section::Contents), ["routes", "a", "c", "b"]);
    assert_eq!(ids(cx, &window, Section::Recent), ["a", "c"]);
}

fn recorded(dir: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(dir.join(RECENT_FILE)) else { return Vec::new() };
    Recent::parse(&text).expect("a list of opened notes").0.into_iter().map(|opened| opened.id).collect()
}

#[gpui_kit::test]
fn opening_a_note_puts_it_first_in_recently_opened(cx: &mut TestAppContext) {
    let (cx, window, dir) = start_on(cx, trips(), "trips");
    assert!(recorded(dir.path()).is_empty(), "showing a page opens no note");
    click(cx, "dash-contents-b");
    assert_eq!(note_shown(cx, &window).as_deref(), Some("b"));
    show(cx, &window, "trips");
    assert_eq!(ids(cx, &window, Section::Recent), ["b"]);
    click_with(cx, "dash-contents-c", PRIMARY);
    show(cx, &window, "trips");
    assert_eq!(ids(cx, &window, Section::Recent), ["c", "b"]);
    click(cx, "dash-recent-b");
    show(cx, &window, "trips");
    assert_eq!(ids(cx, &window, Section::Recent), ["b", "c"]);
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Opened, cx));
    assert_eq!(ids(cx, &window, Section::Contents), ["routes", "b", "c", "a"]);
    assert_eq!(recorded(dir.path()), ["b", "c"], "kept for the next start");
    let next: Vec<String> = Store::new(dir.path()).load().dashboard("trips").expect("the folder").recent.into_iter().map(|row| row.id).collect();
    assert_eq!(next, ["b", "c"], "read at the next start");
}

#[gpui_kit::test]
fn opening_from_the_list_a_link_and_the_palette_is_recorded(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx, trips());
    let row = window.read_with(cx, |w, cx| w.note_list().read(cx).rows().iter().find(|row| row.key.ends_with("star")).map(|row| row.key.clone()));
    click(cx, &format!("row-{}", row.expect("the note has a row")));
    assert_eq!(recorded(dir.path()), ["star"]);
    window.update_in(cx, |w, window, cx| w.follow_link(LinkTarget::Href("note://north".to_owned()), window, cx));
    cx.run_until_parked();
    assert_eq!(recorded(dir.path()), ["north", "star"]);
    press(cx, &primary("p"));
    cx.simulate_input("Snow gear");
    cx.run_until_parked();
    press(cx, "enter");
    assert_eq!(recorded(dir.path()), ["snow", "north", "star"]);
}

#[gpui_kit::test]
fn going_to_a_tab_is_recorded(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx, trips());
    for id in ["a", "b", "c"] {
        window.update_in(cx, |w, window, cx| w.open_note(id, true, window, cx));
    }
    cx.run_until_parked();
    assert_eq!(recorded(dir.path()), ["c", "b", "a"]);
    click(cx, "tab-0");
    assert_eq!(recorded(dir.path()), ["a", "c", "b"]);
    press(cx, &primary("shift-tab"));
    assert_eq!(recorded(dir.path()), ["c", "a", "b"]);
    show(cx, &window, "trips");
    click(cx, "tab-1");
    assert_eq!(note_shown(cx, &window).as_deref(), Some("b"));
    assert_eq!(recorded(dir.path()), ["b", "c", "a"]);
    std::fs::remove_file(dir.path().join(RECENT_FILE)).expect("the record was there");
    show(cx, &window, "trips");
    click(cx, "tab-1");
    assert_eq!(recorded(dir.path()), ["b", "c", "a"], "the tab the page covered");
}

#[gpui_kit::test]
fn a_note_that_shows_on_its_own_is_not_recorded(cx: &mut TestAppContext) {
    let mut library = trips();
    library["settings"]["panes"] = json!({ "left": { "ids": ["a", "b", "c"], "current": "b" } });
    let (cx, window, dir) = start(cx, library);
    assert_eq!(note_shown(cx, &window).as_deref(), Some("b"));
    assert!(recorded(dir.path()).is_empty(), "the tabs of the last time");
    show(cx, &window, "trips");
    press(cx, &primary("w"));
    assert_eq!(note_shown(cx, &window).as_deref(), Some("b"));
    assert!(recorded(dir.path()).is_empty(), "the note under a page that closed");
    press(cx, &primary("w"));
    assert_eq!(note_shown(cx, &window).as_deref(), Some("c"));
    assert!(recorded(dir.path()).is_empty(), "the tab next to one that closed");
    window.update_in(cx, |w, window, cx| w.trash_note("c", window, cx));
    cx.run_until_parked();
    assert!(note_shown(cx, &window).is_some_and(|id| id != "c"));
    assert!(recorded(dir.path()).is_empty(), "the note after a deleted one");
    window.update_in(cx, |w, window, cx| w.open_note("c", false, window, cx));
    cx.run_until_parked();
    assert_eq!(note_shown(cx, &window).as_deref(), Some("c"));
    assert!(recorded(dir.path()).is_empty(), "a note in the trash");
    assert_eq!(toast(cx, &window).filter(|m| m.starts_with(NOT_RECORDED)), None);
}

#[gpui_kit::test]
fn a_read_only_library_opens_notes_and_records_none(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &trips());
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW));
    let refused = |cx: &mut VisualTestContext| window.read_with(cx, |w, _| w.library().disk.as_ref().map(|disk| disk.refused()).unwrap_or_default());
    let before = refused(cx);
    open_note(cx, &window, "a");
    assert_eq!(note_shown(cx, &window).as_deref(), Some("a"));
    assert_eq!(refused(cx), before, "no write was even tried");
    assert_eq!(toast(cx, &window), None);
}

#[gpui_kit::test]
fn a_record_that_cannot_be_saved_says_so_once_and_the_note_still_opens(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx, trips());
    let file = dir.path().join(RECENT_FILE);
    let hide_toast = |cx: &mut VisualTestContext| {
        window.update(cx, |w, cx| w.toast().clone().update(cx, |toast, cx| toast.hide(cx)));
        cx.run_until_parked();
    };
    let told = |cx: &mut VisualTestContext| toast(cx, &window).is_some_and(|m| m.starts_with(NOT_RECORDED));
    std::fs::create_dir(&file).expect("a folder in the place of the file");
    open_note(cx, &window, "a");
    assert_eq!(note_shown(cx, &window).as_deref(), Some("a"));
    assert!(told(cx));
    hide_toast(cx);
    window.update_in(cx, |w, window, cx| w.trash_note("star", window, cx));
    for id in ["star", "b"] {
        hide_toast(cx);
        open_note(cx, &window, id);
        assert_eq!(note_shown(cx, &window).as_deref(), Some(id));
        assert!(!told(cx), "once is enough");
    }
    std::fs::remove_dir(&file).expect("the folder goes away");
    open_note(cx, &window, "c");
    assert_eq!(recorded(dir.path()), ["c"]);
    std::fs::remove_file(&file).expect("the file was there");
    std::fs::create_dir(&file).expect("a folder in its place");
    open_note(cx, &window, "a");
    assert!(told(cx), "it stopped working again");
}

#[gpui_kit::test]
fn a_copy_that_opens_without_a_record_gives_the_reason(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx, trips());
    std::fs::create_dir(dir.path().join(RECENT_FILE)).expect("a folder in the place of the file");
    window.update_in(cx, |w, window, cx| w.duplicate_note("a", window, cx));
    cx.run_until_parked();
    assert!(note_shown(cx, &window).is_some_and(|id| id != "a"), "the copy is open");
    assert!(toast(cx, &window).is_some_and(|m| m.starts_with(NOT_RECORDED)));
}

#[gpui_kit::test]
fn a_drag_in_manual_order_moves_the_card_and_saves(cx: &mut TestAppContext) {
    let (cx, window, dir) = start_on(cx, trips(), "trips");
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Manual, cx));
    assert_eq!(ids(cx, &window, Section::Contents), ["b", "c", "a", "routes", "star"]);
    let from = bounds(cx, "dash-contents-a").center();
    let first = bounds(cx, "dash-contents-b");
    pick_up(cx, from, point(first.left() + px(10.0), first.center().y));
    let line = bounds(cx, "dash-drop-line");
    assert!(line.right() < first.left(), "the line shows the place before the first card");
    assert!(drawn(cx, "dash-drag-chip").is_some());
    cx.simulate_mouse_up(point(first.left() + px(10.0), first.center().y), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ids(cx, &window, Section::Contents), ["a", "b", "c", "routes", "star"]);
    assert!(drawn(cx, "dash-drop-line").is_none());
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("trips"), "a drag opens nothing");
    let last = bounds(cx, "dash-contents-star");
    let from = bounds(cx, "dash-contents-routes").center();
    drag(cx, from, point(last.right() - px(5.0), last.center().y));
    assert_eq!(ids(cx, &window, Section::Contents), ["a", "b", "c", "star", "routes"], "a folder moves too");
    let saved = Store::new(dir.path()).load();
    assert_eq!(saved.folder_settings("trips").map(|f| f.order.clone()), Some(["a", "b", "c", "star", "routes"].map(str::to_owned).to_vec()));
}

#[gpui_kit::test]
fn a_drag_in_the_list_layout_moves_the_row(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Manual, cx));
    change(cx, &window, |p, cx| p.set_layout(Layout::List, cx));
    let from = bounds(cx, "dash-contents-b").center();
    let row = bounds(cx, "dash-contents-a");
    pick_up(cx, from, point(from.x, row.bottom() - px(4.0)));
    let line = bounds(cx, "dash-drop-line");
    assert!((line.bottom() - row.bottom()).abs() <= px(1.0), "the line is under the row");
    cx.simulate_mouse_up(point(from.x, row.bottom() - px(4.0)), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ids(cx, &window, Section::Contents), ["c", "a", "b", "routes", "star"]);
    let from = bounds(cx, "dash-contents-c").center();
    let last = bounds(cx, "dash-contents-star");
    drag(cx, from, point(from.x, last.bottom() + px(8.0)));
    assert_eq!(ids(cx, &window, Section::Contents), ["a", "b", "routes", "star", "c"], "a drop under the last row goes to the end");
}

#[gpui_kit::test]
fn other_sorts_ignore_a_drag(cx: &mut TestAppContext) {
    let (cx, window, dir) = start_on(cx, trips(), "trips");
    let (from, to) = (bounds(cx, "dash-contents-c").center(), bounds(cx, "dash-contents-b"));
    pick_up(cx, from, point(to.left() + px(5.0), to.center().y));
    assert!(drawn(cx, "dash-drag-chip").is_none(), "nothing is picked up");
    assert!(drawn(cx, "dash-drop-line").is_none());
    cx.simulate_mouse_up(point(to.left() + px(5.0), to.center().y), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ids(cx, &window, Section::Contents), ["routes", "b", "c", "a"]);
    assert!(!dir.path().join("dashboards.json").exists(), "nothing was saved");
}

#[gpui_kit::test]
fn a_drop_outside_the_contents_changes_nothing(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Manual, cx));
    let from = bounds(cx, "dash-contents-a").center();
    let over = bounds(cx, "dash-contents-b");
    let recent = bounds(cx, "dash-heading-recent").center();
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(over.center(), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(recent, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(recent, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ids(cx, &window, Section::Contents), ["b", "c", "a", "routes", "star"]);
}

#[gpui_kit::test]
fn a_view_or_an_order_that_cannot_be_saved_says_so_and_stays_as_it_was(cx: &mut TestAppContext) {
    let (cx, window, dir) = start_on(cx, trips(), "trips");
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Manual, cx));
    std::fs::remove_file(dir.path().join("dashboards.json")).expect("the file was there");
    std::fs::create_dir(dir.path().join("dashboards.json")).expect("a folder in its place");
    let (from, to) = (bounds(cx, "dash-contents-a").center(), bounds(cx, "dash-contents-b"));
    drag(cx, from, point(to.left() + px(5.0), to.center().y));
    assert_eq!(ids(cx, &window, Section::Contents), ["b", "c", "a", "routes", "star"]);
    assert!(toast(cx, &window).is_some_and(|m| m.starts_with("Could not save the order: ")));
    click(cx, "dash-large");
    assert_eq!(bounds(cx, "dash-contents-b").size.width, CARD_MD_W);
    assert!(toast(cx, &window).is_some_and(|m| m.starts_with("Could not save how this page looks: ")));
}

#[gpui_kit::test]
fn a_read_only_library_changes_the_page_for_now_and_writes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &trips());
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW));
    let refused = |cx: &mut VisualTestContext| window.read_with(cx, |w, _| w.library().disk.as_ref().map(|disk| disk.refused()).unwrap_or_default());
    let before = refused(cx);
    show(cx, &window, "trips");
    click(cx, "dash-small");
    assert_eq!(bounds(cx, "dash-contents-b").size.width, CARD_SM_W);
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Title, cx));
    assert_eq!(ids(cx, &window, Section::Contents), ["routes", "a", "b", "c"]);
    show(cx, &window, "routes");
    assert_eq!(page(cx, &window).read_with(cx, |p, _| p.view().size), CardSize::Small, "the subfolder follows");
    show(cx, &window, "trips");
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Manual, cx));
    let order = ids(cx, &window, Section::Contents);
    let (from, to) = (bounds(cx, "dash-contents-a").center(), bounds(cx, "dash-contents-b"));
    drag(cx, from, point(to.left() + px(5.0), to.center().y));
    assert_eq!(ids(cx, &window, Section::Contents), order);
    assert_eq!(refused(cx), before, "no write was even tried");
}

#[gpui_kit::test]
fn a_click_opens_the_note_and_a_primary_click_opens_it_in_a_new_tab(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, trips());
    open_note(cx, &window, "north");
    show(cx, &window, "trips");
    click(cx, "dash-contents-b");
    assert_eq!(note_shown(cx, &window).as_deref(), Some("b"));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 1);
    show(cx, &window, "trips");
    click_with(cx, "dash-contents-c", PRIMARY);
    assert_eq!(note_shown(cx, &window).as_deref(), Some("c"));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().ids().to_vec()), [Some("b".to_owned()), Some("c".to_owned())]);
}

#[gpui_kit::test]
fn a_tile_opens_its_folder_and_the_path_goes_back_up(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    click(cx, "dash-contents-routes");
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("routes"));
    let view = window.read_with(cx, |w, cx| w.sidebar().read(cx).view().clone());
    assert_eq!(view, View::Folder("routes".to_owned()), "the sidebar follows");
    click(cx, "dash-contents-winter");
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("winter"));
    click(cx, "dash-crumb-routes");
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("routes"));
    click(cx, "dash-crumb-trips");
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("trips"));
}

#[gpui_kit::test]
fn arrows_move_between_cards_across_sections_and_enter_opens(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    window.update_in(cx, |w, window, cx| w.dashboard().update(cx, |p, cx| p.focus(window, cx)));
    let cursor = |cx: &mut VisualTestContext| page(cx, &window).read_with(cx, |p, _| p.cursor()).map(|(section, id)| format!("{section:?} {id}"));
    assert_eq!(cursor(cx).as_deref(), Some("Pinned star"));
    press(cx, "down");
    assert_eq!(cursor(cx).as_deref(), Some("Recent b"));
    assert!(drawn(cx, "dash-focus-ring").is_some());
    press(cx, "right");
    assert_eq!(cursor(cx).as_deref(), Some("Recent c"));
    press(cx, "down");
    assert_eq!(cursor(cx).as_deref(), Some("Contents b"), "the same column in the next row");
    press(cx, "left");
    assert_eq!(cursor(cx).as_deref(), Some("Contents routes"));
    press(cx, "left up up up left");
    assert_eq!(cursor(cx).as_deref(), Some("Pinned star"), "the first card is the end of the road");
}

#[gpui_kit::test]
fn enter_opens_a_note_and_a_folder(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    window.update_in(cx, |w, window, cx| w.dashboard().update(cx, |p, cx| p.focus(window, cx)));
    press(cx, "down down enter");
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("routes"), "the first of the contents is the folder");
    press(cx, "enter");
    assert_eq!(note_shown(cx, &window).as_deref(), Some("north"), "the page kept the keyboard");
}

#[gpui_kit::test]
fn the_palette_offers_the_other_layout_and_sorts_only_on_a_page(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, trips());
    let offered = |cx: &mut VisualTestContext| {
        window.update_in(cx, |w, window, cx| {
            let facts = w.facts(window, cx);
            notes_app::commands::commands(&facts).into_iter().filter(|c| c.id.starts_with("dashboard-")).map(|c| c.title).collect::<Vec<_>>()
        })
    };
    assert_eq!(offered(cx), Vec::<String>::new());
    show(cx, &window, "trips");
    assert_eq!(
        offered(cx),
        [
            "Show as list",
            "Sort dashboard by date created",
            "Sort dashboard by last opened",
            "Sort dashboard by A to Z",
            "Sort dashboard by Z to A",
            "Sort dashboard by manual order"
        ]
    );
    run(cx, &window, "dashboard-list");
    run(cx, &window, "dashboard-sort-title");
    let view = page(cx, &window).read_with(cx, |p, _| p.view());
    assert_eq!((view.layout, view.sort), (Layout::List, DashboardSort::Title));
    assert!(offered(cx).contains(&"Show as grid".to_owned()));
}

#[gpui_kit::test]
fn a_folder_command_opens_the_page_with_the_keyboard_on_it(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, trips());
    open_note(cx, &window, "b");
    run(cx, &window, "folder-trips");
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("trips"));
    press(cx, "down down enter");
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("routes"));
    run(cx, &window, "go-all");
    assert_eq!(note_shown(cx, &window).as_deref(), Some("b"));
}

#[gpui_kit::test]
fn commands_for_a_note_wait_while_a_page_covers_it(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, trips());
    open_note(cx, &window, "b");
    assert!(drawn(cx, "pin-button").is_some());
    show(cx, &window, "trips");
    for selector in ["pin-button", "more-button", "bot-button", "source-button"] {
        assert!(drawn(cx, selector).is_none(), "{selector} is about a note that is out of sight");
    }
    let source = window.read_with(cx, |w, cx| w.note_view().read(cx).shows_markdown_source());
    press(cx, &primary("d"));
    press(cx, &primary("shift-delete"));
    press(cx, &primary("e"));
    press(cx, &primary("shift-o"));
    assert!(!cx.did_prompt_for_paths(), "no file is attached to a note out of sight");
    let (pinned, trashed) = window.read_with(cx, |w, _| w.library().store.get("b").map(|n| (n.pinned, n.is_trashed())).expect("the note"));
    assert_eq!((pinned, trashed), (false, false));
    assert_eq!(window.read_with(cx, |w, cx| w.note_view().read(cx).shows_markdown_source()), source);
}

#[gpui_kit::test]
fn closing_goes_back_to_the_note_before_it_closes_the_tab(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, trips());
    open_note(cx, &window, "b");
    show(cx, &window, "trips");
    press(cx, &primary("w"));
    assert_eq!(note_shown(cx, &window).as_deref(), Some("b"));
    press(cx, &primary("w"));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 0);
}

#[gpui_kit::test]
fn a_tab_or_a_new_tab_puts_the_page_away(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, trips());
    open_note(cx, &window, "b");
    window.update_in(cx, |w, window, cx| w.open_note("c", true, window, cx));
    show(cx, &window, "trips");
    click(cx, "tab-1");
    assert_eq!(note_shown(cx, &window).as_deref(), Some("c"), "the tab that was open already");
    show(cx, &window, "trips");
    window.update_in(cx, |w, window, cx| w.new_tab(window, cx));
    cx.run_until_parked();
    assert_eq!(folder_shown(cx, &window), None);
    show(cx, &window, "trips");
    window.update_in(cx, |w, window, cx| w.new_tab(window, cx));
    cx.run_until_parked();
    assert_eq!(folder_shown(cx, &window), None, "the empty tab that was open already");
}

#[gpui_kit::test]
fn typing_is_saved_before_the_page_covers_the_note(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx, trips());
    open_note(cx, &window, "b");
    type_in(cx, &window, " And salt.");
    click(cx, "folder-trips");
    assert_eq!(Store::new(dir.path()).load().get("b").map(|n| n.body.clone()).as_deref(), Some("Flour and water. And salt."));
}

#[gpui_kit::test]
fn the_page_follows_the_library(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    window.update_in(cx, |w, window, cx| w.trash_note("b", window, cx));
    cx.run_until_parked();
    assert_eq!(ids(cx, &window, Section::Contents), ["routes", "c", "a"]);
}

fn page_alone(cx: &mut TestAppContext, opened: OpenLibrary, folder: &str) -> (VisualTestContext, Entity<DashboardPage>, SharedLibrary) {
    cx.update(gpui_kit::init);
    let library: SharedLibrary = Rc::new(RefCell::new(opened));
    let shared = library.clone();
    let folder = folder.to_owned();
    let (page, cx) = cx.add_window_view(move |_, cx| {
        let mut page = DashboardPage::new(shared, &LIGHT, cx);
        page.set_width(px(900.0));
        page.show(&folder, cx);
        page
    });
    cx.simulate_resize(size(px(900.0), px(800.0)));
    cx.run_until_parked();
    (cx.clone(), page, library)
}

fn refresh(cx: &mut VisualTestContext, page: &Entity<DashboardPage>) -> bool {
    let found = page.update(cx, |p, cx| p.refresh(cx));
    cx.run_until_parked();
    found
}

#[gpui_kit::test]
fn the_page_closes_when_its_folder_is_gone(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &trips());
    let (mut cx, page, library) = page_alone(cx, writable(dir.path()), "winter");
    assert!(refresh(&mut cx, &page));
    library.borrow_mut().store.delete_folder("winter").expect("saved").expect("known").expect("deleted");
    assert!(!refresh(&mut cx, &page));
    assert!(!page.read_with(&cx, |p, _| p.is_open()));
}

fn with_picture(id: &str, body: &str) -> Value {
    note(id, id, "trips", body, 70, 0)
}

#[gpui_kit::test]
fn the_first_picture_is_the_preview_and_a_missing_one_falls_back_to_text(cx: &mut TestAppContext) {
    let picture = data_uri(&sample_png(64, 48), "png").expect("a picture type");
    let more = vec![
        with_picture("shown", &format!("Words first.\n\n- a list with ![ridge]({picture})\n\n![second](missing.png)")),
        with_picture("missing", &format!("Words.\n\n![lost](missing.png)\n\n![ridge]({picture})")),
        with_picture("broken", "![bad](data:image/png;base64,AAAA)"),
    ];
    let (cx, _window, _dir) = start_on(cx, with_notes(trips(), more), "trips");
    assert!(drawn(cx, "dash-picture-contents-shown").is_some());
    assert!(drawn(cx, "dash-text-contents-shown").is_none());
    for id in ["missing", "broken", "b"] {
        assert!(drawn(cx, &format!("dash-text-contents-{id}")).is_some(), "{id} shows its text");
        assert!(drawn(cx, &format!("dash-picture-contents-{id}")).is_none());
    }
}

#[gpui_kit::test]
fn a_card_shows_a_picture_attached_to_its_note(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &with_notes(trips(), vec![with_picture("shown", "![](attachment://ridge%20view.png)"), with_picture("lost", "Words.\n\n![](attachment://lost.png)")]));
    write_sample_png(&dir.path().join(ATTACHMENTS_DIR).join("ridge view.png"), 64, 48);
    let (mut cx, _page, _library) = page_alone(cx, writable(dir.path()), "trips");
    assert!(drawn(&mut cx, "dash-picture-contents-shown").is_some());
    assert!(drawn(&mut cx, "dash-text-contents-lost").is_some());
}

#[gpui_kit::test]
fn the_card_follows_the_note(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let picture = data_uri(&sample_png(64, 48), "png").expect("a picture type");
    write(dir.path(), &with_notes(trips(), vec![with_picture("shown", &format!("![ridge]({picture})"))]));
    let (mut cx, page, library) = page_alone(cx, writable(dir.path()), "trips");
    let cx = &mut cx;
    assert!(drawn(cx, "dash-picture-contents-shown").is_some());
    let set = |body: String| library.borrow_mut().store.update("shown", NotePatch { body: Some(body), ..NotePatch::default() }).expect("saved");
    set("No picture now.".to_owned());
    refresh(cx, &page);
    assert!(drawn(cx, "dash-text-contents-shown").is_some());
    set(format!("Back again.\n\n![ridge]({picture})"));
    refresh(cx, &page);
    assert!(drawn(cx, "dash-picture-contents-shown").is_some());
}

#[gpui_kit::test]
fn a_vault_note_shows_its_embedded_picture_once_it_arrives(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let root = dir.path().join("Garden");
    std::fs::create_dir_all(&root).expect("the vault");
    let vault_note = |id: &str, body: &str| {
        let file = root.join(format!("{id}.md"));
        std::fs::write(&file, body).expect("the note file");
        json!({ "id": id, "title": id, "body": body, "tags": [], "folderId": "f-vault", "pinned": false, "vaultId": "v", "filePath": file.to_string_lossy(), "fileKind": "text", "createdAt": NOW, "updatedAt": NOW })
    };
    let picture_file = root.join("photo.png");
    write_sample_png(&picture_file, 64, 48);
    let mut photo = vault_note("photo", "");
    photo["filePath"] = json!(picture_file.to_string_lossy());
    photo["fileKind"] = json!("image");
    let library = json!({
        "schemaVersion": 2,
        "settings": {},
        "folders": [{ "id": "f-vault", "name": "Garden", "parentId": null, "vaultId": "v", "dirPath": root.to_string_lossy(), "createdAt": NOW }],
        "vaults": [{ "id": "v", "name": "Garden", "path": root.to_string_lossy(), "remote": "", "autoSync": false, "syncMinutes": 5, "createdAt": NOW }],
        "notes": [vault_note("trail", "![[photo.png]]"), vault_note("ridge", "![ridge](ridge.png)"), photo]
    });
    write(&dir.path().join("data"), &library);
    let (mut cx, page, _library) = page_alone(cx, writable(&dir.path().join("data")), "f-vault");
    let cx = &mut cx;
    assert!(drawn(cx, "dash-picture-contents-trail").is_some(), "a picture embedded by name");
    assert!(drawn(cx, "dash-picture-contents-photo").is_some(), "a picture file is its own preview");
    assert!(drawn(cx, "dash-text-contents-ridge").is_some(), "ridge.png is not there yet");
    write_sample_png(&root.join("ridge.png"), 64, 48);
    refresh(cx, &page);
    assert!(drawn(cx, "dash-picture-contents-ridge").is_some());
}

#[gpui_kit::test]
fn a_page_of_500_pictures_builds_and_loads_only_what_is_near(cx: &mut TestAppContext) {
    let picture = data_uri(&sample_png(64, 48), "png").expect("a picture type");
    let more: Vec<Value> = (0..500).map(|i| with_picture(&format!("p{i:03}"), &format!("![ridge]({picture})"))).collect();
    let (cx, window, _dir) = start_on(cx, with_notes(trips(), more), "trips");
    let dash = page(cx, &window);
    let (built, loaded) = dash.read_with(cx, |p, _| (p.cells_built(), p.previews().pictures()));
    assert!(built < 60, "{built} cards were built");
    assert!((1..60).contains(&loaded), "{loaded} pictures were loaded");
    window.update_in(cx, |w, window, cx| w.dashboard().update(cx, |p, cx| p.focus(window, cx)));
    for _ in 0..12 {
        press(cx, "down down down down down down down down");
    }
    let loaded = dash.read_with(cx, |p, _| p.previews().pictures());
    assert!(loaded <= PICTURES_KEPT + 60, "{loaded} pictures are still held");
    change(cx, &window, |p, cx| p.hide(cx));
    assert_eq!(dash.read_with(cx, |p, _| p.previews().pictures()), 0);
}

#[test]
fn a_card_leaves_an_embedded_picture_out_of_its_text() {
    let picture = format!("![The hut](data:image/png;base64,{})", "A".repeat(20_000));
    let shown = preview_words(&format!("{picture}\n\nAbove {picture} between {picture} after."));
    assert_eq!(shown, preview_words("![The hut]()\n\nAbove ![The hut]() between ![The hut]() after."));
    let bytes = format!("data:image/png;base64,{}", "A".repeat(20_000));
    for (written, plain) in [(format!("![a](<{bytes}>) seen"), "![a](<>) seen"), (format!("Seen ![][one]\n\n[one]: <{bytes}>"), "Seen ![][one]\n\n[one]: <>"), (bytes, "")] {
        assert_eq!(preview_words(&written), preview_words(plain));
    }
    assert_eq!(preview_words("Write data:image/png for a picture."), "Write data:image/png for a picture.");
    assert!(shown.contains("Above") && shown.contains("after.") && !shown.contains("base64"), "{shown}");
}

fn preview_words(body: &str) -> String {
    match preview_text(&note_of(note("p", "Hut", "x", body, 1, 1))) {
        PreviewText::Prose(text) => text.to_string(),
        other => panic!("{other:?} is not prose"),
    }
}

fn type_in(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, text: &str) {
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("a live note");
    live.update_in(cx, |live, window, cx| {
        live.focus(window, cx);
        let end = live.text().len();
        live.set_selection(end..end, cx);
        live.type_text(text, cx);
    });
}

fn body_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> String {
    window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().map(|live| live.read(cx).text().to_string())).expect("a live note")
}

fn wheel(cx: &mut VisualTestContext, position: Point<Pixels>, by: Pixels) {
    cx.simulate_event(ScrollEvent { position, delta: ScrollDelta::Pixels(point(px(0.0), by)), ..ScrollEvent::default() });
    cx.run_until_parked();
}

fn focus_page(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) {
    window.update_in(cx, |w, window, cx| w.dashboard().update(cx, |p, cx| p.focus(window, cx)));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_keyboard_goes_back_to_the_note_when_the_page_goes_away(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx, trips());
    window.update_in(cx, |w, window, cx| w.open_note("b", false, window, cx));
    window.update_in(cx, |w, window, cx| w.open_note("c", true, window, cx));
    type Away = fn(&mut NotesWindow, &mut gpui_kit::Window, &mut gpui_kit::Context<NotesWindow>);
    let ways: [(&str, Away); 4] = [
        ("closing the page", |w, window, cx| {
            w.close_dashboard(window, cx);
        }),
        ("choosing a tab", |w, window, cx| w.show_tab(0, window, cx)),
        ("the next tab", |w, window, cx| w.cycle_tab(1, window, cx)),
        ("the view of all notes", |w, window, cx| {
            w.run_command("go-all", window, cx);
        }),
    ];
    for (what, away) in ways {
        show(cx, &window, "trips");
        focus_page(cx, &window);
        window.update_in(cx, away);
        cx.run_until_parked();
        let before = body_of(cx, &window);
        cx.simulate_input("x");
        cx.run_until_parked();
        assert_ne!(body_of(cx, &window), before, "typing reaches the note after {what}");
    }
}

#[gpui_kit::test]
fn the_shortcuts_still_work_after_the_page_is_closed_from_the_keyboard(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    focus_page(cx, &window);
    press(cx, &primary("w"));
    assert_eq!(folder_shown(cx, &window), None, "a page closes with no tab open");
    press(cx, &primary("t"));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 1);
}

#[gpui_kit::test]
fn close_is_about_the_page_while_one_is_open(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    let close = |cx: &mut VisualTestContext| {
        window.update_in(cx, |w, window, cx| notes_app::commands::commands(&w.facts(window, cx)).into_iter().find(|c| c.id == "close-tab").map(|c| c.title))
    };
    assert_eq!(close(cx).as_deref(), Some("Close this page"));
    run(cx, &window, "close-tab");
    assert_eq!(folder_shown(cx, &window), None);
    assert_eq!(close(cx), None, "no page and no tab");
    open_note(cx, &window, "b");
    assert_eq!(close(cx).as_deref(), Some("Close this tab"));
}

#[gpui_kit::test]
fn choosing_a_sort_from_the_keyboard_keeps_the_keys_on_the_button(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    click(cx, "dash-sort-trigger");
    press(cx, "down down down enter");
    assert_eq!(page(cx, &window).read_with(cx, |p, _| p.view().sort), DashboardSort::Title);
    assert!(drawn(cx, "dash-sort-menu").is_none());
    press(cx, "enter");
    assert!(drawn(cx, "dash-sort-menu").is_some(), "the button still has the keys");
    press(cx, "down enter");
    assert_eq!(page(cx, &window).read_with(cx, |p, _| p.view().sort), DashboardSort::TitleDesc);
    press(cx, &primary("w"));
    assert_eq!(folder_shown(cx, &window), None, "the shortcuts work from the button");
    press(cx, &primary("t"));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 1, "and after the page is gone");
}

#[gpui_kit::test]
fn the_agent_panel_stays_on_the_note_of_the_tab(cx: &mut TestAppContext) {
    let files = tempfile::tempdir().expect("a scratch folder");
    let file = files.path().join("Packing.md");
    std::fs::write(&file, "Skins.").expect("the file is written");
    let mut packing = note("file", "Packing", "trips", "Skins.", 9, 9);
    packing["filePath"] = json!(file);
    packing["fileKind"] = json!("text");
    let (cx, window, _dir) = start(cx, with_notes(trips(), vec![packing]));
    open_note(cx, &window, "file");
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    cx.run_until_parked();
    let scope = |cx: &mut VisualTestContext| window.read_with(cx, |w, cx| w.bot_panel().read(cx).scope());
    assert_eq!(scope(cx), ScopeKind::File);
    assert!(drawn(cx, "source-button").is_some());
    show(cx, &window, "trips");
    assert_eq!(scope(cx), ScopeKind::File);
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    cx.run_until_parked();
    assert_eq!(scope(cx), ScopeKind::File, "opened over the page too");
    assert!(drawn(cx, "source-button").is_none(), "the source button is about a note that is out of sight");
}

#[gpui_kit::test]
fn typing_that_cannot_be_saved_says_so_and_waits_in_the_note(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx, trips());
    open_note(cx, &window, "b");
    type_in(cx, &window, " And salt.");
    let file = dir.path().join(LIBRARY_FILE);
    std::fs::remove_file(&file).expect("the file was there");
    std::fs::create_dir(&file).expect("a folder in its place");
    show(cx, &window, "trips");
    assert_eq!(toast(cx, &window).as_deref(), Some(NOT_SAVED));
    press(cx, &primary("w"));
    assert_eq!(body_of(cx, &window), "Flour and water. And salt.");
}

#[gpui_kit::test]
fn a_drop_after_the_wheel_lands_where_the_mouse_is(cx: &mut TestAppContext) {
    let more = (0..60).map(|i| note(&format!("n{i:02}"), &format!("Day {i:02}"), "trips", "x", 60, 60 + i)).collect();
    let (cx, window, _dir) = start_on(cx, with_notes(trips(), more), "trips");
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Manual, cx));
    change(cx, &window, |p, cx| p.set_layout(Layout::List, cx));
    let from = bounds(cx, "dash-contents-b").center();
    let at = bounds(cx, "dash-contents-n05").center();
    pick_up(cx, from, at);
    assert!(drawn(cx, "dash-drop-line").is_some());
    wheel(cx, at, px(-160.0));
    assert!(drawn(cx, "dash-drop-line").is_none(), "the line does not travel with the rows");
    let under = bounds(cx, "dash-contents-n10");
    assert!(under.contains(&at), "five rows further down");
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let order = ids(cx, &window, Section::Contents);
    let place = |id: &str| order.iter().position(|i| i == id).unwrap_or_else(|| panic!("{id} is listed"));
    assert_eq!(place("b").abs_diff(place("n10")), 1, "{order:?}");
}

#[gpui_kit::test]
fn a_new_order_keeps_the_place_of_a_note_in_the_trash(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Manual, cx));
    let swap = |cx: &mut VisualTestContext, from: &str, to: &str| {
        let (from, to) = (bounds(cx, &format!("dash-contents-{from}")).center(), bounds(cx, &format!("dash-contents-{to}")));
        drag(cx, from, point(to.left() + px(5.0), to.center().y));
    };
    swap(cx, "a", "b");
    assert_eq!(ids(cx, &window, Section::Contents), ["a", "b", "c", "routes", "star"]);
    window.update_in(cx, |w, window, cx| w.trash_note("b", window, cx));
    cx.run_until_parked();
    swap(cx, "star", "routes");
    assert_eq!(ids(cx, &window, Section::Contents), ["a", "c", "star", "routes"]);
    click(cx, "toast-action");
    show(cx, &window, "trips");
    assert_eq!(ids(cx, &window, Section::Contents), ["a", "b", "c", "star", "routes"]);
}

#[gpui_kit::test]
fn a_new_width_keeps_the_same_cards_in_sight(cx: &mut TestAppContext) {
    let more = (0..200).map(|i| note(&format!("n{i:03}"), &format!("Day {i:03}"), "trips", "x", 60, 60 + i)).collect();
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &with_notes(trips(), more));
    let (mut cx, page, _library) = page_alone(cx, writable(dir.path()), "trips");
    let cx = &mut cx;
    for _ in 0..20 {
        wheel(cx, point(px(400.0), px(500.0)), px(-250.0));
    }
    let first = |cx: &mut VisualTestContext| page.read_with(cx, |p, _| p.first_in_sight());
    let (section, before) = first(cx).expect("a row of cards");
    assert!(before > 20, "{before}");
    page.update(cx, |p, cx| {
        p.set_width(px(560.0));
        cx.notify();
    });
    cx.run_until_parked();
    let (now, after) = first(cx).expect("a row of cards");
    assert_eq!(now, section);
    assert!(after <= before && before < after + columns(px(560.0 - 48.0), CARD_MD_W), "{before} is in the row that starts with {after}");
}

#[gpui_kit::test]
fn a_page_starts_at_its_top_whatever_the_one_before_it_showed(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "routes");
    assert_eq!(page(cx, &window).read_with(cx, |p, _| p.rows().first().copied()), Some(PageRow::Heading(Section::Recent)));
    show(cx, &window, "trips");
    assert!(drawn(cx, "dash-heading-pinned").is_some());
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Manual, cx));
    assert_eq!(page(cx, &window).read_with(cx, |p, _| p.rows().first().copied()), Some(PageRow::Heading(Section::Recent)));
    change(cx, &window, |p, cx| p.set_sort(DashboardSort::Title, cx));
    assert!(drawn(cx, "dash-heading-pinned").is_some(), "the section that came back is in sight");
}

#[gpui_kit::test]
fn a_pinned_note_keeps_its_star_outside_the_pinned_section(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    assert!(drawn(cx, "dash-pinned-star").is_some());
    assert!(drawn(cx, "dash-star-pinned-star").is_none());
    for layout in [Layout::Grid, Layout::List] {
        change(cx, &window, |p, cx| p.set_layout(layout, cx));
        change(cx, &window, |p, cx| p.set_sort(DashboardSort::Manual, cx));
        assert!(drawn(cx, "dash-star-contents-star").is_some());
        assert!(drawn(cx, "dash-star-contents-b").is_none());
    }
}

#[gpui_kit::test]
fn a_picture_file_that_changed_on_disk_is_read_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let file = dir.path().join("pictures").join("ridge.png");
    write_sample_png(&file, 64, 48);
    let mut ridge = note("ridge", "ridge.png", "trips", "", 70, 0);
    ridge["filePath"] = json!(file);
    ridge["fileKind"] = json!("image");
    write(dir.path(), &with_notes(trips(), vec![ridge]));
    let (mut cx, page, library) = page_alone(cx, writable(dir.path()), "trips");
    let cx = &mut cx;
    assert!(drawn(cx, "dash-picture-contents-ridge").is_some());
    std::fs::write(&file, "not a picture any more").expect("the file changes");
    for note in &mut library.borrow_mut().store.library.notes {
        if note.id == "ridge" {
            Arc::make_mut(note).updated_at += 1;
        }
    }
    refresh(cx, &page);
    assert!(drawn(cx, "dash-text-contents-ridge").is_some());
}

#[gpui_kit::test]
fn the_shortcuts_reach_a_note_that_cannot_be_edited(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &trips());
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW));
    show(cx, &window, "trips");
    click(cx, "dash-contents-b");
    assert_eq!(note_shown(cx, &window).as_deref(), Some("b"));
    press(cx, &primary("t"));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 2, "after a card opened it");
    open_note(cx, &window, "b");
    show(cx, &window, "trips");
    focus_page(cx, &window);
    press(cx, &primary("w"));
    assert_eq!(folder_shown(cx, &window), None);
    press(cx, &primary("w"));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 1, "after the page over it closed");
}

fn choose_in_palette(cx: &mut VisualTestContext, words: &str) {
    press(cx, &primary("p"));
    cx.simulate_input(&format!(">{words}"));
    cx.run_until_parked();
    press(cx, "enter");
}

#[gpui_kit::test]
fn the_page_has_the_keys_after_a_command_from_the_palette(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start_on(cx, trips(), "trips");
    focus_page(cx, &window);
    choose_in_palette(cx, "Show as list");
    assert_eq!(page(cx, &window).read_with(cx, |p, _| p.view().layout), Layout::List);
    press(cx, "down down enter");
    assert_eq!(folder_shown(cx, &window).as_deref(), Some("routes"));
    choose_in_palette(cx, "Close this page");
    assert_eq!(folder_shown(cx, &window), None);
    press(cx, &primary("t"));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 1);
}

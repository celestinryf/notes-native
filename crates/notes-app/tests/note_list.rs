use gpui_kit::test::TestQueryExt as _;
use gpui_kit::{Bounds, Entity, Modifiers, Pixels, Role, TestAppContext, VisualTestContext, WindowAppearance, px, size};
use notes_app::band::Os;
use notes_app::library::sample_library;
use notes_app::note_list::{CARD_PAD_Y, ListMode, NoteList, SCROLL_GUTTER, SORTS, TITLE_ROW_H, TREE_ROW_H, empty_text, key_text, sort_label};
use notes_app::note_rows::RowKind;
use notes_app::sidebar::{CHEVRON_BOX, INDENT, View};
use notes_app::theme::{DARK, LIGHT, S1, S2};
use notes_app::window::NotesWindow;
use notes_core::sorting::SortKey;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;
#[path = "support/long_folder.rs"]
mod long_folder;

use libraries::{open_at, write};
use long_folder::{MINUTE, with_long_folder};

const NOW: i64 = 1_797_724_800_000;
const UPDATED: [&str; 12] = ["n-plan", "n-1on1", "n-groceries", "n-reading", "n-ideas", "n-retro", "n-quick", "n-long", "b1", "b2", "b3", "n-math"];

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

fn open(cx: &mut TestAppContext, library: Value) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    open_library(cx, library, (1100.0, 720.0))
}

fn note_list(cx: &mut VisualTestContext, view: &Entity<NotesWindow>) -> Entity<NoteList> {
    view.read_with(cx, |v, _| v.note_list().clone())
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.to_owned().leak())
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    drawn(cx, selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let at = bounds(cx, selector).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

fn press(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn keys(list: &Entity<NoteList>, cx: &mut VisualTestContext) -> Vec<String> {
    list.read_with(cx, |l, _| l.rows().iter().map(|r| r.key.clone()).collect())
}

fn set_view(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, view: View) {
    let side = window.read_with(cx, |v, _| v.sidebar().clone());
    side.update(cx, |s, cx| s.set_view(view, cx));
    cx.run_until_parked();
}

fn update(cx: &mut VisualTestContext, list: &Entity<NoteList>, f: impl FnOnce(&mut NoteList, &mut gpui_kit::Context<NoteList>)) {
    list.update(cx, f);
    cx.run_until_parked();
}

fn with(mut library: Value, key: &str, item: Value) -> Value {
    if let Some(list) = library.get_mut(key).and_then(Value::as_array_mut) {
        list.push(item);
    }
    library
}

fn big_library(count: usize) -> Value {
    let notes: Vec<Value> = (0..count)
        .map(|i| {
            let at = NOW - i64::try_from(i).unwrap_or(0) * MINUTE;
            json!({ "id": format!("n-{i:05}"), "title": format!("Note {i:05}"), "body": format!("Body of note {i}"), "tags": [], "folderId": null, "pinned": false, "createdAt": at, "updatedAt": at })
        })
        .collect();
    json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes })
}

#[gpui_kit::test]
fn the_folder_view_lists_the_pinned_note_then_the_folders_then_the_root_notes(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    assert_eq!(list.read_with(cx, |l, _| (l.mode(), l.sort(), l.tree_mode())), (ListMode::Tree, SortKey::Updated, true), "the folder view is the default");
    assert_eq!(keys(&list, cx), ["p:n-plan", "f:f-book", "f:f-home", "f:f-work", "n:n-reading", "n:n-quick", "n:n-long", "n:n-math"]);
    let first = list.read_with(cx, |l, _| l.rows()[0].clone());
    let RowKind::Note { note, away: Some(away) } = first.kind else { panic!("Q4 planning is a note away from its folder") };
    assert!(note.pinned);
    assert_eq!((away.name.as_str(), away.path.as_str(), away.book), ("Project Atlas", "Work / Project Atlas", false));
    assert!(drawn(cx, "pin-n-plan").is_some(), "the pin star trails the title");
    assert!(drawn(cx, "where-n-plan").is_some(), "the folder mark names Project Atlas");
    let pin = bounds(cx, "pin-n-plan");
    assert!(bounds(cx, "where-n-plan").right() <= pin.left(), "the pin star comes last");
    assert_eq!(pin.size, size(px(13.0), px(13.0)));
}

fn sidebar_view(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> View {
    let side = window.read_with(cx, |v, _| v.sidebar().clone());
    side.read_with(cx, |s, _| s.view().clone())
}

#[gpui_kit::test]
fn clicking_a_folder_row_opens_and_closes_it_and_a_note_row_selects_it(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    click(cx, "row-f:f-work");
    assert_eq!(keys(&list, cx), ["p:n-plan", "f:f-book", "f:f-home", "f:f-work", "f:f-proj", "n:n-1on1", "n:n-retro", "n:n-reading", "n:n-quick", "n:n-long", "n:n-math"]);
    click(cx, "row-n:n-retro");
    assert_eq!(list.read_with(cx, |l, _| l.selected().map(str::to_owned)), Some("n-retro".to_owned()));
    assert_eq!(list.read_with(cx, |l, _| l.active_row().map(|r| r.key.clone())), Some("n:n-retro".to_owned()));
    assert_eq!(sidebar_view(cx, &window), View::All, "a click in the list leaves the sidebar's view alone");
    let retro = cx.update(|window, _| window.find_by_label("Sprint retro notes"));
    assert_eq!((retro.role(), retro.selected()), (Some(Role::TreeItem), Some(true)));
    click(cx, "row-f:f-work");
    assert!(!keys(&list, cx).contains(&"n:n-retro".to_owned()), "a second click closes the folder");
    click(cx, "row-f:f-work");
    click(cx, "row-f:f-proj");
    let rows = keys(&list, cx);
    assert!(rows.contains(&"p:n-plan".to_owned()) && rows.contains(&"n:n-plan".to_owned()), "Q4 planning shows at the top and in its own folder");
    click(cx, "row-f:f-work");
    assert!(!keys(&list, cx).contains(&"f:f-proj".to_owned()), "closing a folder hides everything inside it");
}

#[gpui_kit::test]
fn several_folders_stay_open_at_once_unlike_the_sidebar(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    click(cx, "row-f:f-home");
    click(cx, "row-f:f-book");
    let rows = keys(&list, cx);
    assert!(rows.contains(&"n:n-groceries".to_owned()) && rows.contains(&"n:b1".to_owned()), "Home and Field guide are both open");
    assert_eq!(&rows[2..5], ["n:b1", "n:b2", "n:b3"], "a book keeps its page order");
}

#[gpui_kit::test]
fn a_folder_of_twelve_notes_shows_ten_and_see_two_more_and_enter_shows_all(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, with_long_folder(NOW));
    let list = note_list(cx, &window);
    click(cx, "row-f:f-long");
    let rows = keys(&list, cx);
    let at = rows.iter().position(|k| k == "f:f-long").expect("the folder row");
    let entries: Vec<String> = (3..=12).rev().map(|i| format!("n:n-entry-{i}")).collect();
    assert_eq!(&rows[at + 1..at + 11], entries.as_slice(), "the ten newest entries");
    assert_eq!(rows[at + 11], "m:f-long");
    let more = list.read_with(cx, |l, _| l.rows()[at + 11].clone());
    assert_eq!(more.kind, RowKind::More { level: "f-long".to_owned(), hidden: 2 });
    let more_row = bounds(cx, "row-m:f-long");
    let entry_row = bounds(cx, "row-n:n-entry-3");
    assert_eq!(more_row.size.height, TREE_ROW_H);
    assert_eq!(more_row.origin.y, entry_row.bottom());
    let label = cx.update(|window, _| window.find_by_label("Show 2 more notes"));
    assert_eq!(label.role(), Some(Role::TreeItem));
    click(cx, "row-n:n-entry-3");
    cx.simulate_keystrokes("down");
    assert_eq!(list.read_with(cx, |l, _| l.tab_key()).as_deref(), Some("m:f-long"), "the arrow keys reach the See more row");
    assert!(drawn(cx, "list-focus-ring-m:f-long").is_some(), "keyboard focus shows the ring");
    cx.simulate_keystrokes("enter");
    let rows = keys(&list, cx);
    assert!(rows.contains(&"n:n-entry-1".to_owned()) && rows.contains(&"n:n-entry-2".to_owned()));
    assert!(!rows.contains(&"m:f-long".to_owned()));
    assert_eq!(list.read_with(cx, |l, _| l.tab_key()).as_deref(), Some("n:n-entry-2"), "focus stays at the row's place");
    click(cx, "row-f:f-long");
    click(cx, "row-f:f-long");
    assert!(keys(&list, cx).contains(&"m:f-long".to_owned()), "closing the folder forgets the rest until asked again");
}

#[gpui_kit::test]
fn the_arrow_keys_walk_open_and_close_the_folder_view(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    let tab = |cx: &mut VisualTestContext| list.read_with(cx, |l, _| l.tab_key());
    click(cx, "row-f:f-book");
    assert!(drawn(cx, "list-focus-ring-f:f-book").is_none(), "a click shows no ring");
    assert!(keys(&list, cx).contains(&"n:b1".to_owned()));
    cx.simulate_keystrokes("left");
    assert!(!keys(&list, cx).contains(&"n:b1".to_owned()), "left closes an open folder");
    cx.simulate_keystrokes("right");
    assert!(keys(&list, cx).contains(&"n:b1".to_owned()), "right opens a closed folder");
    cx.simulate_keystrokes("right");
    assert_eq!(tab(cx).as_deref(), Some("n:b1"), "right on an open folder steps in");
    cx.simulate_keystrokes("left");
    assert_eq!(tab(cx).as_deref(), Some("f:f-book"), "left on a note goes to its folder");
    cx.simulate_keystrokes("up");
    assert_eq!(tab(cx).as_deref(), Some("p:n-plan"));
    cx.simulate_keystrokes("up");
    assert_eq!(tab(cx).as_deref(), Some("p:n-plan"), "up stops at the first row");
    cx.simulate_keystrokes("left");
    assert_eq!(tab(cx).as_deref(), Some("p:n-plan"), "left at the top level stays");
    cx.simulate_keystrokes("end");
    assert_eq!(tab(cx).as_deref(), Some("n:n-math"));
    cx.simulate_keystrokes("down");
    assert_eq!(tab(cx).as_deref(), Some("n:n-math"), "down stops at the last row");
    cx.simulate_keystrokes("right");
    assert_eq!(tab(cx).as_deref(), Some("n:n-math"), "right on a note does nothing");
    cx.simulate_keystrokes("enter");
    assert_eq!(list.read_with(cx, |l, _| l.selected().map(str::to_owned)), Some("n-math".to_owned()), "enter selects a note");
    cx.simulate_keystrokes("home");
    assert_eq!(tab(cx).as_deref(), Some("p:n-plan"));
    cx.simulate_keystrokes("end up up up up space");
    assert!(keys(&list, cx).contains(&"n:n-1on1".to_owned()), "space opens Work");
    cx.simulate_keystrokes("ctrl-up alt-up cmd-up");
    assert_eq!(tab(cx).as_deref(), Some("f:f-work"), "arrows held with a modifier are left alone");
}

#[gpui_kit::test]
fn rows_are_28_high_and_indent_24_a_level_with_a_guide_under_the_open_folder(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    click(cx, "row-f:f-work");
    let title = bounds(cx, "list-title-row");
    assert_eq!(title.size.height, TITLE_ROW_H);
    assert_eq!(title.origin.y, px(40.0), "the title row sits under the band");
    let pane = bounds(cx, "note-list");
    let first = bounds(cx, "row-p:n-plan");
    assert_eq!(first.origin.y, title.bottom());
    assert_eq!(first.size.height, TREE_ROW_H);
    assert_eq!(first.origin.x, pane.origin.x + S2);
    assert_eq!(first.right(), pane.right() - px(1.0) - S2 - SCROLL_GUTTER, "the rows keep room for the scroll bar, as notes-app's stable gutter does");
    let work = bounds(cx, "row-f:f-work");
    let proj = bounds(cx, "row-f:f-proj");
    assert_eq!(proj.origin.y, work.bottom());
    assert_eq!(bounds(cx, "list-chevron-f-proj").origin.x - bounds(cx, "list-chevron-f-work").origin.x, INDENT);
    assert_eq!(bounds(cx, "list-chevron-f-work").origin.x, work.origin.x + S1);
    assert_eq!(bounds(cx, "list-chevron-f-work").size, size(CHEVRON_BOX, CHEVRON_BOX));
    let guides = list.read_with(cx, |l, _| l.rows().iter().map(|r| (r.key.clone(), r.guides.clone())).collect::<Vec<_>>());
    let inside: Vec<&str> = guides.iter().filter(|(_, g)| !g.is_empty()).map(|(k, _)| k.as_str()).collect();
    assert_eq!(inside, ["f:f-proj", "n:n-1on1", "n:n-retro"]);
    let (first_guide, last_guide) = (&guides[4].1[0], &guides[6].1[0]);
    assert!(first_guide.first && !first_guide.last && last_guide.last && !last_guide.first);
    assert_eq!(first_guide.depth, 0);
}

#[gpui_kit::test]
fn the_flat_list_shows_twelve_cards_in_sort_order_and_the_sort_reorders_them(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    click(cx, "mode-list");
    assert_eq!(list.read_with(cx, |l, _| (l.mode(), l.tree_mode())), (ListMode::Cards, false));
    assert_eq!(list.read_with(cx, |l, _| l.card_ids().to_vec()), UPDATED);
    let q4 = bounds(cx, "card-n-plan");
    assert_eq!(q4.origin.y, px(40.0) + TITLE_ROW_H);
    assert!(drawn(cx, "pin-n-plan").is_some(), "the pinned card keeps its star");
    assert!(drawn(cx, "where-n-plan").is_some(), "All notes names each card's folder");
    assert!(drawn(cx, "card-line-n-plan").is_none(), "no line above the first card");
    assert!(drawn(cx, "card-line-n-groceries").is_some(), "a hairline between cards");
    update(cx, &list, |l, cx| l.set_sort(SortKey::Title, cx));
    let titles = ["n-plan", "n-1on1", "b2", "b1", "n-groceries", "n-ideas", "n-long", "n-math", "n-reading", "n-retro", "n-quick", "b3"];
    assert_eq!(list.read_with(cx, |l, _| l.card_ids().to_vec()), titles, "the pinned note first, then by title");
    update(cx, &list, |l, cx| l.set_sort(SortKey::Created, cx));
    let created = ["n-plan", "n-math", "b3", "b2", "b1", "n-long", "n-quick", "n-retro", "n-ideas", "n-reading", "n-groceries", "n-1on1"];
    assert_eq!(list.read_with(cx, |l, _| l.card_ids().to_vec()), created);
    click(cx, "mode-tree");
    assert!(list.read_with(cx, |l, _| l.tree_mode()));
    assert_eq!(keys(&list, cx)[0], "p:n-plan");
}

#[gpui_kit::test]
fn a_card_holds_its_title_two_lines_of_snippet_and_its_time_folder_and_tags(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    update(cx, &list, |l, cx| l.set_mode(ListMode::Cards, cx));
    let card = bounds(cx, "card-n-1on1");
    let line = bounds(cx, "card-line-n-1on1");
    assert_eq!(line.size.height, px(1.0));
    assert_eq!(line.origin.x, card.origin.x + px(12.0));
    assert_eq!(line.right(), card.right() - px(12.0));
    let where_mark = bounds(cx, "where-n-1on1");
    assert!(where_mark.bottom() <= card.bottom() - CARD_PAD_Y + px(1.0), "the meta line sits inside the padding");
    click(cx, "card-n-groceries");
    assert_eq!(list.read_with(cx, |l, _| l.selected().map(str::to_owned)), Some("n-groceries".to_owned()));
    assert!(drawn(cx, "card-line-n-groceries").is_none(), "the line above the selected card hides");
    assert!(drawn(cx, "card-line-n-reading").is_none(), "and so does the line below it");
    assert!(drawn(cx, "card-line-n-ideas").is_some());
    let reading = bounds(cx, "card-n-reading");
    cx.simulate_mouse_move(reading.center(), None, Modifiers::default());
    cx.run_until_parked();
    assert!(drawn(cx, "card-line-n-ideas").is_none(), "the line under a hovered card hides");
    let card = cx.update(|window, _| window.find_by_label("Groceries"));
    assert_eq!((card.role(), card.selected()), (Some(Role::ListItem), Some(true)));
}

#[gpui_kit::test]
fn the_switch_shows_for_all_notes_and_folders_and_the_other_views_are_always_flat(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    assert!(drawn(cx, "list-mode").is_some());
    set_view(cx, &window, View::Folder("f-work".to_owned()));
    assert!(drawn(cx, "list-mode").is_some());
    assert!(list.read_with(cx, |l, _| l.tree_mode()));
    assert_eq!(keys(&list, cx), ["f:f-proj", "n:n-1on1", "n:n-retro"], "a folder shows what is inside it");
    for view in [View::Pinned, View::Reminders, View::Trash, View::Tag("work".to_owned())] {
        set_view(cx, &window, view.clone());
        assert!(drawn(cx, "list-mode").is_none(), "{view:?}");
        assert!(!list.read_with(cx, |l, _| l.tree_mode()), "{view:?} is a flat list");
        assert_eq!(list.read_with(cx, |l, _| l.mode()), ListMode::Tree, "{view:?} keeps the chosen mode for later");
    }
    set_view(cx, &window, View::Pinned);
    assert_eq!(list.read_with(cx, |l, _| l.card_ids().to_vec()), ["n-plan"]);
    assert!(drawn(cx, "pin-n-plan").is_none(), "Pinned draws no star on its cards");
    set_view(cx, &window, View::Tag("work".to_owned()));
    assert_eq!(list.read_with(cx, |l, _| l.card_ids().to_vec()), ["n-plan", "n-1on1", "n-retro"]);
    set_view(cx, &window, View::Folder("f-work".to_owned()));
    update(cx, &list, |l, cx| l.set_mode(ListMode::Cards, cx));
    assert_eq!(list.read_with(cx, |l, _| l.card_ids().to_vec()), ["n-1on1", "n-retro"], "the flat folder list holds only its own notes");
    assert!(drawn(cx, "where-n-1on1").is_none(), "a folder's cards leave out the folder they are in");
}

#[gpui_kit::test]
fn the_title_names_the_view_and_a_folder_with_its_parents(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    let title = |cx: &mut VisualTestContext| list.read_with(cx, |l, _| l.title());
    assert_eq!(title(cx), [("All notes".to_owned(), false)]);
    set_view(cx, &window, View::Folder("f-proj".to_owned()));
    assert_eq!(title(cx), [("Work / ".to_owned(), true), ("Project Atlas".to_owned(), false)]);
    for (view, text) in [(View::Pinned, "Pinned"), (View::Reminders, "Reminders"), (View::Trash, "Trash"), (View::Tag("books".to_owned()), "#books")] {
        set_view(cx, &window, view);
        assert_eq!(title(cx), [(text.to_owned(), false)]);
    }
    set_view(cx, &window, View::Folder("no-such-folder".to_owned()));
    assert!(title(cx).is_empty());
    assert!(list.read_with(cx, |l, _| l.empty()).is_some(), "a folder that is gone shows the empty text");
}

#[gpui_kit::test]
fn the_selected_note_survives_a_mode_switch_and_a_sort_change(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    click(cx, "row-f:f-home");
    click(cx, "row-n:n-groceries");
    click(cx, "mode-list");
    assert_eq!(list.read_with(cx, |l, _| l.selected().map(str::to_owned)), Some("n-groceries".to_owned()));
    assert_eq!(cx.update(|window, _| window.find_by_label("Groceries").selected()), Some(true));
    update(cx, &list, |l, cx| l.set_sort(SortKey::Title, cx));
    assert_eq!(cx.update(|window, _| window.find_by_label("Groceries").selected()), Some(true));
    click(cx, "mode-tree");
    assert_eq!(list.read_with(cx, |l, _| l.active_row().map(|r| r.key.clone())), Some("n:n-groceries".to_owned()));
    update(cx, &list, |l, cx| l.set_sort(SortKey::Created, cx));
    assert_eq!(list.read_with(cx, |l, _| l.active_row().map(|r| r.key.clone())), Some("n:n-groceries".to_owned()));
    assert_eq!(cx.update(|window, _| window.find_by_label("Groceries").selected()), Some(true));
}

#[gpui_kit::test]
fn a_ten_thousand_note_library_builds_only_the_rows_on_screen(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, big_library(10_000));
    let list = note_list(cx, &window);
    update(cx, &list, |l, cx| l.set_mode(ListMode::Cards, cx));
    assert_eq!(list.read_with(cx, |l, _| l.card_ids().len()), 10_000);
    let built = list.read_with(cx, |l, _| l.rows_built());
    assert!((1..=20).contains(&built), "{built} cards built for one window");
    assert!(drawn(cx, "card-n-00000").is_some());
    assert!(drawn(cx, "card-n-09999").is_none());
    update(cx, &list, |l, cx| l.scroll_to_end(cx));
    cx.run_until_parked();
    assert!(drawn(cx, "card-n-09999").is_some(), "scrolling to the end shows the last note");
    assert!(drawn(cx, "card-n-00000").is_none());
    let built = list.read_with(cx, |l, _| l.rows_built());
    assert!((1..=20).contains(&built), "{built} cards built at the end");
}

#[gpui_kit::test]
fn a_ten_thousand_note_folder_view_builds_only_the_rows_on_screen(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, big_library(10_000));
    let list = note_list(cx, &window);
    assert_eq!(keys(&list, cx).last().map(String::as_str), Some("m:"), "the root shows ten notes and See more");
    click(cx, "row-m:");
    assert_eq!(list.read_with(cx, |l, _| l.rows().len()), 10_000);
    let built = list.read_with(cx, |l, _| l.rows_built());
    assert!((1..=40).contains(&built), "{built} rows built for one window");
    update(cx, &list, |l, cx| l.scroll_to_end(cx));
    cx.run_until_parked();
    assert!(drawn(cx, "row-n:n-09999").is_some(), "scrolling to the end shows the last note");
    assert!(drawn(cx, "row-n:n-00000").is_none());
}

fn with_empty_folder() -> Value {
    with(sample_library(NOW), "folders", json!({ "id": "f-empty", "name": "Empty", "parentId": null, "createdAt": NOW }))
}

#[gpui_kit::test]
fn each_empty_view_shows_its_text_from_notes_app(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, with_empty_folder());
    let list = note_list(cx, &window);
    assert!(list.read_with(cx, |l, _| l.empty()).is_none());
    assert!(drawn(cx, "list-empty").is_none());
    for view in [View::Trash, View::Reminders, View::Tag("no-such-tag".to_owned()), View::Folder("f-empty".to_owned())] {
        set_view(cx, &window, view.clone());
        assert_eq!(list.read_with(cx, |l, _| l.empty()), Some(empty_text(&view, Os::CURRENT)), "{view:?}");
        assert!(drawn(cx, "list-empty-title").is_some(), "{view:?}");
        assert_eq!(drawn(cx, "list-empty-sub").is_some(), !matches!(view, View::Tag(_)), "{view:?}");
    }
    update(cx, &list, |l, cx| l.set_mode(ListMode::Cards, cx));
    assert_eq!(list.read_with(cx, |l, _| l.empty()), Some(empty_text(&View::Folder("f-empty".to_owned()), Os::CURRENT)), "the flat list too");
}

#[gpui_kit::test]
fn an_empty_library_says_no_notes_yet_and_nothing_pinned(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [] }));
    let list = note_list(cx, &window);
    assert_eq!(list.read_with(cx, |l, _| l.empty()), Some(empty_text(&View::All, Os::CURRENT)));
    update(cx, &list, |l, cx| l.set_mode(ListMode::Cards, cx));
    assert_eq!(list.read_with(cx, |l, _| l.empty()), Some(empty_text(&View::All, Os::CURRENT)));
    set_view(cx, &window, View::Pinned);
    assert_eq!(list.read_with(cx, |l, _| l.empty()), Some(empty_text(&View::Pinned, Os::CURRENT)));
    cx.simulate_keystrokes("down enter");
    assert!(list.read_with(cx, |l, _| l.selected().is_none()));
}

#[test]
fn the_empty_texts_are_notes_apps_words_with_mac_keys_on_a_mac() {
    let cases = [
        (View::All, "No notes yet", "Press Ctrl+N to write your first note.", "Press Cmd+N to write your first note."),
        (View::Folder("f".to_owned()), "This folder is empty", "Press Ctrl+N to write a note here.", "Press Cmd+N to write a note here."),
        (View::Pinned, "Nothing pinned", "Pin a note (Ctrl+D) to keep it at the top.", "Pin a note (Cmd+D) to keep it at the top."),
        (View::Reminders, "No reminders", "Set one from a note\u{2019}s More menu, or press Ctrl+Shift+M.", "Set one from a note\u{2019}s More menu, or press Cmd+Shift+M."),
        (View::Trash, "Trash is empty", "Notes you delete wait here until you empty the trash.", "Notes you delete wait here until you empty the trash."),
        (View::Tag("t".to_owned()), "No notes with this tag", "", ""),
    ];
    for (view, title, windows, mac) in cases {
        assert_eq!(empty_text(&view, Os::Windows), (title, windows.to_owned()));
        assert_eq!(empty_text(&view, Os::Linux), (title, windows.to_owned()));
        assert_eq!(empty_text(&view, Os::MacOs), (title, mac.to_owned()));
    }
}

#[test]
fn key_text_follows_notes_apps_mac_rules() {
    assert_eq!(key_text("Ctrl+Y and Ctrl+Space", Os::MacOs), "Cmd+Shift+Z and Control+Space");
    assert_eq!(key_text("Ctrl+Alt+[ or Alt+F", Os::MacOs), "Control+Option+[ or Option+F");
    assert_eq!(key_text("Ctrl+Shift+Del", Os::MacOs), "Cmd+Shift+Delete");
    assert_eq!(key_text("Press Ctrl", Os::MacOs), "Press Cmd");
    assert_eq!(key_text("Ctrl then", Os::MacOs), "Cmd then");
    assert_eq!(key_text("XCtrl+N, Ctrlx, Alt then", Os::MacOs), "XCtrl+N, Ctrlx, Alt then", "only whole words before +, a space or the end");
    assert_eq!(key_text("Ctrl+Y", Os::Windows), "Ctrl+Y");
}

#[gpui_kit::test]
fn the_sort_dropdown_lists_three_sorts_marks_the_chosen_one_and_closes_on_a_choice(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    assert_eq!(SORTS.map(|(_, label)| label), ["Last edited", "Newest", "Title"]);
    assert_eq!(sort_label(SortKey::Created), "Newest");
    let trigger = bounds(cx, "sort-trigger");
    assert_eq!(trigger.size.height, px(24.0));
    let combo = cx.update(|window, _| window.find_by_label("Sort notes"));
    assert_eq!((combo.role(), combo.expanded()), (Some(Role::ComboBox), Some(false)));
    click(cx, "sort-trigger");
    assert!(list.read_with(cx, |l, _| l.sort_menu_open()));
    let menu = bounds(cx, "sort-menu");
    assert!(menu.origin.y >= trigger.bottom(), "the menu opens below the trigger");
    assert!(menu.size.height <= px(320.0));
    let rows: Vec<_> = SORTS.iter().map(|(_, label)| bounds(cx, &format!("sort-option-{label}"))).collect();
    for row in &rows {
        assert_eq!(row.size.height, px(28.0));
    }
    let chosen = cx.update(|window, _| window.find_by_label("Last edited"));
    assert_eq!((chosen.role(), chosen.selected()), (Some(Role::ListBoxOption), Some(true)));
    click(cx, "sort-option-Title");
    assert_eq!(list.read_with(cx, |l, _| (l.sort(), l.sort_menu_open())), (SortKey::Title, false));
    assert!(drawn(cx, "sort-menu").is_none());
    click(cx, "sort-trigger");
    click(cx, "sort-trigger");
    assert!(!list.read_with(cx, |l, _| l.sort_menu_open()), "the trigger closes the open menu");
    click(cx, "sort-trigger");
    click(cx, "row-f:f-home");
    assert!(!list.read_with(cx, |l, _| l.sort_menu_open()), "a press outside closes it");
    assert_eq!(list.read_with(cx, |l, _| l.sort()), SortKey::Title, "closing chooses nothing");
}

#[gpui_kit::test]
fn the_sort_dropdown_works_from_the_keyboard(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    click(cx, "sort-trigger");
    cx.simulate_keystrokes("down");
    assert!(drawn(cx, "sort-ring-Newest").is_some(), "the keyboard cursor shows its ring");
    cx.simulate_keystrokes("down down enter");
    assert_eq!(list.read_with(cx, |l, _| (l.sort(), l.sort_menu_open())), (SortKey::Title, false));
    click(cx, "sort-trigger");
    cx.simulate_keystrokes("up escape");
    assert_eq!(list.read_with(cx, |l, _| (l.sort(), l.sort_menu_open())), (SortKey::Title, false), "escape closes without choosing");
    cx.simulate_keystrokes("space");
    assert!(list.read_with(cx, |l, _| l.sort_menu_open()), "space on the focused trigger opens it");
    cx.simulate_keystrokes("up up up up enter");
    assert_eq!(list.read_with(cx, |l, _| l.sort()), SortKey::Updated, "up stops at the first sort");
}

#[gpui_kit::test]
fn choosing_a_sort_with_enter_keeps_the_keyboard_on_the_sort_button(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    click(cx, "sort-trigger");
    press(cx, "down enter");
    assert_eq!(list.read_with(cx, |l, _| (l.sort(), l.sort_menu_open())), (SortKey::Created, false));
    press(cx, if cfg!(target_os = "macos") { "cmd-p" } else { "ctrl-p" });
    assert!(window.read_with(cx, |w, cx| w.palette().read(cx).is_open()), "the shortcuts work");
    press(cx, "escape");
    press(cx, "enter");
    assert!(list.read_with(cx, |l, _| l.sort_menu_open()), "Enter opens the menu again without a click");
    press(cx, "down space");
    assert_eq!(list.read_with(cx, |l, _| (l.sort(), l.sort_menu_open())), (SortKey::Title, false), "Space chooses as Enter does");
    press(cx, "up");
    assert!(list.read_with(cx, |l, _| l.sort_menu_open()), "an arrow opens it too");
    press(cx, "enter");
    assert_eq!(list.read_with(cx, |l, _| (l.sort(), l.sort_menu_open())), (SortKey::Title, false), "choosing the same sort changes nothing");
    press(cx, "space");
    assert!(list.read_with(cx, |l, _| l.sort_menu_open()), "and keeps the keyboard");
    click(cx, "sort-option-Newest");
    assert_eq!(list.read_with(cx, |l, _| (l.sort(), l.sort_menu_open())), (SortKey::Created, false));
    press(cx, "enter");
    assert!(list.read_with(cx, |l, _| l.sort_menu_open()), "a click on a sort keeps the keyboard too");
}

#[gpui_kit::test]
fn sort_and_mode_start_from_the_librarys_saved_settings(cx: &mut TestAppContext) {
    let mut library = sample_library(NOW);
    library["settings"] = json!({ "sort": "title", "listMode": "list", "listLayout": 1, "treeExpanded": ["f-work"] });
    let (cx, window, _dir) = open(cx, library);
    let list = note_list(cx, &window);
    assert_eq!(list.read_with(cx, |l, _| (l.sort(), l.mode())), (SortKey::Title, ListMode::Cards));
    update(cx, &list, |l, cx| l.set_mode(ListMode::Tree, cx));
    assert!(keys(&list, cx).contains(&"f:f-proj".to_owned()), "the saved open folders start open");
    assert_eq!(ListMode::from_setting("tree"), ListMode::Tree);
    assert_eq!(ListMode::from_setting("anything else"), ListMode::Tree);
    assert_eq!(ListMode::from_setting("list"), ListMode::Cards);
}

#[gpui_kit::test]
fn the_list_follows_the_window_theme(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    window.update(cx, |v, cx| v.follow_appearance(WindowAppearance::Dark, cx));
    assert_eq!(list.read_with(cx, |l, _| l.theme()), &DARK);
    window.update(cx, |v, cx| v.follow_appearance(WindowAppearance::Light, cx));
    assert_eq!(list.read_with(cx, |l, _| l.theme()), &LIGHT);
}

#[gpui_kit::test]
fn choosing_a_view_in_the_sidebar_feeds_the_list(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    let list = note_list(cx, &window);
    click(cx, "folder-f-home");
    assert_eq!(list.read_with(cx, |l, _| l.view().clone()), View::Folder("f-home".to_owned()));
    assert_eq!(keys(&list, cx), ["n:n-groceries", "n:n-ideas"]);
    click(cx, "view-pinned");
    assert_eq!(list.read_with(cx, |l, _| l.view().clone()), View::Pinned);
}

#[gpui_kit::test]
fn the_list_shows_at_the_smallest_window(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = open_library(cx, sample_library(NOW), (760.0, 480.0));
    assert!(drawn(cx, "list-title-row").is_some());
    assert!(drawn(cx, "row-p:n-plan").is_some());
    assert!(drawn(cx, "sort-trigger").is_some_and(|b| b.right() <= px(232.0 + 300.0)));
}

fn with_marks() -> Value {
    let lock = json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" });
    let library = with(
        sample_library(NOW),
        "notes",
        json!({
            "id": "n-marks", "title": "Every mark", "body": "", "tags": [], "folderId": null, "pinned": true,
            "sticky": {}, "lock": lock, "live": { "role": "host", "url": "http://example.invalid" },
            "filePath": "docs/report.pdf", "fileKind": "pdf", "remindAt": NOW - MINUTE,
            "createdAt": NOW, "updatedAt": NOW + MINUTE,
        }),
    );
    let library = with(
        library,
        "notes",
        json!({ "id": "n-later", "title": "Later", "body": "Soon", "tags": [], "folderId": null, "pinned": false, "remindAt": NOW + 24 * 60 * MINUTE, "createdAt": NOW, "updatedAt": NOW - 2 * MINUTE }),
    );
    with(
        library,
        "notes",
        json!({ "id": "n-gone", "title": "Gone", "body": "Old", "tags": [], "folderId": null, "pinned": false, "remindAt": NOW + MINUTE, "trashedAt": NOW, "createdAt": NOW, "updatedAt": NOW }),
    )
}

#[gpui_kit::test]
fn the_trailing_marks_follow_the_title_in_notes_apps_order_with_the_pin_last(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, with_marks());
    let list = note_list(cx, &window);
    assert_eq!(keys(&list, cx)[0..2], ["n:n-marks", "p:n-plan"], "both pinned notes lead; only the one from a folder is away from home");
    let order = ["sticky", "lock", "live", "file", "remind", "pin"].map(|mark| bounds(cx, &format!("{mark}-n-marks")));
    for pair in order.windows(2) {
        assert!(pair[0].right() <= pair[1].left(), "{:?} before {:?}", pair[0], pair[1]);
    }
    assert!(order[4].size.width <= bounds(cx, "row-n:n-marks").size.width * 0.4 + px(1.0), "a mark with text takes at most 40% of the row");
    assert!(drawn(cx, "remind-n-later").is_some(), "a reminder still to come shows its time too");
    assert!(drawn(cx, "pin-n-later").is_none());
    update(cx, &list, |l, cx| l.set_mode(ListMode::Cards, cx));
    assert!(drawn(cx, "remind-n-marks").is_some() && drawn(cx, "pin-n-marks").is_some(), "cards share the title line");
    set_view(cx, &window, View::Trash);
    assert_eq!(list.read_with(cx, |l, _| l.card_ids().to_vec()), ["n-gone"]);
    assert!(drawn(cx, "card-n-gone").is_some());
    assert!(drawn(cx, "remind-n-gone").is_none(), "a note in the trash shows no reminder");
    set_view(cx, &window, View::Reminders);
    assert_eq!(list.read_with(cx, |l, _| l.card_ids().to_vec()), ["n-marks", "n-later"], "reminders list soonest first");
}

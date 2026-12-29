use std::collections::HashSet;
use std::fs;
use std::sync::atomic::Ordering;

use notes_core::dashboard::{CardSize, Dashboard, DashboardItem, DashboardSort, DashboardView, FolderTile, HomeLook, HomeSection, JumpBack, Layout, RECENT_MAX};
use notes_core::store::{ListOpts, NoteInput, OutlineRow, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};

#[path = "support/library.rs"]
mod library;
#[path = "support/strings.rs"]
mod strings;
use library::Bench;
use strings::strings;

const SORTS: [DashboardSort; 6] = [DashboardSort::Updated, DashboardSort::Created, DashboardSort::Opened, DashboardSort::Title, DashboardSort::TitleDesc, DashboardSort::Manual];

fn sorted_by(sort: DashboardSort) -> DashboardView {
    DashboardView { sort, ..DashboardView::default() }
}

fn write(bench: &Bench, name: &str, text: &str) {
    fs::write(bench.dir.path().join(name), text).expect("write");
}

fn read(bench: &Bench, name: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(bench.dir.path().join(name)).expect("the file")).expect("json")
}

fn write_library(bench: &Bench, folders: Value, notes: Value) {
    write(bench, "notes.json", &json!({ "schemaVersion": 2, "folders": folders, "notes": notes, "settings": {} }).to_string());
}

fn school() -> Bench {
    let bench = Bench::new();
    write_library(
        &bench,
        json!([
            { "id": "school", "name": "School", "createdAt": 1 },
            { "id": "maths", "name": "Maths", "parentId": "school", "createdAt": 50 },
            { "id": "art", "name": "Art", "parentId": "school", "createdAt": 60 },
            { "id": "sums", "name": "Sums", "parentId": "maths", "createdAt": 70 },
            { "id": "work", "name": "Work", "createdAt": 2 },
            { "id": "attic", "name": "Attic", "createdAt": 3 },
        ]),
        json!([
            { "id": "b", "title": "Banana", "folderId": "school", "createdAt": 30, "updatedAt": 100 },
            { "id": "a", "title": "apple", "folderId": "school", "createdAt": 20, "updatedAt": 300 },
            { "id": "c", "title": "Cherry", "folderId": "school", "createdAt": 10, "updatedAt": 200 },
            { "id": "p", "title": "Plum", "folderId": "school", "pinned": true, "createdAt": 5, "updatedAt": 5 },
            { "id": "deep", "title": "Deep", "folderId": "sums", "createdAt": 40, "updatedAt": 900 },
            { "id": "paint", "title": "Paint", "folderId": "art", "createdAt": 41, "updatedAt": 400 },
            { "id": "job", "title": "Job", "folderId": "work", "createdAt": 42, "updatedAt": 500 },
            { "id": "loose", "title": "Loose", "createdAt": 43, "updatedAt": 600 },
            { "id": "star", "title": "Star", "pinned": true, "createdAt": 44, "updatedAt": 700 },
            { "id": "gone", "title": "Gone", "folderId": "school", "trashedAt": 9, "createdAt": 45, "updatedAt": 800 },
        ]),
    );
    bench
}

fn row_ids(rows: &[OutlineRow]) -> Vec<&str> {
    rows.iter().map(|r| r.id.as_str()).collect()
}

fn item_ids(board: &Dashboard) -> Vec<&str> {
    board.contents.iter().map(DashboardItem::id).collect()
}

fn tile_ids(tiles: &[FolderTile]) -> Vec<&str> {
    tiles.iter().map(|t| t.folder.id.as_str()).collect()
}

fn board(store: &Store, id: &str) -> Dashboard {
    store.dashboard(id).expect("a dashboard")
}

#[test]
fn every_dashboard_setting_is_saved_and_read_back() {
    let bench = school();
    let mut store = bench.open();
    let list = DashboardView { layout: Layout::List, size: CardSize::Small, sort: DashboardSort::TitleDesc };
    store.set_default_view(DashboardView { size: CardSize::Large, ..DashboardView::default() }).expect("saved");
    assert!(store.set_view("school", list).expect("saved"));
    assert!(store.set_order("school", strings(&["c", "maths", "a"])).expect("saved"));
    assert!(store.set_folder_pinned("work", true).expect("saved"));
    assert_eq!(
        read(&bench, "dashboards.json"),
        json!({
            "default": { "layout": "grid", "size": "large", "sort": "updated" },
            "folders": {
                "school": { "view": { "layout": "list", "size": "small", "sort": "titleDesc" }, "order": ["c", "maths", "a"] },
                "work": { "pinned": true },
            },
        })
    );
    let reopened = bench.open();
    assert_eq!(reopened.view_of("school"), list);
    assert_eq!(reopened.view_of("work"), DashboardView { size: CardSize::Large, ..DashboardView::default() });
    assert_eq!(reopened.folder_settings("school"), store.folder_settings("school"));
    assert_eq!(reopened.home(), store.home());
}

#[test]
fn a_scheme_and_a_background_already_in_the_file_survive_a_save() {
    let bench = school();
    write(
        &bench,
        "dashboards.json",
        &json!({ "folders": { "school": { "scheme": "ocean", "background": "school.png" }, "work": { "scheme": "neon", "background": 7 } } }).to_string(),
    );
    let mut store = bench.open();
    store.set_folder_pinned("school", true).expect("saved");
    assert_eq!(read(&bench, "dashboards.json")["folders"], json!({ "school": { "pinned": true, "scheme": "ocean", "background": "school.png" } }));
}

#[test]
fn dashboards_json_that_is_not_json_or_not_an_object_means_the_defaults() {
    for text in ["", "{", "[]", "7", "null", "\"x\"", "{\"default\":3,\"folders\":[1]}", "{\"folders\":{\"school\":\"x\"}}"] {
        let bench = school();
        write(&bench, "dashboards.json", text);
        let mut store = bench.open();
        assert_eq!(store.view_of("school"), DashboardView::default(), "{text}");
        assert_eq!(store.folder_settings("school"), None, "{text}");
        store.set_folder_pinned("school", true).expect("saving goes on");
        assert_eq!(read(&bench, "dashboards.json")["folders"], json!({ "school": { "pinned": true } }), "{text}");
    }
}

#[test]
fn a_bad_value_falls_back_to_the_default_view_and_leaves_the_rest() {
    let bench = school();
    let file = json!({
        "default": { "layout": "list", "size": 9, "sort": "created", "later": 1 },
        "folders": {
            "school": { "view": { "layout": "mosaic", "size": "small", "sort": null }, "order": ["c", 4, null, "a"], "pinned": "yes" },
            "work": { "view": "wide", "pinned": true },
        },
    });
    write(&bench, "dashboards.json", &file.to_string());
    let store = bench.open();
    assert_eq!(store.view_of("attic"), DashboardView { layout: Layout::List, size: CardSize::Medium, sort: DashboardSort::Created });
    assert_eq!(store.view_of("school"), DashboardView { layout: Layout::List, size: CardSize::Small, sort: DashboardSort::Created });
    let school = store.folder_settings("school").expect("settings");
    assert_eq!((&school.order, school.pinned), (&strings(&["c", "a"]), false));
    assert_eq!(store.view_of("work"), store.view_of("attic"));
    assert!(store.folder_settings("work").expect("settings").pinned);
}

#[test]
fn deleted_folders_and_notes_leave_dashboards_json_on_the_next_save() {
    let bench = school();
    let mut store = bench.open();
    store.set_folder_pinned("work", true).expect("saved");
    store.set_order("school", strings(&["art", "gone", "b", "never", "maths"])).expect("saved");
    assert_eq!(read(&bench, "dashboards.json")["folders"]["school"]["order"], json!(["art", "gone", "b", "maths"]), "an id that was never here is not kept");
    store.delete_folder("work").expect("saved").expect("found").expect("deleted");
    store.delete_folder("art").expect("saved").expect("found").expect("deleted");
    store.empty_trash().expect("emptied");
    assert!(read(&bench, "dashboards.json")["folders"].get("work").is_some(), "nothing is written until the next save");
    store.set_folder_pinned("attic", true).expect("saved");
    assert_eq!(read(&bench, "dashboards.json")["folders"], json!({ "attic": { "pinned": true }, "school": { "order": ["b", "maths"] } }));
}

#[test]
fn a_folder_that_is_not_in_the_library_has_no_dashboard_and_takes_no_settings() {
    let bench = school();
    let mut store = bench.open();
    assert_eq!(store.dashboard("nowhere"), None);
    assert!(!store.set_view("nowhere", DashboardView::default()).expect("no write"));
    assert!(!store.set_order("nowhere", strings(&["a"])).expect("no write"));
    assert!(!store.set_folder_pinned("nowhere", true).expect("no write"));
    assert!(!store.note_opened("nowhere").expect("no write"));
    assert!(!store.note_opened("gone").expect("no write"), "a note in the trash is not opened");
    assert!(!bench.dir.path().join("dashboards.json").exists() && !bench.dir.path().join("recent.json").exists());
}

#[test]
fn a_subfolder_follows_the_view_of_the_dashboard_it_is_in_until_it_has_its_own() {
    let bench = school();
    let mut store = bench.open();
    let list = DashboardView { layout: Layout::List, ..DashboardView::default() };
    let large = DashboardView { size: CardSize::Large, ..DashboardView::default() };
    store.set_view("school", list).expect("saved");
    assert_eq!((store.view_of("sums"), store.view_of("work")), (list, DashboardView::default()));
    store.set_view("maths", large).expect("saved");
    assert_eq!((store.view_of("sums"), store.view_of("art")), (large, list));
}

#[test]
fn each_sort_puts_pinned_notes_first_except_manual() {
    let bench = school();
    let mut store = bench.open();
    for id in ["paint", "c", "b"] {
        store.note_opened(id).expect("opened");
    }
    store.set_order("school", strings(&["c", "art", "p"])).expect("saved");
    let expected: [(DashboardSort, &[&str], &[&str]); 6] = [
        (DashboardSort::Updated, &["p"], &["maths", "art", "a", "c", "b"]),
        (DashboardSort::Created, &["p"], &["art", "maths", "b", "a", "c"]),
        (DashboardSort::Opened, &["p"], &["art", "maths", "b", "c", "a"]),
        (DashboardSort::Title, &["p"], &["art", "maths", "a", "b", "c"]),
        (DashboardSort::TitleDesc, &["p"], &["maths", "art", "c", "b", "a"]),
        (DashboardSort::Manual, &[], &["c", "art", "p", "maths", "a", "b"]),
    ];
    for (sort, pinned, contents) in expected {
        store.set_view("school", sorted_by(sort)).expect("saved");
        let board = board(&store, "school");
        assert_eq!((row_ids(&board.pinned), item_ids(&board)), (pinned.to_vec(), contents.to_vec()), "{sort:?}");
        assert_eq!(board.view.sort, sort);
    }
}

#[test]
fn several_pinned_notes_follow_the_sort_too() {
    let bench = school();
    let mut store = bench.open();
    store.toggle_pin("c").expect("saved");
    store.toggle_pin("a").expect("saved");
    store.note_opened("p").expect("opened");
    for (sort, pinned) in [(DashboardSort::Title, ["a", "c", "p"]), (DashboardSort::TitleDesc, ["p", "c", "a"]), (DashboardSort::Created, ["a", "c", "p"])] {
        store.set_view("school", sorted_by(sort)).expect("saved");
        assert_eq!(row_ids(&board(&store, "school").pinned), pinned, "{sort:?}");
    }
    store.set_view("school", sorted_by(DashboardSort::Opened)).expect("saved");
    assert_eq!(row_ids(&board(&store, "school").pinned)[0], "p");
}

#[test]
fn pinned_subfolders_come_first_except_in_manual() {
    let bench = school();
    let mut store = bench.open();
    store.set_folder_pinned("art", true).expect("saved");
    for sort in SORTS {
        store.set_view("school", sorted_by(sort)).expect("saved");
        let board = board(&store, "school");
        let first = item_ids(&board)[0];
        assert_eq!(first, if sort == DashboardSort::Manual { "maths" } else { "art" }, "{sort:?}");
    }
}

#[test]
fn a_folder_tile_counts_the_notes_under_it() {
    let store = school().open();
    let board = board(&store, "school");
    let DashboardItem::Folder(maths) = &board.contents[0] else { panic!("a folder first") };
    assert_eq!((maths.folder.id.as_str(), maths.folder.count, maths.folder.total, maths.pinned), ("maths", 0, 1, false));
}

#[test]
fn recent_json_keeps_the_last_thirty_opened_notes_newest_first() {
    let bench = Bench::new();
    let notes: Vec<Value> = (0..40).map(|i| json!({ "id": format!("n{i}"), "title": format!("Note {i}") })).collect();
    write_library(&bench, json!([]), json!(notes));
    let mut store = bench.open();
    for i in 0..40 {
        bench.clock.tick(1);
        assert!(store.note_opened(&format!("n{i}")).expect("saved"));
    }
    bench.clock.tick(1);
    store.note_opened("n20").expect("saved");
    let expected: Vec<String> = std::iter::once(20).chain((10..40).rev().filter(|i| *i != 20)).map(|i| format!("n{i}")).collect();
    assert_eq!(expected.len(), RECENT_MAX);
    assert_eq!(row_ids(&store.home().recent), expected);
    assert_eq!(row_ids(&bench.open().home().recent), expected);
    let file = read(&bench, "recent.json");
    assert_eq!(file.as_array().map(Vec::len), Some(RECENT_MAX));
    assert_eq!((&file[0], &file[1]), (&json!({ "id": "n20", "at": 1_000_041 }), &json!({ "id": "n39", "at": 1_000_040 })));
}

#[test]
fn trashed_and_deleted_notes_are_left_out_of_the_recent_ones() {
    let bench = school();
    write(&bench, "recent.json", &json!([{ "id": "gone", "at": 9 }, { "id": "b", "at": 8 }, { "id": "never", "at": 7 }, { "id": "a", "at": 6 }]).to_string());
    let mut store = bench.open();
    assert_eq!(row_ids(&store.home().recent), ["b", "a"]);
    store.trash("b").expect("trashed");
    assert_eq!(row_ids(&store.home().recent), ["a"]);
    store.note_opened("c").expect("saved");
    assert_eq!(row_ids(&store.home().recent), ["c", "a"]);
    let kept = read(&bench, "recent.json").as_array().expect("a list").iter().map(|o| o["id"].as_str().expect("an id").to_owned()).collect::<Vec<_>>();
    assert_eq!(kept, ["c", "gone", "b", "a"], "only the deleted note leaves the file");
    store.restore("b").expect("restored");
    assert_eq!(row_ids(&store.home().recent), ["c", "b", "a"], "a restored note is back in its place");
}

fn set_aside(bench: &Bench, name: &str) -> Vec<String> {
    let prefix = format!("{name}.corrupt-");
    let names = fs::read_dir(bench.dir.path()).expect("the folder").map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned());
    names.filter(|n| n.starts_with(&prefix)).map(|n| fs::read_to_string(bench.dir.path().join(n)).expect("the copy")).collect()
}

#[test]
fn a_damaged_file_is_copied_aside_once_before_it_is_replaced() {
    let bench = school();
    write(&bench, "dashboards.json", "{\"folders\":{\"school\":{\"pinned\":true}},}");
    write(&bench, "recent.json", "[{\"id\":\"a\"");
    let mut store = bench.open();
    assert!(set_aside(&bench, "dashboards.json").is_empty(), "opening writes nothing");
    bench.refuse_moves_to(Some(".corrupt-"));
    assert_eq!(store.set_folder_pinned("work", true).expect_err("no copy, no write").code, "EPERM");
    assert_eq!(store.note_opened("b").expect_err("no copy, no write").code, "EPERM");
    assert!(fs::read_to_string(bench.dir.path().join("dashboards.json")).expect("the file").ends_with(",}"));
    bench.refuse_moves_to(None);
    for id in ["work", "attic"] {
        store.set_folder_pinned(id, true).expect("saved");
    }
    for id in ["a", "b"] {
        store.note_opened(id).expect("saved");
    }
    assert_eq!(set_aside(&bench, "dashboards.json"), ["{\"folders\":{\"school\":{\"pinned\":true}},}"]);
    assert_eq!(set_aside(&bench, "recent.json"), ["[{\"id\":\"a\""]);
    assert_eq!(read(&bench, "dashboards.json")["folders"], json!({ "attic": { "pinned": true }, "work": { "pinned": true } }));
}

#[test]
fn a_damaged_file_whose_copy_name_cannot_be_checked_is_not_replaced() {
    let bench = school();
    write(&bench, "dashboards.json", "{ damaged");
    write(&bench, "recent.json", "[ damaged");
    let mut store = bench.open();
    *bench.faults.refused_checks.lock().expect("faults") = Some(".corrupt-");
    assert_eq!(store.set_folder_pinned("work", true).expect_err("refused").code, "EPERM");
    assert_eq!(store.note_opened("a").expect_err("refused").code, "EPERM");
    *bench.faults.refused_checks.lock().expect("faults") = None;
    let text = |name: &str| fs::read_to_string(bench.dir.path().join(name)).expect("the file");
    assert_eq!((text("dashboards.json"), text("recent.json")), ("{ damaged".to_owned(), "[ damaged".to_owned()));
    assert!(store.set_folder_pinned("work", true).expect("saved once the folder reads again"));
    assert_eq!(set_aside(&bench, "dashboards.json"), ["{ damaged"]);
}

#[test]
fn a_damaged_file_whose_replacement_fails_stays_as_it_was_with_no_copy_left() {
    let bench = school();
    write(&bench, "dashboards.json", "{ damaged");
    write(&bench, "recent.json", "[ damaged");
    let mut store = bench.open();
    let before = store.home();
    bench.fail_writes(true);
    for _ in 0..2 {
        assert_eq!(store.set_folder_pinned("work", true).expect_err("refused").code, "EPERM");
        assert_eq!(store.note_opened("a").expect_err("refused").code, "EPERM");
    }
    let text = |name: &str| fs::read_to_string(bench.dir.path().join(name)).expect("the file");
    assert_eq!((text("dashboards.json"), text("recent.json"), store.home()), ("{ damaged".to_owned(), "[ damaged".to_owned(), before));
    assert!(set_aside(&bench, "dashboards.json").is_empty() && set_aside(&bench, "recent.json").is_empty());
    bench.fail_writes(false);
    store.set_folder_pinned("work", true).expect("saved");
    assert_eq!(set_aside(&bench, "dashboards.json"), ["{ damaged"]);
}

#[test]
fn a_damaged_file_that_was_deleted_since_does_not_stop_saving() {
    let bench = school();
    write(&bench, "dashboards.json", "{ damaged");
    write(&bench, "recent.json", "[ damaged");
    let mut store = bench.open();
    for name in ["dashboards.json", "recent.json"] {
        fs::remove_file(bench.dir.path().join(name)).expect("removed");
    }
    store.set_folder_pinned("work", true).expect("saved");
    store.note_opened("a").expect("saved");
    assert_eq!(bench.open().home(), store.home());
}

fn with_settings_and_an_opened_note() -> (Bench, Store) {
    let bench = school();
    let mut store = bench.open();
    store.save().expect("saved, with a backup");
    assert_eq!(fs::read_dir(&store.backup_dir).expect("backups").count(), 1);
    let new = store.create_folder("New", None).expect("saved");
    let page = store.create(NoteInput { folder_id: Some(new.id.clone()), ..NoteInput::default() }).expect("saved");
    store.set_folder_pinned(&new.id, true).expect("saved");
    store.note_opened(&page.id).expect("saved");
    (bench, store)
}

#[test]
fn a_library_that_came_from_a_backup_drops_no_settings() {
    let (bench, store) = with_settings_and_an_opened_note();
    let before = (read(&bench, "dashboards.json")["folders"].clone(), read(&bench, "recent.json")[0].clone());
    fs::remove_file(&store.journal_file).expect("removed");
    write(&bench, "notes.json", "{ damaged");
    let mut older = bench.open();
    assert!(older.recovered_from_backup && older.get_folder("school").is_some() && older.library.folders.len() < store.library.folders.len());
    older.set_default_view(sorted_by(DashboardSort::Title)).expect("saved");
    older.note_opened("a").expect("saved");
    assert_eq!((read(&bench, "dashboards.json")["folders"].clone(), read(&bench, "recent.json")[1].clone()), before);
}

#[test]
fn a_library_that_was_missing_at_start_drops_no_settings() {
    let (bench, store) = with_settings_and_an_opened_note();
    let (settings, opened) = (read(&bench, "dashboards.json")["folders"].clone(), read(&bench, "recent.json")[0].clone());
    for file in [&store.file, &store.journal_file] {
        fs::remove_file(file).expect("removed");
    }
    let mut empty = bench.open();
    assert!(empty.library.folders.is_empty() && empty.save_blocked.is_none());
    let first = empty.create_folder("First", None).expect("saved");
    let page = empty.create(NoteInput::default()).expect("saved");
    empty.set_folder_pinned(&first.id, true).expect("saved");
    empty.note_opened(&page.id).expect("saved");
    let mut expected = settings;
    expected[first.id.as_str()] = json!({ "pinned": true });
    assert_eq!(read(&bench, "dashboards.json")["folders"], expected);
    assert_eq!(read(&bench, "recent.json")[1], opened);
}

#[test]
fn recent_json_with_bad_entries_keeps_the_good_ones() {
    let bench = school();
    write(
        &bench,
        "recent.json",
        &json!([{ "id": "b", "at": 8 }, 5, null, { "id": "a" }, { "id": "", "at": 1 }, { "at": 3 }, { "id": "b", "at": 2 }, { "id": "c", "at": 1.5 }]).to_string(),
    );
    assert_eq!(row_ids(&bench.open().home().recent), ["b", "c"]);
}

#[test]
fn before_any_note_is_recorded_the_recent_ones_are_the_last_modified() {
    for text in ["", "{", "{\"id\":\"b\"}", "[]", "[{\"id\":\"gone\",\"at\":1}]"] {
        let bench = school();
        write(&bench, "recent.json", text);
        let mut store = bench.open();
        assert_eq!(row_ids(&store.home().recent), ["deep", "star", "loose", "job", "paint", "a", "c", "b", "p"], "{text}");
        assert_eq!(row_ids(&board(&store, "school").recent), ["deep", "paint", "a", "c", "b", "p"], "{text}");
        store.note_opened("job").expect("saved");
        assert_eq!(row_ids(&store.home().recent), ["job"], "{text}");
        assert!(board(&store, "school").recent.is_empty(), "nothing in it was opened yet");
    }
}

#[test]
fn a_dashboard_shows_recent_notes_from_its_subfolders_and_not_from_others() {
    let bench = school();
    let mut store = bench.open();
    for id in ["job", "p", "deep", "loose"] {
        store.note_opened(id).expect("saved");
    }
    assert_eq!(row_ids(&board(&store, "school").recent), ["deep", "p"]);
    assert_eq!(row_ids(&board(&store, "maths").recent), ["deep"]);
    assert!(board(&store, "art").recent.is_empty());
}

#[test]
fn home_shows_recent_then_pinned_then_dashboards_with_pinned_ones_first_then_notes_in_no_folder() {
    let bench = school();
    let mut store = bench.open();
    store.note_opened("job").expect("saved");
    let tidy = store.home();
    assert_eq!(tile_ids(&tidy.dashboards), ["attic", "school", "work"], "the sidebar's order");
    store.set_folder_pinned("work", true).expect("saved");
    store.set_folder_pinned("maths", true).expect("saved");
    store.place_folder("school", None, Some("attic")).expect("saved").expect("placed");
    let home = store.home();
    assert_eq!(row_ids(&home.recent), ["job"]);
    assert_eq!(row_ids(&home.pinned), ["star", "p"]);
    assert_eq!(tile_ids(&home.dashboards), ["work", "school", "attic"]);
    assert_eq!(home.dashboards.iter().map(|t| t.pinned).collect::<Vec<_>>(), [true, false, false]);
    assert_eq!(row_ids(&home.loose), ["loose"]);
}

#[test]
fn home_sorts_its_notes_by_the_default_view() {
    let bench = school();
    let mut store = bench.open();
    store.create(NoteInput { title: Some("Zebra".to_owned()), ..NoteInput::default() }).expect("saved");
    let titles = |store: &Store| store.home().loose.into_iter().map(|r| r.title).collect::<Vec<_>>();
    for (sort, expected) in [(DashboardSort::Title, ["Loose", "Zebra"]), (DashboardSort::TitleDesc, ["Zebra", "Loose"]), (DashboardSort::Manual, ["Zebra", "Loose"])] {
        store.set_default_view(sorted_by(sort)).expect("saved");
        assert_eq!(titles(&store), expected, "{sort:?}");
        assert_eq!(store.home().view.sort, sort);
    }
}

fn edited_first() -> HomeLook {
    HomeLook { jump_back: JumpBack::Edited, layouts: [(HomeSection::Pinned, Layout::List), (HomeSection::Loose, Layout::Grid)].into() }
}

#[test]
fn how_home_looks_is_saved_and_read_back() {
    let bench = school();
    let mut store = bench.open();
    store.set_folder_pinned("work", true).expect("saved");
    assert_eq!(read(&bench, "dashboards.json").get("home"), None, "a look nobody chose is not written");
    store.set_home_look(edited_first()).expect("saved");
    assert_eq!(read(&bench, "dashboards.json")["home"], json!({ "jumpBack": "edited", "layouts": { "pinned": "list", "loose": "grid" } }));
    store.set_view("school", sorted_by(DashboardSort::Title)).expect("saved");
    let reopened = bench.open();
    assert_eq!(*reopened.home_look(), edited_first(), "changing a folder keeps it");
    assert_eq!(reopened.home(), store.home());
}

#[test]
fn a_bad_home_look_keeps_what_can_be_read() {
    let looks = [
        (json!(7), HomeLook::default()),
        (json!({ "jumpBack": "sideways", "layouts": [1] }), HomeLook::default()),
        (
            json!({ "jumpBack": "edited", "layouts": { "pinned": "list", "recent": "tiles", "attic": "grid", "loose": 3 } }),
            HomeLook { jump_back: JumpBack::Edited, layouts: [(HomeSection::Pinned, Layout::List)].into() },
        ),
    ];
    for (raw, expected) in looks {
        let bench = school();
        write(&bench, "dashboards.json", &json!({ "home": raw, "folders": { "work": { "pinned": true } } }).to_string());
        let store = bench.open();
        assert_eq!(*store.home_look(), expected, "{raw}");
        assert!(store.folder_settings("work").is_some_and(|f| f.pinned), "the rest of the file still counts");
    }
}

#[test]
fn jump_back_lists_the_notes_opened_or_the_notes_edited() {
    let bench = school();
    let mut store = bench.open();
    let edited = ["deep", "star", "loose", "job", "paint", "a", "c", "b", "p"];
    assert_eq!(row_ids(&store.home().recent), edited, "nothing was opened yet");
    store.note_opened("p").expect("saved");
    store.note_opened("job").expect("saved");
    assert_eq!(row_ids(&store.home().recent), ["job", "p"]);
    store.set_home_look(edited_first()).expect("saved");
    assert_eq!(row_ids(&store.home().recent), edited);
    assert_eq!(row_ids(&store.home_in(DashboardView::default(), HomeLook::default()).recent), ["job", "p"], "a look for now needs no save");
    assert_eq!(*store.home_look(), edited_first());
}

#[test]
fn a_locked_note_shows_its_title_only() {
    let bench = Bench::new();
    let lock = json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" });
    write_library(
        &bench,
        json!([{ "id": "f", "name": "F" }]),
        json!([{ "id": "named", "title": "Diary", "body": "secret", "folderId": "f", "lock": lock }, { "id": "bare", "title": "", "body": "secret", "folderId": "f", "lock": lock }]),
    );
    let store = bench.open();
    let board = board(&store, "f");
    let listed = store.rows(&ListOpts::default(), None);
    for item in &board.contents {
        let DashboardItem::Note(row) = item else { panic!("only notes") };
        assert!(row.locked);
        assert!(!row.title.contains("secret"));
        assert!(listed.iter().any(|l| l.outline == *row), "the same row the list shows");
    }
    assert_eq!(board.contents.len(), 2);
}

#[test]
fn a_failed_save_of_dashboards_json_changes_nothing() {
    let bench = school();
    let mut store = bench.open();
    store.set_view("school", sorted_by(DashboardSort::Manual)).expect("saved");
    store.set_order("school", strings(&["c", "b"])).expect("saved");
    let before = (read(&bench, "dashboards.json"), store.home(), board(&store, "school"));
    bench.fail_writes(true);
    assert_eq!(store.set_default_view(sorted_by(DashboardSort::Title)).expect_err("refused").code, "EPERM");
    assert_eq!(store.set_home_look(edited_first()).expect_err("refused").code, "EPERM");
    assert_eq!(store.set_view("school", sorted_by(DashboardSort::Title)).expect_err("refused").code, "EPERM");
    assert_eq!(store.set_order("school", strings(&["b", "c"])).expect_err("refused").code, "EPERM");
    assert_eq!(store.set_folder_pinned("school", true).expect_err("refused").code, "EPERM");
    assert_eq!((read(&bench, "dashboards.json"), store.home(), board(&store, "school")), before);
    bench.fail_writes(false);
    store.set_folder_pinned("work", true).expect("saved");
    assert_eq!(bench.open().home(), store.home(), "none of the refused changes slip in with the next save");
    assert_eq!(board(&bench.open(), "school"), before.2);
}

#[test]
fn a_failed_save_of_recent_json_changes_nothing() {
    let bench = school();
    let mut store = bench.open();
    store.note_opened("a").expect("saved");
    let before = read(&bench, "recent.json");
    bench.fail_writes(true);
    assert_eq!(store.note_opened("b").expect_err("refused").code, "EPERM");
    assert_eq!((row_ids(&store.home().recent), read(&bench, "recent.json")), (vec!["a"], before));
    bench.fail_writes(false);
    store.note_opened("c").expect("saved");
    assert_eq!(row_ids(&bench.open().home().recent), ["c", "a"]);
}

#[test]
fn files_that_could_not_be_read_at_start_are_read_again_before_they_are_written() {
    let bench = school();
    let mut store = bench.open();
    store.set_order("school", strings(&["c", "b"])).expect("saved");
    store.note_opened("a").expect("saved");
    let saved = (read(&bench, "dashboards.json"), read(&bench, "recent.json"));
    let reads = |on: bool| bench.faults.reads.store(on, Ordering::SeqCst);
    reads(true);
    let mut late = bench.open();
    late.save_blocked = None;
    late.library = store.library.clone();
    assert_eq!(late.set_folder_pinned("work", true).expect_err("still unreadable").code, "EPERM");
    assert_eq!(late.note_opened("b").expect_err("still unreadable").code, "EPERM");
    assert_eq!((read(&bench, "dashboards.json"), read(&bench, "recent.json")), saved);
    reads(false);
    late.set_folder_pinned("work", true).expect("saved");
    late.note_opened("b").expect("saved");
    assert_eq!(read(&bench, "dashboards.json")["folders"], json!({ "school": { "order": ["c", "b"] }, "work": { "pinned": true } }));
    assert_eq!(row_ids(&late.home().recent), ["b", "a"]);
}

#[test]
fn a_library_that_could_not_be_read_never_empties_the_dashboard_files() {
    let bench = school();
    let mut store = bench.open();
    store.set_folder_pinned("work", true).expect("saved");
    store.note_opened("a").expect("saved");
    let before = (read(&bench, "dashboards.json"), read(&bench, "recent.json"));
    write(&bench, "notes.json", "{ damaged");
    bench.refuse_moves_to(Some(".corrupt-"));
    let mut paused = bench.open();
    assert!(paused.library.folders.is_empty() && paused.save_blocked.is_some());
    assert_eq!(paused.set_default_view(sorted_by(DashboardSort::Title)).expect_err("paused").code, "ESAVEBLOCKED");
    store.save_blocked = paused.save_blocked;
    assert_eq!(store.note_opened("b").expect_err("paused").code, "ESAVEBLOCKED");
    assert_eq!((read(&bench, "dashboards.json"), read(&bench, "recent.json")), before);
    assert_eq!(row_ids(&store.home().recent), ["a"]);
}

#[test]
fn dashboard_settings_never_reach_notes_json() {
    let bench = school();
    let mut store = bench.open();
    store.save().expect("saved");
    let before = fs::read_to_string(&store.file).expect("notes.json");
    store.set_view("school", sorted_by(DashboardSort::Manual)).expect("saved");
    store.set_folder_pinned("school", true).expect("saved");
    store.note_opened("a").expect("saved");
    assert_eq!(fs::read_to_string(&store.file).expect("notes.json"), before);
    assert_eq!(store.journal_records(), 0);
}

type RandomNote = (usize, bool, bool, i64);
type RandomLibrary = (Vec<usize>, Vec<RandomNote>, Vec<usize>, usize, Vec<usize>);

fn random_library() -> impl Strategy<Value = RandomLibrary> {
    (
        prop::collection::vec(0..8usize, 1..8),
        prop::collection::vec((0..9usize, any::<bool>(), prop::bool::weighted(0.2), 0..5i64), 0..30),
        prop::collection::vec(0..40usize, 0..20),
        0..SORTS.len(),
        prop::collection::vec(0..40usize, 0..8),
    )
}

fn walk(store: &Store, id: &str, found: &mut Vec<String>) {
    let board = board(store, id);
    found.extend(board.pinned.iter().map(|r| r.id.clone()));
    for item in &board.contents {
        match item {
            DashboardItem::Folder(tile) => walk(store, &tile.folder.id, found),
            DashboardItem::Note(row) => found.push(row.id.clone()),
        }
    }
}

proptest! {
    #![proptest_config(Config { cases: 200, rng_seed: RngSeed::Fixed(0x2026_1228), failure_persistence: None, ..Config::default() })]

    #[test]
    fn a_dashboard_lists_every_note_under_its_folder_exactly_once((parents, notes, order, sort, opened) in random_library()) {
        let bench = Bench::new();
        let folders: Vec<Value> = parents.iter().enumerate().map(|(i, p)| json!({ "id": format!("f{i}"), "name": format!("F{i}"), "parentId": (*p < i).then(|| format!("f{p}")) })).collect();
        let rows: Vec<Value> = notes
            .iter()
            .enumerate()
            .map(|(i, (folder, pinned, trashed, at))| json!({ "id": format!("n{i}"), "folderId": format!("f{folder}"), "pinned": pinned, "trashedAt": trashed.then_some(1), "createdAt": 1, "updatedAt": at }))
            .collect();
        write_library(&bench, json!(folders), json!(rows));
        let mut store = bench.open();
        store.set_default_view(sorted_by(SORTS[sort])).expect("saved");
        let ids = order.iter().map(|n| if *n < 8 { format!("f{n}") } else { format!("n{}", n - 8) }).collect();
        store.set_order("f0", ids).expect("saved");
        for n in opened {
            store.note_opened(&format!("n{n}")).expect("saved");
        }
        for f in 0..parents.len() {
            let id = format!("f{f}");
            let mut found = Vec::new();
            walk(&store, &id, &mut found);
            found.sort_unstable();
            let mut under: Vec<String> = store.list(&ListOpts { folder_id: Some(Some(id.clone())), recursive: true, ..ListOpts::default() }, None).iter().map(|n| n.id.clone()).collect();
            under.sort_unstable();
            prop_assert_eq!(&found, &under);
            let recent = board(&store, &id).recent;
            let shown: HashSet<&str> = recent.iter().map(|r| r.id.as_str()).collect();
            prop_assert_eq!(shown.len(), recent.len());
            prop_assert!(recent.iter().all(|r| under.contains(&r.id)));
        }
    }
}

use std::fs;

use notes_app::library::{LIBRARY_FILE, open_read_only, sample_library, write_sample_library};
use notes_core::store::Store;
use serde_json::Value;

const NOW: i64 = 1_797_724_800_000;
const DAY: i64 = 24 * 60 * 60 * 1000;

#[test]
fn the_sample_library_loads_with_four_folders_twelve_notes_one_pin_and_a_book() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write_sample_library(dir.path(), NOW).expect("written");
    let store = Store::new(dir.path()).load();
    assert_eq!(store.load_error, None);
    assert_eq!(store.library.folders.len(), 4);
    assert_eq!(store.library.notes.len(), 12);
    let pinned: Vec<&str> = store.library.notes.iter().filter(|n| n.pinned).map(|n| n.id.as_str()).collect();
    assert_eq!(pinned, ["n-plan"]);
    let book = store.get_folder("f-book").expect("the book folder");
    assert!(book.book);
    assert_eq!(book.page_order, ["b1", "b2", "b3"]);
    assert_eq!(store.get_folder("f-proj").and_then(|f| f.parent_id.as_deref()), Some("f-work"));
}

#[test]
fn the_sample_library_opens_read_only_with_the_same_notes() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write_sample_library(dir.path(), NOW).expect("written");
    let opened = open_read_only(dir.path());
    assert_eq!(opened.store.library.notes.len(), 12);
    assert_eq!(opened.store.library.folders.len(), 4);
}

#[test]
fn sample_times_step_back_like_the_notes_app_seed() {
    let library = sample_library(NOW);
    let notes = library["notes"].as_array().expect("notes");
    let first = &notes[0];
    assert_eq!(first["createdAt"], Value::from(NOW - 40 * DAY));
    assert_eq!(first["updatedAt"], Value::from(NOW));
    let second = &notes[1];
    assert_eq!(second["createdAt"], Value::from(NOW - 39 * DAY));
    assert_eq!(second["updatedAt"], Value::from(NOW - 13_320_000));
    let fourth = &notes[3];
    assert_eq!(fourth["updatedAt"].as_f64(), Some(NOW as f64 - 3.0 * 3.7 * 60.0 * 60.0 * 1000.0));
    assert_eq!(library["folders"][0]["createdAt"], Value::from(NOW - 30 * DAY));
    assert_eq!(library["schemaVersion"], Value::from(1));
}

#[test]
fn writing_the_sample_library_into_a_missing_folder_creates_it() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let nested = dir.path().join("a").join("b");
    write_sample_library(&nested, NOW).expect("written");
    let text = fs::read_to_string(nested.join(LIBRARY_FILE)).expect("the library file");
    assert_eq!(serde_json::from_str::<Value>(&text).expect("json"), sample_library(NOW));
}

#[test]
fn writing_the_sample_library_where_a_file_blocks_the_folder_fails() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let blocked = dir.path().join("taken");
    fs::write(&blocked, "a file, not a folder").expect("a file");
    assert!(write_sample_library(&blocked, NOW).is_err());
}

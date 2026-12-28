use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use notes_core::store::{NoteInput, NotePatch, Store};
use serde_json::json;

#[path = "support/library.rs"]
mod library;
use library::Bench;

fn note(title: &str) -> NoteInput {
    NoteInput { title: Some(title.to_owned()), ..NoteInput::default() }
}

fn counted(store: &mut Store) -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    store.on_content_changed(Arc::new(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
    }));
    count
}

fn body(text: &str) -> NotePatch {
    NotePatch { body: Some(text.to_owned()), ..NotePatch::default() }
}

#[test]
fn an_edit_a_new_note_a_trashed_note_and_a_folder_rename_each_count_once() {
    let bench = Bench::new();
    let mut store = bench.open();
    let count = counted(&mut store);
    let plan = store.create(note("Plan")).expect("a new note");
    assert_eq!(count.load(Ordering::SeqCst), 1, "a new note");
    store.update(&plan.id, body("pack the tent")).expect("an edit");
    assert_eq!(count.load(Ordering::SeqCst), 2, "an edit");
    store.trash(&plan.id).expect("trashed");
    assert_eq!(count.load(Ordering::SeqCst), 3, "a trashed note");
    let folder = store.create_folder("Trips", None).expect("a folder");
    assert_eq!(count.load(Ordering::SeqCst), 4, "a new folder");
    store.rename_folder(&folder.id, "Travel").expect("renamed");
    assert_eq!(count.load(Ordering::SeqCst), 5, "a folder rename");
}

#[test]
fn a_settings_change_and_a_pane_width_do_not_count() {
    let bench = Bench::new();
    let mut store = bench.open();
    let count = counted(&mut store);
    store.set_settings(&json!({ "theme": "dark" })).expect("a setting");
    store.set_settings(&json!({ "sidebarWidth": 300 })).expect("a pane width");
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[test]
fn an_edit_that_changes_nothing_does_not_count() {
    let bench = Bench::new();
    let mut store = bench.open();
    let plan = store.create(note("Plan")).expect("a new note");
    store.update(&plan.id, body("same")).expect("an edit");
    let count = counted(&mut store);
    store.update(&plan.id, body("same")).expect("the same text again");
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[test]
fn a_write_that_is_rolled_back_does_not_count() {
    let bench = Bench::new();
    let mut store = bench.open();
    let plan = store.create(note("Plan")).expect("a new note");
    let count = counted(&mut store);
    bench.fail_writes(true);
    store.update(&plan.id, body("lost")).expect_err("the save fails");
    store.create(note("Also lost")).expect_err("the save fails");
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert!(store.get(&plan.id).is_some_and(|n| n.body.is_empty()), "the edit was rolled back");
    bench.fail_writes(false);
    store.update(&plan.id, body("kept")).expect("an edit");
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[test]
fn the_signal_carries_the_store_clock_at_the_change() {
    let bench = Bench::new();
    let mut store = bench.open();
    let times = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&times);
    store.on_content_changed(Arc::new(move |now| seen.lock().expect("times").push(now)));
    let start = store.now();
    store.create(note("One")).expect("a new note");
    bench.clock.tick(60_000);
    store.create(note("Two")).expect("a new note");
    assert_eq!(*times.lock().expect("times"), vec![start, start + 60_000]);
}

fn edit_outside(store: &Store, edit: impl FnOnce(&mut serde_json::Value)) {
    let mut doc: serde_json::Value = serde_json::from_str(&fs::read_to_string(&store.file).expect("notes.json")).expect("json");
    edit(&mut doc);
    let writing = store.file.with_extension("writing");
    fs::write(&writing, doc.to_string()).expect("written by another copy");
    fs::rename(&writing, &store.file).expect("renamed into place");
}

#[test]
fn notes_changed_by_another_copy_of_the_app_count_but_its_settings_alone_do_not() {
    let bench = Bench::new();
    let mut store = bench.open();
    let plan = store.create(note("Plan")).expect("a new note");
    store.flush().expect("saved to notes.json");
    let count = counted(&mut store);
    edit_outside(&store, |doc| doc["settings"]["theme"] = json!("dark"));
    store.sync_with_disk(false).expect("merged");
    assert_eq!(count.load(Ordering::SeqCst), 0, "a settings change made elsewhere");
    edit_outside(&store, |doc| doc["notes"][0]["body"] = json!("from the other copy"));
    store.sync_with_disk(false).expect("merged");
    assert_eq!(count.load(Ordering::SeqCst), 1, "a note changed elsewhere");
    assert_eq!(store.get(&plan.id).map(|n| n.body.clone()).as_deref(), Some("from the other copy"));
}

#[test]
fn a_write_refused_while_saving_is_paused_does_not_count() {
    let bench = Bench::new();
    fs::write(bench.dir.path().join("notes.json"), json!({ "schemaVersion": 2, "notes": [{ "id": "n", "title": "kept" }], "folders": [], "settings": {} }).to_string())
        .expect("notes.json");
    fs::write(bench.dir.path().join("notes.journal"), "{\"journalId\":\"j\"}\n{\"change\":[{\"drop\":\"n\"}]}").expect("a journal from another copy");
    bench.refuse_moves_to(Some(".stale-"));
    let mut store = bench.open();
    let count = counted(&mut store);
    assert_eq!(store.create(note("New")).expect_err("saving is paused").code, "ESAVEBLOCKED");
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

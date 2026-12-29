use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use notes_core::store::{NoteInput, NotePatch, ScanOpts, Store};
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

type Heard = Arc<Mutex<Vec<(Vec<String>, i64)>>>;

fn vaults_heard(store: &mut Store) -> Heard {
    let heard = Heard::default();
    let seen = Arc::clone(&heard);
    store.on_vaults_changed(Arc::new(move |ids, now| seen.lock().expect("heard").push((ids.to_vec(), now))));
    heard
}

fn taken(heard: &Heard) -> Vec<Vec<String>> {
    std::mem::take(&mut *heard.lock().expect("heard")).into_iter().map(|(ids, _)| ids).collect()
}

fn vault_with(store: &mut Store, bench: &Bench, name: &str) -> (std::path::PathBuf, String, String) {
    let dir = bench.dir.path().join(name);
    fs::create_dir_all(dir.join("Sub")).expect("mkdir");
    fs::write(dir.join("Plan.md"), "plan\n").expect("write");
    fs::write(dir.join("Sub").join("Deep.md"), "deep\n").expect("write");
    let id = store.add_vault(&json!({ "path": dir.to_string_lossy() })).expect("a vault").id;
    store.scan_vault(&id, &ScanOpts::default()).expect("scan");
    let root = store.vault_root_folder(&id).expect("a root folder").id.clone();
    (dir, id, root)
}

fn id_at(store: &Store, file: &std::path::Path) -> String {
    store.find_by_path(&file.to_string_lossy()).expect("the note").id.clone()
}

#[test]
fn a_change_the_app_makes_names_the_vaults_whose_notes_it_touched() {
    let bench = Bench::new();
    let mut store = bench.open();
    let (work, work_id, work_root) = vault_with(&mut store, &bench, "Work");
    let (garden, garden_id, _) = vault_with(&mut store, &bench, "Garden");
    let heard = vaults_heard(&mut store);
    store.create(note("Not in a vault")).expect("a new note");
    assert!(taken(&heard).is_empty(), "a note kept in the library file is in no vault");
    let new = store.create(NoteInput { title: Some("New".to_owned()), folder_id: Some(work_root), ..NoteInput::default() }).expect("a note in the vault");
    assert_eq!(taken(&heard), [[work_id.clone()]], "a new note");
    store.update(&new.id, body("pack the tent")).expect("an edit");
    assert_eq!(taken(&heard), [[work_id.clone()]], "an edit");
    store.update(&new.id, body("pack the tent")).expect("the same text again");
    assert!(taken(&heard).is_empty(), "an edit that changes nothing");
    store.set_settings(&json!({ "theme": "dark" })).expect("a setting");
    assert!(taken(&heard).is_empty(), "a setting");
    let sub = store.get(&id_at(&store, &work.join("Sub").join("Deep.md"))).and_then(|n| n.folder_id.clone()).expect("the subfolder");
    store.rename_folder(&sub, "Renamed").expect("renamed");
    assert_eq!(taken(&heard), [[work_id.clone()]], "a renamed folder");
    store.trash(&new.id).expect("trashed");
    assert_eq!(taken(&heard), [[work_id.clone()]], "a trashed note");
    let plan = id_at(&store, &work.join("Plan.md"));
    store.trash(&plan).expect("trashed");
    taken(&heard);
    store.destroy(&plan).expect("deleted for good");
    assert_eq!(taken(&heard), [[work_id]], "a note deleted for good");
    let other = id_at(&store, &garden.join("Plan.md"));
    store.update(&other, body("sow in spring")).expect("an edit");
    assert_eq!(taken(&heard), [[garden_id]], "an edit in the other vault names only that one");
}

#[test]
fn what_is_read_from_a_vault_folder_is_no_change_the_app_made_there() {
    let bench = Bench::new();
    let mut store = bench.open();
    let (dir, id, _) = vault_with(&mut store, &bench, "Work");
    let heard = vaults_heard(&mut store);
    let content = counted(&mut store);
    fs::write(dir.join("Arrived.md"), "from another computer\n").expect("write");
    fs::write(dir.join("Plan.md"), "plan, edited elsewhere\n").expect("write");
    let scan = store.scan_vault(&id, &ScanOpts::default()).expect("scan").expect("a scan");
    assert_eq!((scan.added, scan.updated), (1, 1));
    fs::write(dir.join("Plan.md"), "edited once more elsewhere\n").expect("write");
    let plan = id_at(&store, &dir.join("Plan.md"));
    assert_eq!(store.refresh_file_note(&plan).expect("read again"), (true, false));
    assert!(taken(&heard).is_empty());
    assert_eq!(content.load(Ordering::SeqCst), 2, "the version timer still hears of both");
    store.update(&plan, body("mine")).expect("an edit");
    assert_eq!(taken(&heard), [[id]], "the signal is back after a read");
}

#[test]
fn a_vault_change_that_is_rolled_back_is_not_named_and_one_that_lands_carries_its_time() {
    let bench = Bench::new();
    let mut store = bench.open();
    let (dir, id, _) = vault_with(&mut store, &bench, "Work");
    let plan = id_at(&store, &dir.join("Plan.md"));
    let heard = vaults_heard(&mut store);
    bench.fail_writes(true);
    bench.faults.appends.store(true, Ordering::SeqCst);
    store.update(&plan, body("lost")).expect_err("the save fails");
    assert!(taken(&heard).is_empty());
    bench.fail_writes(false);
    bench.faults.appends.store(false, Ordering::SeqCst);
    bench.clock.tick(60_000);
    let now = store.now();
    store.update(&plan, body("kept")).expect("an edit");
    assert_eq!(*heard.lock().expect("heard"), [(vec![id], now)]);
}

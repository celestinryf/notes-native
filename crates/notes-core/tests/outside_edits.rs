use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use notes_core::store::{LinkOpts, NoteInput, NotePatch, OutsideEdit, Store};
use serde_json::{Value, json};

#[path = "support/library.rs"]
mod library;
use library::Bench;

fn note(title: &str, body: &str) -> NoteInput {
    NoteInput { title: Some(title.to_owned()), body: Some(body.to_owned()), ..NoteInput::default() }
}

fn two_notes(bench: &Bench) -> (Store, String, String) {
    let mut store = bench.open();
    let a = store.create(note("A", "a")).expect("a").id.clone();
    let b = store.create(note("B", "b")).expect("b").id.clone();
    store.save().expect("full save");
    (store, a, b)
}

fn read_doc(store: &Store) -> Value {
    serde_json::from_str(&fs::read_to_string(&store.file).expect("notes.json")).expect("json")
}

fn write_doc(store: &Store, doc: &Value) {
    let tmp = PathBuf::from(format!("{}.writing", store.file.display()));
    fs::write(&tmp, serde_json::to_string_pretty(doc).expect("json")).expect("write");
    fs::rename(&tmp, &store.file).expect("rename");
}

fn edit_outside(store: &Store, edit: impl FnOnce(&mut Value)) -> Value {
    let mut doc = read_doc(store);
    edit(&mut doc);
    write_doc(store, &doc);
    doc
}

fn row<'a>(doc: &'a mut Value, id: &str) -> &'a mut Value {
    doc["notes"].as_array_mut().expect("notes").iter_mut().find(|n| n["id"] == json!(id)).expect("row")
}

fn kept_aside(store: &Store) -> Vec<String> {
    let mut names: Vec<String> =
        fs::read_dir(&store.dir).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("notes.json.outside-")).collect();
    names.sort();
    names
}

fn sync(store: &mut Store) -> Vec<OutsideEdit> {
    store.sync_with_disk(false).expect("sync")
}

fn merged(edits: &[OutsideEdit]) -> (&[String], &[String], &[String], &[String], bool) {
    match edits {
        [OutsideEdit::Merged { notes, dropped, refresh, settings, folders, .. }] => (notes, dropped, refresh, settings, *folders),
        other => panic!("expected one merge, got {other:?}"),
    }
}

fn set_aside_file(edits: &[OutsideEdit]) -> PathBuf {
    match edits {
        [OutsideEdit::SetAside { file }] => file.clone(),
        other => panic!("expected one copy kept aside, got {other:?}"),
    }
}

fn pinned(store: &Store, id: &str) -> bool {
    store.get(id).expect("note").pinned
}

#[test]
fn an_outside_edit_is_taken_in_and_survives_the_next_save_and_a_restart() {
    let bench = Bench::new();
    let (mut store, a, b) = two_notes(&bench);
    edit_outside(&store, |doc| row(doc, &a)["pinned"] = json!(true));
    let edits = sync(&mut store);
    assert_eq!(merged(&edits).0, std::slice::from_ref(&a));
    assert!(pinned(&store, &a));
    store.update(&b, NotePatch { body: Some("b2".to_owned()), ..NotePatch::default() }).expect("edit");
    store.save().expect("save");
    let again = bench.open();
    assert!(pinned(&again, &a));
    assert_eq!(again.get(&b).expect("b").body, "b2");
    assert!(kept_aside(&store).is_empty());
}

#[test]
fn an_outside_write_in_place_with_the_same_size_is_still_seen_by_its_time() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    let mut doc = read_doc(&store);
    row(&mut doc, &a)["title"] = json!("Z");
    fs::write(&store.file, serde_json::to_string_pretty(&doc).expect("json")).expect("in place");
    fs::File::options().write(true).open(&store.file).and_then(|f| f.set_modified(SystemTime::now() + Duration::from_secs(5))).expect("touch");
    assert_eq!(merged(&sync(&mut store)).0, std::slice::from_ref(&a));
    assert_eq!(store.get(&a).expect("a").title, "Z");
}

#[test]
fn nothing_changed_on_disk_returns_nothing_and_writes_nothing_and_notes_own_append_is_not_an_outside_edit() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    let before = fs::read_to_string(&store.file).expect("base");
    assert_eq!(sync(&mut store), []);
    store.update(&a, NotePatch { body: Some("appended".to_owned()), ..NotePatch::default() }).expect("edit");
    assert_eq!(store.journal_records(), 1);
    assert_eq!(sync(&mut store), []);
    assert_eq!(fs::read_to_string(&store.file).expect("base"), before);
}

#[test]
fn a_row_notes_changed_since_its_last_full_save_keeps_notes_version_and_the_other_rows_are_taken() {
    let bench = Bench::new();
    let (mut store, a, b) = two_notes(&bench);
    store.update(&a, NotePatch { body: Some("mine".to_owned()), ..NotePatch::default() }).expect("edit");
    edit_outside(&store, |doc| {
        row(doc, &a)["body"] = json!("theirs");
        row(doc, &a)["pinned"] = json!(true);
        row(doc, &b)["pinned"] = json!(true);
    });
    assert_eq!(merged(&sync(&mut store)).0, std::slice::from_ref(&b));
    assert_eq!(store.get(&a).expect("a").body, "mine");
    assert!(!pinned(&store, &a));
    let again = bench.open();
    assert_eq!(again.get(&a).expect("a").body, "mine");
    assert!(pinned(&again, &b));
}

#[test]
fn notes_journal_append_after_an_outside_edit_is_kept_when_the_edit_is_merged_later() {
    let bench = Bench::new();
    let (mut store, a, b) = two_notes(&bench);
    edit_outside(&store, |doc| row(doc, &a)["pinned"] = json!(true));
    store.update(&b, NotePatch { body: Some("typed meanwhile".to_owned()), ..NotePatch::default() }).expect("edit");
    assert_eq!(store.journal_records(), 1, "the append does not overwrite notes.json");
    sync(&mut store);
    let again = bench.open();
    assert!(pinned(&again, &a));
    assert_eq!(again.get(&b).expect("b").body, "typed meanwhile");
}

#[test]
fn a_full_save_that_finds_an_unmerged_outside_edit_keeps_a_copy_and_announces_it_at_the_next_sync() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    edit_outside(&store, |doc| row(doc, &a)["pinned"] = json!(true));
    let theirs = fs::read_to_string(&store.file).expect("theirs");
    store.save().expect("save");
    let kept = kept_aside(&store);
    assert_eq!(kept.len(), 1);
    assert_eq!(fs::read_to_string(store.dir.join(&kept[0])).expect("copy"), theirs);
    assert_eq!(set_aside_file(&sync(&mut store)), store.dir.join(&kept[0]));
    assert_eq!(sync(&mut store), [], "announced once");
}

#[test]
fn when_the_write_after_taking_an_edit_in_fails_retries_wait_a_moment_copy_once_and_announce_once_it_works() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    edit_outside(&store, |doc| {
        doc.as_object_mut().expect("doc").remove("journalId");
    });
    bench.fail_writes(true);
    assert!(store.sync_with_disk(false).is_err());
    assert_eq!(sync(&mut store), [], "no second try at once");
    bench.clock.tick(2000);
    assert!(store.sync_with_disk(false).is_err(), "a later try writes again");
    assert_eq!(kept_aside(&store).len(), 1, "copied aside once");
    bench.fail_writes(false);
    bench.clock.tick(2000);
    set_aside_file(&sync(&mut store));
    assert_eq!(sync(&mut store), []);
    edit_outside(&store, |doc| row(doc, &a)["pinned"] = json!(true));
    bench.fail_writes(true);
    assert!(store.sync_with_disk(false).is_err());
    bench.fail_writes(false);
    assert!(pinned(&store, &a), "taken in memory");
    store.update(&a, NotePatch { body: Some("typed while the disk was failing".to_owned()), ..NotePatch::default() }).expect("edit");
    store.save().expect("save");
    assert_eq!(kept_aside(&store).len(), 1, "a full save does not copy aside an edit already taken in");
    assert_eq!(merged(&sync(&mut store)).0, std::slice::from_ref(&a));
    let again = bench.open();
    assert!(pinned(&again, &a));
    assert_eq!(again.get(&a).expect("a").body, "typed while the disk was failing");
}

#[test]
fn a_notes_json_that_stays_unreadable_is_left_alone_until_the_caller_asks_to_keep_it_aside() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    let partial = "{\"schemaVersion\": 2, \"notes\": [";
    fs::write(&store.file, partial).expect("half written");
    for _ in 0..3 {
        assert_eq!(sync(&mut store), [OutsideEdit::Unreadable]);
    }
    assert_eq!(fs::read_to_string(&store.file).expect("left"), partial);
    let file = set_aside_file(&store.sync_with_disk(true).expect("sync"));
    assert_eq!(fs::read_to_string(file).expect("copy"), partial);
    assert_eq!(bench.open().get(&a).expect("a").title, "A");
}

fn backups(store: &Store) -> Vec<Value> {
    fs::read_dir(&store.backup_dir)
        .map(|d| d.map(|e| serde_json::from_str(&fs::read_to_string(e.expect("entry").path()).expect("backup")).expect("json")).collect())
        .unwrap_or_default()
}

#[test]
fn a_merge_that_removes_notes_first_backs_up_the_library_as_notes_held_it() {
    let bench = Bench::new();
    let (mut store, a, b) = two_notes(&bench);
    store.update(&a, NotePatch { body: Some("latest".to_owned()), ..NotePatch::default() }).expect("edit");
    edit_outside(&store, |doc| doc["notes"] = json!([]));
    assert_eq!(merged(&sync(&mut store)).1, std::slice::from_ref(&b));
    assert_eq!(store.library.notes.iter().map(|n| n.id.clone()).collect::<Vec<_>>(), std::slice::from_ref(&a), "the note Notes changed stays");
    let held = backups(&store).into_iter().find(|d| d["notes"].as_array().is_some_and(|ns| ns.iter().any(|n| n["id"] == json!(a) && n["body"] == json!("latest"))));
    assert!(held.expect("a backup of the library just before the merge")["notes"].as_array().expect("notes").iter().any(|n| n["id"] == json!(b)));
}

#[test]
fn a_merge_that_removes_nothing_writes_no_backup() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    let before = backups(&store).len();
    for i in 0..3 {
        bench.clock.tick(60_000);
        edit_outside(&store, |doc| row(doc, &a)["pinned"] = json!(i % 2 == 0));
        merged(&sync(&mut store));
    }
    assert_eq!(backups(&store).len(), before);
}

#[test]
fn a_backups_folder_that_cannot_be_made_does_not_stop_a_merge() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    fs::remove_dir_all(&store.backup_dir).ok();
    fs::write(&store.backup_dir, "not a folder").expect("blocker");
    edit_outside(&store, |doc| doc["notes"].as_array_mut().expect("notes").retain(|n| n["id"] != json!(a)));
    assert_eq!(merged(&sync(&mut store)).1, std::slice::from_ref(&a));
    assert!(bench.open().get(&a).is_none());
}

#[test]
fn an_outside_edit_is_merged_even_when_the_journal_was_missing_at_the_last_start() {
    let bench = Bench::new();
    let (store, a, _) = two_notes(&bench);
    fs::remove_file(&store.journal_file).expect("remove journal");
    let mut restarted = bench.open();
    edit_outside(&restarted, |doc| row(doc, &a)["pinned"] = json!(true));
    merged(&sync(&mut restarted));
    assert!(pinned(&restarted, &a));
}

#[test]
fn copies_kept_aside_by_syncs_are_pruned_to_the_newest_three() {
    let bench = Bench::new();
    let (mut store, _, _) = two_notes(&bench);
    let mut made = Vec::new();
    for _ in 0..5 {
        bench.clock.tick(1000);
        edit_outside(&store, |doc| {
            doc.as_object_mut().expect("doc").remove("journalId");
        });
        made.push(set_aside_file(&sync(&mut store)).file_name().expect("name").to_string_lossy().into_owned());
    }
    made.sort();
    assert_eq!(kept_aside(&store), made[2..]);
    bench.clock.tick(31 * 24 * 60 * 60 * 1000);
    store.save().expect("save");
    assert!(kept_aside(&store).is_empty());
}

#[test]
fn flush_takes_in_an_outside_edit_before_it_saves() {
    let bench = Bench::new();
    let (mut store, a, b) = two_notes(&bench);
    store.update(&b, NotePatch { body: Some("unsaved".to_owned()), ..NotePatch::default() }).expect("edit");
    edit_outside(&store, |doc| row(doc, &a)["pinned"] = json!(true));
    merged(&store.flush().expect("flush"));
    assert_eq!(store.journal_records(), 0);
    assert!(kept_aside(&store).is_empty());
    let again = bench.open();
    assert!(pinned(&again, &a));
    assert_eq!(again.get(&b).expect("b").body, "unsaved");
}

#[test]
fn a_row_the_outside_edit_removes_is_dropped_and_a_row_it_adds_is_taken_first() {
    let bench = Bench::new();
    let (mut store, a, b) = two_notes(&bench);
    edit_outside(&store, |doc| {
        let mut added = row(doc, &b).clone();
        added["id"] = json!("from-outside");
        added["title"] = json!("Added");
        added["body"] = json!("hello");
        let notes = doc["notes"].as_array_mut().expect("notes");
        notes.retain(|n| n["id"] != json!(a));
        notes.push(added);
    });
    let edits = sync(&mut store);
    let (notes, dropped, refresh, _, _) = merged(&edits);
    assert_eq!((notes, dropped, refresh), (&["from-outside".to_owned()][..], &[a.clone()][..], &[][..]));
    assert!(store.get(&a).is_none());
    assert_eq!(store.library.notes[0].id, "from-outside");
    let again = bench.open();
    assert!(again.get(&a).is_none());
    assert_eq!(again.get("from-outside").expect("added").title, "Added");
}

#[test]
fn a_row_notes_removed_since_its_last_full_save_stays_removed() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    store.trash(&a).expect("trash");
    store.empty_trash().expect("empty");
    let mut restarted = bench.open();
    let mut old = read_doc(&restarted);
    old["notes"].as_array_mut().expect("notes").push(json!({ "id": "only-outside", "title": "x" }));
    write_doc(&restarted, &old);
    merged(&sync(&mut restarted));
    assert!(restarted.get(&a).is_none());
}

#[test]
fn settings_merge_key_by_key_an_outside_key_is_taken_and_a_key_notes_changed_keeps_notes_value() {
    let bench = Bench::new();
    let (mut store, _, _) = two_notes(&bench);
    store.set_settings(&json!({ "sidebarWidth": 300 })).expect("settings");
    edit_outside(&store, |doc| {
        doc["settings"]["fontSize"] = json!(18);
        doc["settings"]["sidebarWidth"] = json!(250);
    });
    let edits = sync(&mut store);
    assert_eq!(merged(&edits).3, ["fontSize".to_owned()]);
    let OutsideEdit::Merged { settings_before, .. } = &edits[0] else { unreachable!() };
    assert_eq!(settings_before.font_size, 16);
    assert_eq!(store.settings().font_size, 18);
    assert_eq!(store.settings().sidebar_width, 300);
    let again = bench.open();
    assert_eq!((again.settings().font_size, again.settings().sidebar_width), (18, 300));
}

#[test]
fn an_outside_setting_is_cleaned_like_any_other_and_an_unknown_key_is_not_taken() {
    let bench = Bench::new();
    let (mut store, _, _) = two_notes(&bench);
    edit_outside(&store, |doc| {
        doc["settings"]["fontSize"] = json!(999);
        doc["settings"]["someoneElses"] = json!(true);
    });
    assert_eq!(merged(&sync(&mut store)).3, ["fontSize".to_owned()]);
    assert!(store.settings().font_size < 999);
}

#[test]
fn an_outside_file_without_notes_folders_or_settings_leaves_those_alone() {
    let bench = Bench::new();
    let (mut store, _, _) = two_notes(&bench);
    store.create_folder("Kept", None).expect("folder");
    store.save().expect("save");
    let settings = store.settings().clone();
    edit_outside(&store, |doc| {
        let fields = doc.as_object_mut().expect("doc");
        for key in ["notes", "folders", "settings"] {
            fields.remove(key);
        }
    });
    let edits = sync(&mut store);
    let (notes, dropped, _, changed, folders) = merged(&edits);
    assert!(notes.is_empty() && dropped.is_empty() && changed.is_empty() && !folders);
    assert_eq!((store.library.notes.len(), store.library.folders.len()), (2, 1));
    assert_eq!(store.settings(), &settings);
}

#[test]
fn an_outside_edit_made_from_an_older_copy_is_kept_aside_and_notes_newer_state_is_written() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    let mut old = read_doc(&store);
    store.update(&a, NotePatch { body: Some("newer".to_owned()), ..NotePatch::default() }).expect("edit");
    store.save().expect("save");
    row(&mut old, &a)["pinned"] = json!(true);
    write_doc(&store, &old);
    let file = set_aside_file(&sync(&mut store));
    assert_eq!(serde_json::from_str::<Value>(&fs::read_to_string(file).expect("copy")).expect("json")["journalId"], old["journalId"]);
    assert!(!pinned(&store, &a));
    let again = bench.open();
    assert_eq!(again.get(&a).expect("a").body, "newer");
    assert!(!pinned(&again, &a));
}

#[test]
fn an_outside_edit_that_cannot_be_kept_aside_fails_the_sync_and_changes_nothing() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    let doc = edit_outside(&store, |doc| {
        doc.as_object_mut().expect("doc").remove("journalId");
        row(doc, &a)["pinned"] = json!(true);
    });
    bench.refuse_moves_to(Some(".outside-"));
    assert_eq!(store.sync_with_disk(false).expect_err("no copy, no write").code, "EPERM");
    assert!(!pinned(&store, &a));
    assert_eq!(read_doc(&store), doc, "the outside file is not written over");
}

#[test]
fn an_outside_edit_whose_copy_name_cannot_be_checked_fails_the_sync_and_is_kept_aside_by_the_next_one() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    let doc = edit_outside(&store, |doc| {
        doc.as_object_mut().expect("doc").remove("journalId");
        row(doc, &a)["pinned"] = json!(true);
    });
    *bench.faults.refused_checks.lock().expect("faults") = Some(".outside-");
    assert_eq!(store.sync_with_disk(false).expect_err("no name, no write").code, "EPERM");
    assert!(!pinned(&store, &a));
    assert_eq!(read_doc(&store), doc, "the outside file is not written over");
    *bench.faults.refused_checks.lock().expect("faults") = None;
    let kept: Value = serde_json::from_str(&fs::read_to_string(set_aside_file(&sync(&mut store))).expect("the copy")).expect("json");
    assert_eq!(kept, doc);
}

#[test]
fn a_second_outside_edit_while_writes_keep_failing_is_merged_against_the_first_not_the_old_base() {
    let bench = Bench::new();
    let (mut store, _, _) = two_notes(&bench);
    let f = store.create_folder("Work", None).expect("f").id;
    store.save().expect("save");
    bench.fail_writes(true);
    edit_outside(&store, |doc| {
        doc["settings"]["fontSize"] = json!(18);
        doc["folders"][0]["name"] = json!("First");
    });
    assert!(store.sync_with_disk(false).is_err());
    edit_outside(&store, |doc| {
        doc["settings"]["fontSize"] = json!(20);
        doc["folders"][0]["name"] = json!("Second");
    });
    assert!(store.sync_with_disk(false).is_err());
    bench.fail_writes(false);
    bench.clock.tick(2000);
    sync(&mut store);
    assert_eq!(store.settings().font_size, 20);
    assert_eq!(store.get_folder(&f).expect("f").name, "Second");
    let again = bench.open();
    assert_eq!((again.settings().font_size, again.get_folder(&f).expect("f").name.as_str()), (20, "Second"));
}

#[test]
fn a_notes_json_that_cannot_be_read_for_a_moment_is_read_again_at_the_next_sync() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    edit_outside(&store, |doc| row(doc, &a)["pinned"] = json!(true));
    bench.faults.reads.store(true, Ordering::SeqCst);
    assert_eq!(sync(&mut store), [OutsideEdit::Unreadable]);
    bench.faults.reads.store(false, Ordering::SeqCst);
    assert_eq!(merged(&sync(&mut store)).0, std::slice::from_ref(&a), "the same file, once free, is merged");
    assert!(pinned(&store, &a));
}

#[test]
fn a_flush_whose_save_fails_keeps_the_news_for_the_next_sync() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    edit_outside(&store, |doc| {
        doc.as_object_mut().expect("doc").remove("journalId");
    });
    store.save().expect("a full save keeps the outside file aside");
    store.update(&a, NotePatch { body: Some("pending".to_owned()), ..NotePatch::default() }).expect("appended");
    bench.fail_writes(true);
    assert!(store.flush().is_err());
    bench.fail_writes(false);
    set_aside_file(&sync(&mut store));
}

#[test]
fn two_copies_kept_aside_at_the_same_moment_get_different_names() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    edit_outside(&store, |doc| {
        doc.as_object_mut().expect("doc").remove("journalId");
    });
    let first = set_aside_file(&sync(&mut store));
    edit_outside(&store, |doc| {
        doc.as_object_mut().expect("doc").remove("journalId");
        row(doc, &a)["pinned"] = json!(true);
    });
    let second = set_aside_file(&sync(&mut store));
    assert_ne!(first, second);
    assert_eq!(kept_aside(&store).len(), 2);
}

#[test]
fn a_deleted_notes_json_or_journal_is_written_again_from_what_notes_holds() {
    let bench = Bench::new();
    let (mut store, a, _) = two_notes(&bench);
    store.update(&a, NotePatch { body: Some("journaled".to_owned()), ..NotePatch::default() }).expect("edit");
    fs::remove_file(&store.file).expect("remove");
    assert_eq!(sync(&mut store), [OutsideEdit::Restored]);
    assert_eq!(bench.open().get(&a).expect("a").body, "journaled");
    fs::remove_file(&store.journal_file).expect("remove journal");
    assert_eq!(sync(&mut store), [OutsideEdit::Restored]);
    assert!(fs::read_to_string(&store.journal_file).expect("journal").starts_with('{'));
}

#[test]
fn a_library_that_could_not_be_read_at_start_is_never_synced() {
    let bench = Bench::new();
    let (_, a, _) = two_notes(&bench);
    let mut doc_text = fs::read_to_string(bench.dir.path().join("notes.json")).expect("doc");
    doc_text = doc_text.replace("\"schemaVersion\": 2", "\"schemaVersion\": 3");
    fs::write(bench.dir.path().join("notes.json"), doc_text).expect("newer schema");
    let mut paused = bench.open();
    assert!(paused.save_blocked.is_some());
    edit_outside(&paused, |doc| row(doc, &a)["pinned"] = json!(true));
    assert_eq!(sync(&mut paused), []);
    assert!(!pinned(&paused, &a));
}

#[test]
fn after_a_restart_with_an_unsaved_journal_the_rows_in_it_count_as_changed_by_notes() {
    let bench = Bench::new();
    let (mut store, a, b) = two_notes(&bench);
    store.update(&a, NotePatch { body: Some("journaled".to_owned()), ..NotePatch::default() }).expect("edit");
    let mut restarted = bench.open();
    edit_outside(&restarted, |doc| {
        row(doc, &a)["body"] = json!("theirs");
        row(doc, &b)["pinned"] = json!(true);
    });
    sync(&mut restarted);
    assert_eq!(restarted.get(&a).expect("a").body, "journaled");
    assert!(pinned(&restarted, &b));
}

#[test]
fn folders_an_outside_rename_is_taken_a_removed_folder_frees_its_notes_and_a_new_one_is_added() {
    let bench = Bench::new();
    let mut store = bench.open();
    let work = store.create_folder("Work", None).expect("work").id;
    let old = store.create_folder("Old", None).expect("old").id;
    let n = store.create(NoteInput { folder_id: Some(old.clone()), ..note("In old", "") }).expect("n").id.clone();
    store.set_settings(&json!({ "expandedFolders": [old] })).expect("settings");
    store.save().expect("save");
    edit_outside(&store, |doc| {
        let folders = doc["folders"].as_array_mut().expect("folders");
        let mut added = folders[0].clone();
        folders.iter_mut().find(|f| f["id"] == json!(work)).expect("work")["name"] = json!("Jobs");
        folders.retain(|f| f["id"] != json!(old));
        added["id"] = json!("outside-folder");
        added["name"] = json!("New");
        folders.push(added);
    });
    assert!(merged(&sync(&mut store)).4);
    assert_eq!(store.get_folder(&work).expect("work").name, "Jobs");
    assert!(store.get_folder(&old).is_none());
    assert_eq!(store.get_folder("outside-folder").expect("new").name, "New");
    assert_eq!(store.get(&n).expect("n").folder_id, None);
    assert!(store.settings().expanded_folders.is_empty());
    assert_eq!(bench.open().get_folder(&work).expect("work").name, "Jobs");
}

#[test]
fn folders_one_notes_changed_since_its_last_full_save_keeps_notes_version() {
    let bench = Bench::new();
    let mut store = bench.open();
    let f = store.create_folder("Work", None).expect("f").id;
    store.save().expect("save");
    store.rename_folder(&f, "Mine").expect("rename");
    edit_outside(&store, |doc| doc["folders"][0]["name"] = json!("Theirs"));
    assert!(!merged(&sync(&mut store)).4);
    assert_eq!(store.get_folder(&f).expect("f").name, "Mine");
}

fn vault_library(bench: &Bench, vault_dir: &Path) -> Store {
    let file = vault_dir.join("kept.md");
    fs::write(&file, "# Kept\n").expect("vault file");
    let path = file.to_string_lossy().into_owned();
    let doc = json!({
        "schemaVersion": 2,
        "vaults": [{ "id": "v", "path": vault_dir.to_string_lossy(), "name": "Vault" }],
        "folders": [{ "id": "vf", "name": "Projects", "vaultId": "v", "dirPath": vault_dir.join("Projects").to_string_lossy() }],
        "notes": [
            { "id": "kept", "title": "Kept", "body": "# Kept\n", "filePath": path, "fileKind": "text", "vaultId": "v" },
            { "id": "gone", "title": "Gone", "body": "x", "filePath": vault_dir.join("gone.md").to_string_lossy(), "fileKind": "text", "vaultId": "v" }
        ],
        "settings": {}
    });
    fs::write(bench.dir.path().join("notes.json"), doc.to_string()).expect("library");
    let mut store = bench.open();
    store.save().expect("full save");
    store
}

#[test]
fn notes_folders_and_vaults_that_live_on_disk_are_decided_by_the_disk() {
    let bench = Bench::new();
    let vault = tempfile::tempdir().expect("vault");
    let mut store = vault_library(&bench, vault.path());
    edit_outside(&store, |doc| {
        doc["folders"][0]["name"] = json!("Renamed");
        doc["vaults"][0]["name"] = json!("Elsewhere");
        let kept = row(doc, "kept");
        kept["body"] = json!("not what the file says");
        kept["title"] = json!("Other");
        kept["pinned"] = json!(true);
        doc["notes"].as_array_mut().expect("notes").clear();
    });
    let edits = sync(&mut store);
    let (_, dropped, _, _, folders) = merged(&edits);
    assert_eq!(dropped, ["gone".to_owned()], "a row whose file is gone is dropped; one whose file is there stays");
    assert!(!folders);
    assert_eq!(store.get_folder("vf").expect("vault folder").name, "Projects");
    assert_eq!(store.library.vaults[0].name, "Vault");
    assert_eq!(store.get("kept").expect("kept").body, "# Kept\n");
}

#[test]
fn a_file_note_takes_its_pin_from_outside_but_its_text_name_and_place_from_the_file() {
    let bench = Bench::new();
    let vault = tempfile::tempdir().expect("vault");
    let mut store = vault_library(&bench, vault.path());
    edit_outside(&store, |doc| {
        let kept = row(doc, "kept");
        kept["body"] = json!("not what the file says");
        kept["title"] = json!("Other");
        kept["folderId"] = json!("vf");
        kept["pinned"] = json!(true);
    });
    assert_eq!(merged(&sync(&mut store)).0, ["kept".to_owned()]);
    let kept = store.get("kept").expect("kept");
    assert_eq!((kept.body.as_str(), kept.title.as_str(), kept.folder_id.as_deref(), kept.pinned), ("# Kept\n", "Kept", None, true));
}

#[test]
fn an_outside_relink_of_a_linked_file_points_the_note_at_the_new_file_to_be_read_again() {
    let bench = Bench::new();
    let doc =
        json!({ "schemaVersion": 2, "notes": [{ "id": "l", "title": "Linked", "body": "old", "filePath": "C:/old.txt", "fileKind": "text", "fileMtime": 5 }], "settings": {} });
    fs::write(bench.dir.path().join("notes.json"), doc.to_string()).expect("library");
    let mut store = bench.open();
    store.save().expect("full save");
    edit_outside(&store, |doc| row(doc, "l")["filePath"] = json!("C:/new.txt"));
    let edits = sync(&mut store);
    assert_eq!(merged(&edits).2, ["l".to_owned()]);
    let linked = store.get("l").expect("l");
    assert_eq!((linked.file_path.as_deref(), linked.file_mtime), (Some("C:/new.txt"), None));
}

#[test]
fn an_outside_edit_that_unlinks_a_linked_file_leaves_the_note_without_a_file_and_reads_nothing() {
    let bench = Bench::new();
    let mut store = bench.open();
    let files = tempfile::tempdir().expect("files");
    let file = files.path().join("linked.txt");
    fs::write(&file, "text").expect("file");
    let n = store.link_file(&file.to_string_lossy(), LinkOpts::default()).expect("link");
    store.save().expect("full save");
    edit_outside(&store, |doc| row(doc, &n.id)["filePath"] = Value::Null);
    let edits = sync(&mut store);
    let (notes, _, refresh, _, _) = merged(&edits);
    assert_eq!((notes, refresh), (std::slice::from_ref(&n.id), [].as_slice()));
    let after = store.get(&n.id).expect("n");
    assert_eq!((after.file_path.as_deref(), after.file_mtime), (None, None));
}

#[test]
fn an_outside_relink_of_a_linked_file_points_the_note_at_the_new_file_which_is_read_again() {
    let bench = Bench::new();
    let mut store = bench.open();
    let files = tempfile::tempdir().expect("files");
    let old_file = files.path().join("old.txt");
    let new_file = files.path().join("new.txt");
    fs::write(&old_file, "old text").expect("old");
    fs::write(&new_file, "new text").expect("new");
    let n = store.link_file(&old_file.to_string_lossy(), LinkOpts::default()).expect("link");
    store.save().expect("full save");
    let new_path = new_file.to_string_lossy().into_owned();
    edit_outside(&store, |doc| row(doc, &n.id)["filePath"] = json!(new_path));
    let edits = sync(&mut store);
    assert_eq!(merged(&edits).2, std::slice::from_ref(&n.id));
    let relinked = store.get(&n.id).expect("n");
    assert_eq!((relinked.file_path.as_deref(), relinked.file_mtime), (Some(new_path.as_str()), None));
    store.refresh_file_note(&n.id).expect("refresh");
    assert_eq!(store.get(&n.id).expect("n").body, "new text");
}

#[test]
fn a_linked_file_added_from_outside_is_read_from_disk_not_from_the_rows_text() {
    let bench = Bench::new();
    let (mut store, _, b) = two_notes(&bench);
    let files = tempfile::tempdir().expect("files");
    let file = files.path().join("added.txt");
    fs::write(&file, "on disk").expect("file");
    let path = file.to_string_lossy().into_owned();
    edit_outside(&store, |doc| {
        let mut added = row(doc, &b).clone();
        for (key, value) in
            [("id", json!("linked")), ("title", json!("added.txt")), ("body", json!("stale")), ("filePath", json!(path)), ("fileKind", json!("text")), ("fileMtime", json!(1))]
        {
            added[key] = value;
        }
        doc["notes"].as_array_mut().expect("notes").push(added);
    });
    let edits = sync(&mut store);
    assert_eq!(merged(&edits).2, ["linked".to_owned()]);
    store.refresh_file_note("linked").expect("refresh");
    assert_eq!(store.get("linked").expect("linked").body, "on disk");
}

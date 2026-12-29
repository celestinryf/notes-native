use std::fs;
use std::sync::atomic::Ordering;

use notes_core::recycle_bin::{Bin, SystemBin};
use notes_core::store::{Counts, ListOpts, NoteInput, NotePatch, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};

#[path = "support/library.rs"]
mod library;
use library::Bench;

fn note(title: &str) -> NoteInput {
    NoteInput { title: Some(title.to_owned()), ..NoteInput::default() }
}

fn write_library(bench: &Bench, doc: &Value) {
    fs::write(bench.dir.path().join("notes.json"), doc.to_string()).expect("write notes.json");
}

fn saved(store: &Store) -> Value {
    serde_json::from_str(&fs::read_to_string(&store.file).expect("notes.json")).expect("json")
}

fn library_doc(notes: Value) -> Value {
    json!({ "schemaVersion": 2, "notes": notes, "folders": [], "settings": {} })
}

#[test]
fn a_journal_from_another_copy_of_the_library_is_set_aside_unapplied_and_saving_goes_on() {
    let bench = Bench::new();
    write_library(&bench, &library_doc(json!([{ "id": "n", "title": "kept" }])));
    let foreign = "{\"journalId\":\"j\"}\n{\"change\":[{\"note\":{\"id\":\"x\",\"title\":\"theirs\"}}]}";
    fs::write(bench.dir.path().join("notes.journal"), foreign).expect("journal");
    let mut store = bench.open();
    assert_eq!(titles_of(&store), ["kept"], "a record for another notes.json is never applied");
    let stale = bench.dir.path().join(format!("notes.journal.stale-{}", store.now()));
    assert_eq!(fs::read_to_string(&stale).expect("set aside"), foreign);
    store.create(note("new")).expect("saving goes on");
    assert_eq!(titles_of(&bench.open()), ["new", "kept"]);
    assert_eq!(fs::read_to_string(&stale).expect("still kept"), foreign);
}

#[test]
fn a_journal_from_another_copy_that_cannot_be_set_aside_pauses_saving_so_it_is_never_overwritten() {
    let bench = Bench::new();
    write_library(&bench, &library_doc(json!([{ "id": "n", "title": "kept" }])));
    let foreign = "{\"journalId\":\"j\"}\n{\"change\":[{\"drop\":\"n\"}]}";
    fs::write(bench.dir.path().join("notes.journal"), foreign).expect("journal");
    bench.refuse_moves_to(Some(".stale-"));
    let mut store = bench.open();
    let refused = store.create(note("new")).expect_err("paused");
    assert_eq!(refused.code, "ESAVEBLOCKED");
    assert!(refused.message.contains("notes.journal"), "{refused}");
    assert_eq!(fs::read_to_string(bench.dir.path().join("notes.journal")).expect("untouched"), foreign);
    assert_eq!(titles_of(&store), ["kept"]);
}

#[test]
fn a_journal_from_another_copy_whose_new_name_cannot_be_checked_pauses_saving_and_the_library_still_opens() {
    let bench = Bench::new();
    write_library(&bench, &library_doc(json!([{ "id": "n", "title": "kept" }])));
    let foreign = "{\"journalId\":\"j\"}\n{\"change\":[{\"drop\":\"n\"}]}";
    fs::write(bench.dir.path().join("notes.journal"), foreign).expect("journal");
    *bench.faults.refused_checks.lock().expect("faults") = Some(".stale-");
    let mut store = bench.open();
    let refused = store.create(note("new")).expect_err("paused");
    assert_eq!(refused.code, "ESAVEBLOCKED");
    assert_eq!(fs::read_to_string(bench.dir.path().join("notes.journal")).expect("untouched"), foreign);
    assert_eq!(titles_of(&store), ["kept"]);
}

fn titles_of(store: &Store) -> Vec<String> {
    store.library.notes.iter().map(|n| n.title.clone()).collect()
}

#[test]
fn an_old_file_is_upgraded_on_load_even_when_a_file_note_cannot_be_read() {
    let bench = Bench::new();
    write_library(&bench, &json!({ "notes": [{ "id": "n", "title": "plain" }] }));
    let store = bench.open();
    assert_eq!(store.save_blocked, None);
    assert_eq!(saved(&store)["schemaVersion"], json!(2), "upgraded and written back");

    let old = Bench::new();
    let gone = old.dir.path().join("vault").join("a.md");
    write_library(
        &old,
        &json!({ "notes": [{ "id": "f", "title": "file", "tags": ["kept"], "fileKind": "text", "filePath": gone, "vaultId": "v" }], "vaults": [{ "id": "v", "path": old.dir.path().join("vault") }] }),
    );
    let store = old.open();
    assert_eq!(store.save_blocked, None);
    assert_eq!(saved(&store)["schemaVersion"], json!(2));
    assert_eq!(store.get("f").expect("f").tags, ["kept"], "tags stay in the app until the file can be read");
}

#[test]
fn a_corrupt_file_that_cannot_be_moved_aside_and_has_no_backup_pauses_saving() {
    let bench = Bench::new();
    fs::write(bench.dir.path().join("notes.json"), "{broken").expect("corrupt");
    bench.refuse_moves_to(Some(".corrupt-"));
    let mut store = bench.open();
    assert!(store.load_error.is_some());
    assert!(store.library.notes.is_empty());
    assert_eq!(store.create(note("x")).expect_err("paused").code, "ESAVEBLOCKED");
    assert_eq!(fs::read_to_string(&store.file).expect("still there"), "{broken", "the unreadable file is never overwritten");
}

fn with_two_backups(bench: &Bench) -> String {
    let mut store = bench.open();
    let kept = store.create(note("keep me")).expect("a");
    bench.clock.tick(11 * 60 * 1000);
    store.create(note("second")).expect("b");
    kept.id.clone()
}

fn set_aside_bytes(bench: &Bench) -> Vec<Vec<u8>> {
    let dir = bench.dir.path();
    fs::read_dir(dir)
        .expect("dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("notes.json.corrupt-"))
        .map(|n| fs::read(dir.join(n)).expect("copy"))
        .collect()
}

fn set_aside(bench: &Bench) -> Vec<String> {
    set_aside_bytes(bench).into_iter().map(|bytes| String::from_utf8(bytes).expect("text")).collect()
}

#[test]
fn a_failed_write_back_after_recovering_from_a_backup_leaves_the_corrupt_file_for_the_next_launch() {
    let bench = Bench::new();
    let kept = with_two_backups(&bench);
    let file = bench.dir.path().join("notes.json");
    fs::write(&file, "{broken").expect("corrupt");
    bench.fail_writes(true);
    let recovered = bench.open();
    assert!(recovered.get(&kept).is_some(), "the backup is in memory");
    assert_eq!(fs::read_to_string(&file).expect("notes.json is still there"), "{broken", "nothing replaced it, so the next launch recovers again");
    assert_eq!(set_aside(&bench), ["{broken"], "a copy is set aside");
    bench.fail_writes(false);
    let next = bench.open();
    assert!(next.get(&kept).is_some(), "the next launch recovers the notes instead of starting empty");
    assert!(fs::read_to_string(&file).expect("written back").contains("keep me"));
}

#[test]
fn json_that_is_not_a_library_is_set_aside_and_recovered_rather_than_overwritten() {
    for text in ["[]", "0", "\"x\"", "null", "true"] {
        let bench = Bench::new();
        let kept = with_two_backups(&bench);
        let file = bench.dir.path().join("notes.json");
        fs::write(&file, text).expect("not a library");
        let store = bench.open();
        assert!(store.load_error.is_some(), "{text}");
        assert!(store.get(&kept).is_some(), "{text}: recovered from the backup");
        assert_eq!(set_aside(&bench), [text], "{text} is kept beside the library");
        assert!(fs::read_to_string(&file).expect("written back").contains("keep me"), "{text}");
    }
}

#[test]
fn a_library_from_a_newer_notes_app_is_read_but_never_saved_over() {
    let bench = Bench::new();
    let doc = json!({ "schemaVersion": 3, "notes": [{ "id": "n", "title": "new", "futureField": 1 }], "futureCollection": [1] });
    write_library(&bench, &doc);
    let mut store = bench.open();
    assert_eq!(store.get("n").expect("n").title, "new");
    assert!(store.save_blocked.is_some());
    let refused = store.create(note("x")).expect_err("paused");
    assert_eq!(refused.code, "ESAVEBLOCKED");
    assert!(refused.message.contains("newer"), "{refused}");
    assert_eq!(saved(&store), doc, "the newer file is untouched");
}

#[test]
fn a_corrupt_file_that_cannot_be_kept_is_never_overwritten_even_with_a_backup_at_hand() {
    let bench = Bench::new();
    let kept = with_two_backups(&bench);
    let file = bench.dir.path().join("notes.json");
    fs::write(&file, r#"{"notes": [{"id": "newer edits""#).expect("truncated");
    bench.refuse_moves_to(Some(".corrupt-"));
    let mut store = bench.open();
    assert!(store.get(&kept).is_some(), "the backup is shown");
    assert_eq!(store.create(note("x")).expect_err("paused").code, "ESAVEBLOCKED");
    assert!(fs::read_to_string(&file).expect("still there").contains("newer edits"), "the damaged file keeps what the backup lacks");
}

#[test]
fn a_library_file_with_invalid_text_bytes_is_recovered_like_any_corrupt_file() {
    let bench = Bench::new();
    let kept = with_two_backups(&bench);
    fs::write(bench.dir.path().join("notes.json"), [0x7b, 0xff, 0xfe, 0x22]).expect("bad bytes");
    let store = bench.open();
    assert_eq!(store.save_blocked, None);
    assert!(store.load_error.is_some());
    assert!(store.get(&kept).is_some(), "recovered from the backup");
    assert_eq!(set_aside_bytes(&bench), [vec![0x7b, 0xff, 0xfe, 0x22]], "the damaged file is kept byte for byte");
}

#[test]
fn a_temp_file_left_by_a_failed_save_is_kept_aside_but_never_applied() {
    let bench = Bench::new();
    let kept = with_two_backups(&bench);
    let dir = bench.dir.path();
    let unsaved = library_doc(json!([{ "id": "t", "title": "a change that was reported as failed" }])).to_string();
    fs::write(dir.join("notes.json"), "{broken").expect("corrupt");
    fs::write(dir.join("notes.json.tmp"), &unsaved).expect("temp");
    let store = bench.open();
    assert!(store.get("t").is_none(), "a save the user saw fail is not brought back");
    assert!(store.get(&kept).is_some(), "recovered from the backup");
    let copies: Vec<String> = fs::read_dir(dir)
        .expect("dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("notes.json.unsaved-"))
        .map(|n| fs::read_to_string(dir.join(n)).expect("copy"))
        .collect();
    assert_eq!(copies, [unsaved], "its text is kept beside the library for a person to look at");
}

fn names_starting(bench: &Bench, prefix: &str) -> usize {
    fs::read_dir(bench.dir.path()).expect("dir").filter(|e| e.as_ref().expect("entry").file_name().to_string_lossy().starts_with(prefix)).count()
}

#[test]
fn a_leftover_temp_file_is_moved_aside_once_not_copied_on_every_launch() {
    let bench = Bench::new();
    write_library(&bench, &json!({ "schemaVersion": 3, "notes": [] }));
    fs::write(bench.dir.path().join("notes.json.tmp"), "{}").expect("temp");
    for _ in 0..3 {
        let store = bench.open();
        assert!(store.save_blocked.is_some(), "saving stays paused, so no save would clear it");
        bench.clock.tick(1);
    }
    assert_eq!(names_starting(&bench, "notes.json.unsaved-"), 1);
    assert!(!bench.dir.path().join("notes.json.tmp").exists());
}

#[test]
fn a_leftover_temp_file_that_cannot_be_kept_aside_pauses_saving_so_it_is_never_overwritten() {
    let bench = Bench::new();
    write_library(&bench, &library_doc(json!([])));
    let temp = bench.dir.path().join("notes.json.tmp");
    fs::write(&temp, "unapplied text").expect("temp");
    bench.refuse_moves_to(Some(".unsaved-"));
    let mut store = bench.open();
    assert_eq!(store.create(note("x")).expect_err("paused").code, "ESAVEBLOCKED");
    assert_eq!(fs::read_to_string(&temp).expect("kept"), "unapplied text");
}

#[test]
fn a_trashed_time_of_zero_reads_as_not_trashed_everywhere_as_in_notes_app() {
    let bench = Bench::new();
    write_library(&bench, &library_doc(json!([{ "id": "z", "title": "Zero", "tags": ["t"], "trashedAt": 0 }])));
    let mut store = bench.open();
    assert_eq!(store.list(&ListOpts::default(), None).len(), 1, "listed with the live notes");
    assert!(store.list(&ListOpts { trashed: true, ..ListOpts::default() }, None).is_empty());
    assert_eq!(store.counts(), Counts { all: 1, pinned: 0, trash: 0, reminders: 0, overdue: 0 });
    assert_eq!(store.tags().len(), 1);
    assert_eq!(store.empty_trash().expect("empty"), 0, "never deleted by emptying the trash");
    assert!(store.restore("z").expect("restore").is_some());
    assert!(store.trash("z").expect("trash").expect("z").trashed_at.is_some_and(|at| at > 0), "it can be trashed for real");
}

#[test]
fn recovery_trusts_a_copy_saved_by_a_clock_that_ran_ahead_only_when_nothing_else_is_left() {
    let bench = Bench::new();
    let dir = bench.dir.path();
    let backups = dir.join("backups");
    fs::create_dir_all(&backups).expect("backups");
    fs::write(backups.join("notes-1970-01-01T00-15-00-000Z.json"), library_saved_at(900_000, "current")).expect("good backup");
    fs::write(backups.join("notes-2099-01-01T00-00-00-000Z.json"), library_saved_at(4_070_908_800_000, "from 2099")).expect("future backup");
    fs::write(dir.join("notes.json"), "{broken").expect("corrupt");
    assert!(bench.open().get("current").is_some(), "the newest copy from before now wins");

    let only_future = Bench::new();
    let dir = only_future.dir.path();
    fs::create_dir_all(dir.join("backups")).expect("backups");
    fs::write(dir.join("backups").join("notes-2099-01-01T00-00-00-000Z.json"), library_saved_at(4_070_908_800_000, "from 2099")).expect("future backup");
    fs::write(dir.join("notes.json"), "{broken").expect("corrupt");
    assert!(only_future.open().get("from 2099").is_some(), "better than nothing");
}

#[test]
fn pruning_drops_backups_from_a_clock_that_ran_ahead_before_any_current_one() {
    let bench = Bench::new();
    let backups = bench.dir.path().join("backups");
    fs::create_dir_all(&backups).expect("backups");
    for day in 1..=10 {
        fs::write(backups.join(format!("notes-2099-01-{day:02}T00-00-00-000Z.json")), "{}").expect("future backup");
    }
    let mut store = bench.open();
    store.create(note("today")).expect("note");
    let names: Vec<String> = fs::read_dir(&backups).expect("backups").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names.len(), 10);
    assert!(names.iter().any(|n| n.starts_with("notes-1970-")), "today's backup survives: {names:?}");
}

#[test]
fn a_clock_set_back_during_a_session_does_not_stop_backups() {
    let bench = Bench::new();
    let mut store = bench.open();
    bench.clock.tick(5 * 24 * 60 * 60 * 1000);
    store.create(note("while the clock ran ahead")).expect("note");
    bench.clock.tick(-5 * 24 * 60 * 60 * 1000 + 60_000);
    store.create(note("after it was corrected")).expect("note");
    assert_eq!(fs::read_dir(&store.backup_dir).expect("backups").count(), 2, "a backup is made for the corrected time");
}

#[test]
fn a_backup_stamped_in_the_future_does_not_stop_new_backups() {
    let bench = Bench::new();
    let backups = bench.dir.path().join("backups");
    fs::create_dir_all(&backups).expect("backups");
    fs::write(backups.join("notes-2099-01-01T00-00-00-000Z.json"), "{}").expect("from a clock that ran ahead");
    let mut store = bench.open();
    store.create(note("now")).expect("note");
    assert_eq!(fs::read_dir(&backups).expect("backups").count(), 2, "today's backup is made");
}

#[test]
fn a_successful_save_clears_old_in_place_copies() {
    let bench = Bench::new();
    let dir = bench.dir.path();
    fs::write(dir.join("notes.json.before-1-0"), library_saved_at(1, "old")).expect("old copy");
    fs::write(dir.join("notes.json.before-2-1"), library_saved_at(2, "old")).expect("old copy");
    let mut store = bench.open();
    store.create(note("saved")).expect("note");
    assert_eq!(names_starting(&bench, "notes.json.before-"), 0, "a full good save makes them obsolete");
}

#[test]
fn a_new_launch_waits_out_the_backup_interval_instead_of_backing_up_at_once() {
    let bench = Bench::new();
    let mut store = bench.open();
    store.create(note("first")).expect("a");
    assert_eq!(fs::read_dir(&store.backup_dir).expect("backups").count(), 1);
    for launch in 0..5 {
        bench.clock.tick(60_000);
        let mut again = bench.open();
        again.create(note(&format!("launch {launch}"))).expect("note");
    }
    assert_eq!(fs::read_dir(&store.backup_dir).expect("backups").count(), 1, "five quick launches cannot rotate good backups out");
    bench.clock.tick(10 * 60 * 1000);
    bench.open().create(note("later")).expect("note");
    assert_eq!(fs::read_dir(&store.backup_dir).expect("backups").count(), 2);
}

fn library_saved_at(saved_at: i64, title: &str) -> String {
    json!({ "schemaVersion": 2, "savedAt": saved_at, "notes": [{ "id": title, "title": title }] }).to_string()
}

#[test]
fn recovery_takes_the_newest_good_copy_whether_a_backup_or_the_file_kept_before_an_in_place_save() {
    let bench = Bench::new();
    let dir = bench.dir.path();
    fs::create_dir_all(dir.join("backups")).expect("backups");
    fs::write(dir.join("backups").join("notes-2026-01-01T00-00-00-000Z.json"), library_saved_at(100, "backup")).expect("backup");
    fs::write(dir.join("notes.json.before-1"), library_saved_at(200, "before")).expect("before");
    fs::write(dir.join("notes.json.before-2"), library_saved_at(150, "older before")).expect("older before");
    fs::write(dir.join("notes.json.before-3"), "{damaged").expect("damaged before");
    fs::write(dir.join("notes.json"), "{broken").expect("corrupt");
    assert!(bench.open().get("before").is_some(), "the newest good pre-image wins");

    let stale = Bench::new();
    let dir = stale.dir.path();
    fs::create_dir_all(dir.join("backups")).expect("backups");
    fs::write(dir.join("backups").join("notes-2026-01-01T00-00-00-000Z.json"), library_saved_at(300, "backup")).expect("backup");
    fs::write(dir.join("notes.json.before-1"), library_saved_at(200, "before")).expect("before");
    fs::write(dir.join("notes.json"), "{broken").expect("corrupt");
    assert!(stale.open().get("backup").is_some(), "a stale pre-image loses to a newer backup");
}

#[test]
fn settings_this_version_does_not_know_survive_a_save() {
    let bench = Bench::new();
    write_library(&bench, &json!({ "schemaVersion": 2, "settings": { "futureOption": [1, 2] } }));
    let mut store = bench.open();
    store.set_settings(&json!({ "theme": "dark" })).expect("set");
    assert_eq!(saved(&store)["settings"]["futureOption"], json!([1, 2]));
    assert_eq!(bench.open().settings().extra.get("futureOption"), Some(&json!([1, 2])));
}

#[test]
fn the_saved_file_has_the_notes_app_shape_and_starts_a_journal_for_it() {
    let bench = Bench::new();
    let mut store = bench.open();
    store.create(note("a")).expect("a");
    let doc = saved(&store);
    let keys: Vec<&str> = doc.as_object().expect("object").keys().map(String::as_str).collect();
    for key in ["schemaVersion", "savedAt", "journalId", "settings", "vaults", "folders", "notes"] {
        assert!(keys.contains(&key), "{key} missing from {keys:?}");
    }
    let journal_id = doc["journalId"].as_str().expect("a journal id");
    assert_eq!(doc["savedAt"], json!(store.now()));
    let header: Value = serde_json::from_str(&fs::read_to_string(&store.journal_file).expect("journal")).expect("header");
    assert_eq!(header["journalId"], json!(journal_id));
    assert_eq!(header["baseSize"], json!(fs::metadata(&store.file).expect("meta").len()));
}

fn with_home_vault(bench: &Bench) {
    write_library(
        bench,
        &json!({
            "schemaVersion": 2,
            "vaults": [{ "id": "home", "path": "C:/Notes", "home": true }, { "id": "v", "path": "C:/Vault" }],
            "folders": [{ "id": "vf", "name": "Vault", "vaultId": "v", "dirPath": "C:/Vault" }, { "id": "plain", "name": "Plain" }],
            "notes": [
                { "id": "file", "title": "On disk", "body": "text", "filePath": "C:/Vault/a.md", "vaultId": "v", "folderId": "vf" },
                { "id": "linked", "title": "Linked", "filePath": "C:/elsewhere/b.pdf", "fileKind": "pdf" },
                { "id": "loose", "title": "Loose" },
                { "id": "binned", "title": "Binned", "filePath": "C:/Vault/.trash/c.md", "vaultId": "v", "trashedAt": 5 },
                { "id": "recycled", "title": "Recycled", "filePath": "C:/$Recycle.Bin/S-1/$R1.md", "vaultId": "v", "trashedAt": 5 },
            ],
        }),
    );
}

#[test]
fn what_slice_5b_still_owes_is_refused_and_changes_nothing() {
    let bench = Bench::new();
    with_home_vault(&bench);
    let mut store = bench.open();
    let before = store.serialize();
    let missing = store.restore("recycled").expect_err("restore from a Recycle Bin that is not on this disk");
    let bin = SystemBin::new(false).name();
    assert_eq!((missing.code, missing.message), ("EACCES", format!("Notes cannot open the {bin} right now, so it cannot bring this note back.")));
    assert_eq!(store.refresh_file_note("linked").expect("refresh"), (false, true), "a file that is gone is reported missing");
    assert_eq!(store.update("linked", NotePatch { body: Some("new".to_owned()), ..NotePatch::default() }).expect_err("pdf body").code, "EREADONLY");
    assert!(matches!(store.delete_folder("vf"), Ok(Some(Err(_)))), "a vault root is removed in Settings");
    assert!(store.move_folder("plain", Some("vf")).expect("move").is_err());
    assert_eq!(store.serialize()["notes"], before["notes"]);
    assert_eq!(store.serialize()["folders"], before["folders"]);
}

#[test]
fn library_only_changes_still_work_beside_files_on_disk() {
    let bench = Bench::new();
    with_home_vault(&bench);
    let mut store = bench.open();
    assert!(store.toggle_pin("file").expect("pin").expect("found").pinned);
    store.update("linked", NotePatch { remind_at: Some(Some(5.0)), ..NotePatch::default() }).expect("remind");
    store.update("loose", NotePatch { folder_id: Some(Some("plain".to_owned())), ..NotePatch::default() }).expect("move into a plain folder");
    store.trash("linked").expect("a linked file is only forgotten, not moved");
    assert_eq!(store.get("loose").expect("loose").folder_id.as_deref(), Some("plain"));
    assert!(store.folder_tree().iter().any(|f| f.id == "vf" && f.is_vault_root));
}

#[test]
fn a_locked_note_keeps_its_text_out_of_rows_exports_and_edits() {
    let bench = Bench::new();
    write_library(&bench, &library_doc(json!([{ "id": "l", "title": "Secret", "body": "leaked?", "lock": { "salt": "s", "iv": "i", "tag": "t", "ct": "c" } }])));
    let mut store = bench.open();
    assert_eq!(store.get("l").expect("l").body, "", "a locked note never holds plain text");
    let row = &store.rows_for(&["l".to_owned()], None)[0];
    assert!(row.outline.locked && !row.outline.unlocked);
    assert_eq!(row.snippet.as_deref(), Some(""));
    assert_eq!(store.update("l", NotePatch { body: Some("plain".to_owned()), ..NotePatch::default() }).expect_err("locked").code, "ELOCKED");
    assert_eq!(
        store.update("l", NotePatch { body: Some(String::new()), title: Some("Renamed".to_owned()), ..NotePatch::default() }).expect("update").expect("found").title,
        "Renamed"
    );
    assert_eq!(store.export_note("l").expect_err("locked").code, "ELOCKED");
    assert_eq!(store.duplicate("l").expect_err("locked").code, "ELOCKED");
    assert!(saved(&store)["notes"][0]["lock"].is_object(), "the lock is kept on save");
}

#[test]
fn reminders_list_soonest_first_and_count_the_overdue_ones() {
    let bench = Bench::new();
    let mut store = bench.open();
    let now = store.now();
    for (title, at) in [("later", now + 50), ("past", now - 10), ("soon", now + 5)] {
        store.create(NoteInput { remind_at: Some(at as f64), ..note(title) }).expect("note");
    }
    store.create(note("none")).expect("none");
    let order: Vec<String> = store.list(&ListOpts { reminders: true, ..ListOpts::default() }, None).iter().map(|n| n.title.clone()).collect();
    assert_eq!(order, ["past", "soon", "later"]);
    assert_eq!(store.counts(), Counts { all: 4, pinned: 0, trash: 0, reminders: 3, overdue: 1 });
    let soon = store.list(&ListOpts::default(), None).into_iter().find(|n| n.title == "soon").expect("soon");
    let moved = store.update(&soon.id, NotePatch { remind_at: Some(Some(now as f64 + 99.4)), ..NotePatch::default() }).expect("update").expect("found");
    assert_eq!((moved.remind_at, moved.reminded_at), (Some(now + 99), None));
    let cleared = store.update(&soon.id, NotePatch { remind_at: Some(None), ..NotePatch::default() }).expect("update").expect("found");
    assert_eq!(cleared.remind_at, None);
}

#[test]
fn a_book_folder_lists_its_pages_in_their_saved_order() {
    let bench = Bench::new();
    write_library(
        &bench,
        &json!({
            "schemaVersion": 2,
            "folders": [{ "id": "b", "name": "Book", "book": true, "pageOrder": ["p3", "p1"] }],
            "notes": [
                { "id": "p1", "title": "One", "folderId": "b", "createdAt": 1, "updatedAt": 9 },
                { "id": "p2", "title": "Two", "folderId": "b", "createdAt": 2, "updatedAt": 8 },
                { "id": "p3", "title": "Three", "folderId": "b", "createdAt": 3, "updatedAt": 7 },
                { "id": "p0", "title": "Zero", "folderId": "b", "createdAt": 2, "updatedAt": 6 },
            ],
        }),
    );
    let store = bench.open();
    let in_book = ListOpts { folder_id: Some(Some("b".to_owned())), ..ListOpts::default() };
    let ids: Vec<String> = store.list(&in_book, None).iter().map(|n| n.id.clone()).collect();
    assert_eq!(ids, ["p3", "p1", "p0", "p2"], "ranked pages first, then by creation, then by id");
    let searched: Vec<String> = store.list(&ListOpts { query: Some("t".to_owned()), ..in_book }, None).iter().map(|n| n.id.clone()).collect();
    assert_eq!(searched, ["p2", "p3"], "a search lists by the usual sort");
}

#[derive(Debug, Clone)]
enum Op {
    Create(u8, bool),
    Edit(usize, u8),
    Pin(usize),
    Trash(usize),
    Restore(usize),
    Destroy(usize),
    Folder(u8),
    Move(usize, usize),
    DeleteFolder(usize),
    Settings(u8),
    Tick,
    LongTick,
    FailWrites(bool),
    FailAppends(bool),
    FailTruncates(bool),
    Flush,
    Reopen,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (any::<u8>(), any::<bool>()).prop_map(|(t, p)| Op::Create(t, p)),
        (any::<usize>(), any::<u8>()).prop_map(|(i, t)| Op::Edit(i, t)),
        any::<usize>().prop_map(Op::Pin),
        any::<usize>().prop_map(Op::Trash),
        any::<usize>().prop_map(Op::Restore),
        any::<usize>().prop_map(Op::Destroy),
        any::<u8>().prop_map(Op::Folder),
        (any::<usize>(), any::<usize>()).prop_map(|(n, f)| Op::Move(n, f)),
        any::<usize>().prop_map(Op::DeleteFolder),
        any::<u8>().prop_map(Op::Settings),
        Just(Op::Tick),
        Just(Op::LongTick),
        any::<bool>().prop_map(Op::FailWrites),
        any::<bool>().prop_map(Op::FailAppends),
        any::<bool>().prop_map(Op::FailTruncates),
        Just(Op::Flush),
        Just(Op::Reopen),
    ]
}

fn pick(ids: &[String], i: usize) -> Option<String> {
    (!ids.is_empty()).then(|| ids[i % ids.len()].clone())
}

fn apply(store: &mut Store, bench: &Bench, op: &Op) {
    let notes: Vec<String> = store.library.notes.iter().map(|n| n.id.clone()).collect();
    let folders: Vec<String> = store.library.folders.iter().map(|f| f.id.clone()).collect();
    match op {
        Op::Create(t, pinned) => drop(store.create(NoteInput {
            body: Some(format!("body {t}")),
            pinned: Some(*pinned),
            tags: Some(format!("t{} t{}", t % 3, t % 5).as_str().into()),
            ..note(&format!("n{t}"))
        })),
        Op::Edit(i, t) => drop(
            pick(&notes, *i).map(|id| store.update(&id, NotePatch { title: Some(format!("e{t}")), tags: Some(format!("x{}", t % 4).as_str().into()), ..NotePatch::default() })),
        ),
        Op::Pin(i) => drop(pick(&notes, *i).map(|id| store.toggle_pin(&id))),
        Op::Trash(i) => drop(pick(&notes, *i).map(|id| store.trash(&id))),
        Op::Restore(i) => drop(pick(&notes, *i).map(|id| store.restore(&id))),
        Op::Destroy(i) => drop(pick(&notes, *i).map(|id| store.destroy(&id))),
        Op::Folder(t) => drop(store.create_folder(&format!("F{t}"), pick(&folders, usize::from(*t)).as_deref().filter(|_| t % 2 == 0))),
        Op::Move(n, f) => drop(pick(&notes, *n).map(|id| store.update(&id, NotePatch { folder_id: Some(pick(&folders, *f)), ..NotePatch::default() }))),
        Op::DeleteFolder(f) => drop(pick(&folders, *f).map(|id| store.delete_folder(&id))),
        Op::Settings(t) => {
            let theme = ["light", "dark", "system"][usize::from(t % 3)];
            drop(store.set_settings(&json!({ "theme": theme, "fontSize": t })));
        }
        Op::Tick => bench.clock.tick(61_000),
        Op::LongTick => bench.clock.tick(11 * 60 * 1000),
        Op::FailWrites(on) => bench.fail_writes(*on),
        Op::FailAppends(on) => bench.faults.appends.store(*on, Ordering::SeqCst),
        Op::FailTruncates(on) => bench.faults.truncates.store(*on, Ordering::SeqCst),
        Op::Flush => drop(store.flush()),
        Op::Reopen => *store = bench.open(),
    }
}

proptest! {
    #![proptest_config(Config { cases: 60, rng_seed: RngSeed::Fixed(0x2026_1217), failure_persistence: None, ..Config::default() })]

    #[test]
    fn whatever_happens_the_library_reads_back_exactly_as_it_was_kept(ops in prop::collection::vec(op(), 1..40)) {
        let bench = Bench::new();
        let mut store = bench.open();
        for op in &ops {
            apply(&mut store, &bench, op);
        }
        bench.fail_writes(false);
        bench.faults.appends.store(false, Ordering::SeqCst);
        bench.faults.truncates.store(false, Ordering::SeqCst);
        let reloaded = bench.open();
        prop_assert_eq!(&reloaded.library, &store.library, "a failed save leaves memory as the disk has it");
        let ids: std::collections::HashSet<&str> = store.library.folders.iter().map(|f| f.id.as_str()).collect();
        prop_assert!(store.library.notes.iter().all(|n| n.folder_id.as_deref().is_none_or(|f| ids.contains(f))), "no note points at a deleted folder");
        prop_assert!(store.library.folders.iter().all(|f| f.parent_id.as_deref().is_none_or(|p| ids.contains(p))));
    }
}

use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;

use notes_core::journal::{self, Journal};
use notes_core::store::{NoteInput, NotePatch, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Map, Value, json};

#[path = "support/library.rs"]
mod library;
use library::Bench;

const TEN_MINUTES: i64 = 10 * 60 * 1000;

fn note(title: &str) -> NoteInput {
    NoteInput { title: Some(title.to_owned()), ..NoteInput::default() }
}

fn titles(store: &Store) -> Vec<String> {
    store.library.notes.iter().map(|n| n.title.clone()).collect()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("readable")
}

fn journal_lines(store: &Store) -> Vec<Value> {
    read(&store.journal_file).split('\n').map(|l| serde_json::from_str(l).expect("a JSON line")).collect()
}

fn names_starting(bench: &Bench, prefix: &str) -> Vec<String> {
    let mut names: Vec<String> =
        fs::read_dir(bench.dir.path()).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(prefix)).collect();
    names.sort();
    names
}

fn compacted(bench: &Bench) -> Store {
    let mut store = bench.open();
    store.create(note("first")).expect("the first save writes notes.json");
    store
}

#[test]
fn a_save_after_the_first_appends_one_record_and_leaves_notes_json_alone() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    let base = read(&store.file);
    let second = store.create(note("second")).expect("second");
    store.update(&second.id, NotePatch { body: Some("edited".to_owned()), ..NotePatch::default() }).expect("edit");
    assert_eq!(read(&store.file), base, "notes.json is not rewritten");
    let lines = journal_lines(&store);
    assert_eq!(lines.len(), 3, "a header and one record per save");
    assert_eq!(lines[1]["change"][0]["note"]["title"], json!("second"));
    assert_eq!(lines[2]["change"][0]["note"]["body"], json!("edited"));
    assert_eq!(store.journal_records(), 2);
    let reopened = bench.open();
    assert_eq!(reopened.library, store.library);
    assert_eq!(titles(&reopened), ["second", "first"]);
}

#[test]
fn every_kind_of_change_replays_on_the_next_start() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    let a = store.create(note("a")).expect("a");
    let folder = store.create_folder("F", None).expect("folder");
    store.update(&a.id, NotePatch { folder_id: Some(Some(folder.id.clone())), pinned: Some(true), ..NotePatch::default() }).expect("move");
    store.trash(&store.library.notes[1].id.clone()).expect("trash first");
    store.set_settings(&json!({ "theme": "dark" })).expect("settings");
    store.rename_folder(&folder.id, "G").expect("rename");
    assert!(store.journal_records() >= 6);
    let reopened = bench.open();
    assert_eq!(reopened.library, store.library);
    assert_eq!(reopened.settings().theme, "dark");
    assert_eq!(reopened.get_folder(&folder.id).expect("folder").name, "G");
}

#[test]
fn deleting_forever_rewrites_notes_json_at_once_so_no_deleted_text_lingers_in_the_journal() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    let secret = store.create(NoteInput { body: Some("secret words".to_owned()), ..note("gone") }).expect("gone");
    assert!(read(&store.journal_file).contains("secret words"));
    store.destroy(&secret.id).expect("destroy");
    assert!(!read(&store.journal_file).contains("secret words"), "the journal starts over");
    assert!(!read(&store.file).contains("secret words"));
    assert_eq!(store.journal_records(), 0);
    let trashed = store.create(NoteInput { body: Some("more secret".to_owned()), ..note("t") }).expect("t");
    store.trash(&trashed.id).expect("trash");
    store.empty_trash().expect("empty");
    assert!(!read(&store.journal_file).contains("more secret"));
    assert_eq!(titles(&bench.open()), ["first"]);
}

#[test]
fn ten_minutes_after_the_last_full_save_the_next_save_folds_the_journal_in() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    store.create(note("second")).expect("appended");
    assert_eq!(store.journal_records(), 1);
    bench.clock.tick(TEN_MINUTES);
    store.create(note("third")).expect("compacted");
    assert_eq!(store.journal_records(), 0);
    let doc: Value = serde_json::from_str(&read(&store.file)).expect("json");
    assert_eq!(doc["notes"].as_array().expect("notes").len(), 3);
    assert_eq!(journal_lines(&store).len(), 1, "only a fresh header");
    assert_eq!(journal_lines(&store)[0]["journalId"], doc["journalId"]);
}

#[test]
fn a_change_too_big_for_the_journal_is_written_to_notes_json_instead() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    store.create(note("small")).expect("small");
    assert_eq!(store.journal_records(), 1);
    store.create(NoteInput { body: Some("x".repeat(1024 * 1024)), ..note("big") }).expect("big");
    assert_eq!(store.journal_records(), 0);
    assert_eq!(journal_lines(&store).len(), 1);
    assert_eq!(titles(&bench.open()), ["big", "small", "first"]);
}

#[test]
fn a_full_save_that_fails_leaves_the_journal_whole_for_the_next_start() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    store.create(note("second")).expect("journalled");
    let journal = read(&store.journal_file);
    bench.clock.tick(TEN_MINUTES);
    bench.fail_writes(true);
    assert_eq!(store.create(note("third")).expect_err("the full save fails").code, "EPERM");
    assert_eq!(read(&store.journal_file), journal);
    bench.fail_writes(false);
    assert_eq!(titles(&bench.open()), ["second", "first"]);
}

#[test]
fn flush_folds_pending_records_into_notes_json_and_is_a_no_op_otherwise() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    let base = read(&store.file);
    store.flush().expect("nothing to fold");
    assert_eq!(read(&store.file), base);
    store.create(note("second")).expect("second");
    store.flush().expect("flush");
    assert_eq!(store.journal_records(), 0);
    let doc: Value = serde_json::from_str(&read(&store.file)).expect("json");
    assert_eq!(doc["notes"][0]["title"], json!("second"));
}

#[test]
fn a_journal_someone_emptied_or_rewrote_is_never_appended_to() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    store.create(note("second")).expect("second");
    fs::write(&store.journal_file, "").expect("emptied by another program");
    store.create(note("third")).expect("third");
    assert_eq!(store.journal_records(), 0, "a full save instead of an append to a headless file");
    assert_eq!(titles(&bench.open()), ["third", "second", "first"]);
}

#[test]
fn a_half_written_record_is_cut_off_and_the_change_rolls_back() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    let before = read(&store.journal_file);
    bench.faults.appends.store(true, Ordering::SeqCst);
    assert_eq!(store.create(note("lost")).expect_err("append failed").code, "EPERM");
    assert_eq!(read(&store.journal_file), before, "the torn half is truncated away");
    assert_eq!(titles(&store), ["first"]);
    bench.faults.appends.store(false, Ordering::SeqCst);
    store.create(note("second")).expect("the retry appends");
    assert_eq!(store.journal_records(), 1);
    assert_eq!(titles(&bench.open()), ["second", "first"]);
}

#[test]
fn a_half_written_record_that_can_be_neither_cut_off_nor_folded_away_makes_the_next_save_a_full_one() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    let base = read(&store.file);
    bench.faults.appends.store(true, Ordering::SeqCst);
    bench.faults.truncates.store(true, Ordering::SeqCst);
    bench.fail_writes(true);
    store.create(note("lost")).expect_err("append failed");
    assert_eq!(read(&store.file), base, "the full save tried at once failed too");
    bench.fail_writes(false);
    bench.faults.appends.store(false, Ordering::SeqCst);
    bench.faults.truncates.store(false, Ordering::SeqCst);
    store.create(note("second")).expect("second");
    assert_eq!(store.journal_records(), 0, "never appended after a torn record");
    assert_eq!(titles(&bench.open()), ["second", "first"]);
}

#[test]
fn a_record_that_landed_before_its_append_failed_is_folded_away_at_once_so_a_restart_cannot_replay_it() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    bench.faults.appends.store(true, Ordering::SeqCst);
    bench.faults.appends_land.store(true, Ordering::SeqCst);
    bench.faults.truncates.store(true, Ordering::SeqCst);
    assert_eq!(store.create(note("ghost")).expect_err("reported as failed").code, "EPERM");
    assert_eq!(titles(&store), ["first"]);
    assert_eq!(titles(&bench.open()), ["first"], "the change the user was told failed never comes back");
    assert!(!read(&store.journal_file).contains("ghost"));
}

#[test]
fn a_record_that_landed_while_the_disk_kept_failing_is_folded_away_by_the_next_flush() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    for fault in [&bench.faults.appends, &bench.faults.appends_land, &bench.faults.truncates] {
        fault.store(true, Ordering::SeqCst);
    }
    bench.fail_writes(true);
    store.create(note("ghost")).expect_err("reported as failed");
    assert!(read(&store.journal_file).contains("ghost"), "the record landed and nothing could remove it yet");
    for fault in [&bench.faults.appends, &bench.faults.appends_land, &bench.faults.truncates] {
        fault.store(false, Ordering::SeqCst);
    }
    bench.fail_writes(false);
    store.flush().expect("the quit-time flush folds it away");
    assert!(!read(&store.journal_file).contains("ghost"));
    assert_eq!(titles(&bench.open()), ["first"]);
}

#[test]
fn a_journal_that_lost_its_header_is_set_aside_not_overwritten() {
    let bench = Bench::new();
    let store = compacted(&bench);
    let headless = "{\"change\":[{\"note\":{\"id\":\"h\",\"title\":\"kept\"}}]}";
    fs::write(&store.journal_file, headless).expect("header lost");
    drop(store);
    let mut reopened = bench.open();
    assert_eq!(titles(&reopened), ["first"], "a record without its header is never applied");
    let kept = names_starting(&bench, "notes.journal.stale-");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(read(&bench.dir.path().join(&kept[0])), headless);
    reopened.create(note("second")).expect("saving goes on");
    assert_eq!(read(&bench.dir.path().join(&kept[0])), headless);
}

#[test]
fn records_another_program_appended_are_kept_aside_before_a_full_save_replaces_the_journal() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    store.create(note("second")).expect("journalled");
    let foreign = "\n{\"change\":[{\"note\":{\"id\":\"o\",\"title\":\"from another instance\"}}]}";
    fs::OpenOptions::new().append(true).open(&store.journal_file).and_then(|mut f| std::io::Write::write_all(&mut f, foreign.as_bytes())).expect("outside append");
    let grown = read(&store.journal_file);
    bench.clock.tick(TEN_MINUTES);
    store.create(note("third")).expect("a full save");
    let kept = names_starting(&bench, "notes.journal.stale-");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(read(&bench.dir.path().join(&kept[0])), grown);
    assert_eq!(titles(&bench.open()), ["third", "second", "first"]);
}

#[test]
fn a_journal_grown_outside_that_cannot_be_kept_aside_is_not_replaced() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    fs::OpenOptions::new().append(true).open(&store.journal_file).and_then(|mut f| std::io::Write::write_all(&mut f, b"\n{\"change\":[]}")).expect("outside append");
    let grown = read(&store.journal_file);
    bench.clock.tick(TEN_MINUTES);
    bench.refuse_moves_to(Some(".stale-"));
    assert_eq!(store.create(note("second")).expect_err("not saved").code, "EPERM");
    assert_eq!(read(&store.journal_file), grown);
}

#[test]
fn a_journal_grown_outside_whose_copy_name_cannot_be_checked_fails_the_save_and_is_kept_by_the_next_one() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    fs::OpenOptions::new().append(true).open(&store.journal_file).and_then(|mut f| std::io::Write::write_all(&mut f, b"\n{\"change\":[]}")).expect("outside append");
    let grown = read(&store.journal_file);
    bench.clock.tick(TEN_MINUTES);
    *bench.faults.refused_checks.lock().expect("faults") = Some(".stale-");
    assert_eq!(store.create(note("second")).expect_err("not saved").code, "EPERM");
    assert_eq!(read(&store.journal_file), grown);
    assert_eq!(titles(&store), ["first"]);
    *bench.faults.refused_checks.lock().expect("faults") = None;
    store.create(note("second")).expect("saved once the folder reads again");
    let kept = names_starting(&bench, "notes.journal.stale-");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(read(&bench.dir.path().join(&kept[0])), grown);
}

#[test]
fn a_notes_json_changed_by_another_program_is_kept_aside_before_notes_writes_over_it() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    let outside = "{\"notes\":[{\"id\":\"o\",\"title\":\"written outside\"}]}";
    fs::write(&store.file, outside).expect("outside write");
    store.create(note("second")).expect("appended; notes.json is not touched");
    assert_eq!(read(&store.file), outside);
    store.save().expect("a full save");
    let kept = names_starting(&bench, "notes.json.outside-");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(read(&bench.dir.path().join(&kept[0])), outside);
    assert_eq!(titles(&bench.open()), ["second", "first"]);
}

#[test]
fn a_notes_json_that_cannot_be_kept_aside_is_not_overwritten() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    let outside = "{\"notes\":[]}";
    fs::write(&store.file, outside).expect("outside write");
    bench.refuse_moves_to(Some(".outside-"));
    assert_eq!(store.save().expect_err("not saved").code, "EPERM");
    assert_eq!(read(&store.file), outside);
    assert_eq!(titles(&store), ["first"]);
}

#[test]
fn when_notes_json_changed_after_the_journal_began_the_newer_row_wins() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    let first = store.library.notes[0].id.clone();
    let second = store.create(note("second")).expect("second").id.clone();
    store.update(&first, NotePatch { title: Some("journal title".to_owned()), ..NotePatch::default() }).expect("edit");
    let mut doc: Value = serde_json::from_str(&read(&store.file)).expect("json");
    doc["notes"][0]["title"] = json!("outside title");
    doc["notes"][0]["updatedAt"] = json!(store.now() + 5);
    fs::write(&store.file, doc.to_string()).expect("edited outside, same journal id");
    let mut reopened = bench.open();
    assert_eq!(reopened.get(&first).expect("first").title, "outside title", "the row edited later outside wins");
    assert_eq!(reopened.get(&second).expect("second").title, "second", "rows only in the journal still arrive");
    reopened.create(note("third")).expect("third");
    assert_eq!(reopened.journal_records(), 0, "a journal whose base was edited is folded in, not extended");
    assert!(names_starting(&bench, "notes.json.outside-").is_empty(), "the file Notes loaded is not an outside edit");
}

#[test]
fn an_unreadable_journal_pauses_saving() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    store.create(note("second")).expect("second");
    fs::remove_file(&store.journal_file).expect("remove");
    fs::create_dir(&store.journal_file).expect("a folder where the journal should be");
    let mut reopened = bench.open();
    assert!(reopened.load_error.is_some());
    let refused = reopened.create(note("x")).expect_err("paused");
    assert_eq!(refused.code, "ESAVEBLOCKED");
    assert!(refused.message.contains("notes.journal"), "{refused}");
}

#[test]
fn a_damaged_notes_json_recovers_from_a_backup_plus_a_newer_journal_and_keeps_a_copy_of_it() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    bench.clock.tick(TEN_MINUTES + 1);
    store.create(note("second")).expect("compacts and backs up");
    let backup_id = serde_json::from_str::<Value>(&read(&store.file)).expect("json")["journalId"].clone();
    store.create(note("third")).expect("journalled");
    let journal_text = read(&store.journal_file);
    let header: Value = serde_json::from_str(journal_text.split('\n').next().expect("header")).expect("json");
    let mut moved = header.clone();
    moved["journalId"] = json!("from a lost notes.json");
    let foreign = journal_text.replacen(&header.to_string(), &moved.to_string(), 1);
    fs::write(&store.journal_file, &foreign).expect("journal of the lost file");
    fs::write(&store.file, "{damaged").expect("damaged");
    assert_ne!(backup_id, json!("from a lost notes.json"));
    let reopened = bench.open();
    assert!(reopened.recovered_from_backup);
    assert_eq!(titles(&reopened), ["third", "second", "first"], "the journal is newer than the backup, so it is replayed on top");
    let kept = names_starting(&bench, "notes.journal.stale-");
    assert_eq!(kept.len(), 1);
    assert_eq!(read(&bench.dir.path().join(&kept[0])), foreign);
}

#[test]
fn a_damaged_notes_json_whose_journal_cannot_be_copied_aside_pauses_saving() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    bench.clock.tick(TEN_MINUTES + 1);
    store.create(note("second")).expect("backs up");
    fs::write(&store.journal_file, "{\"journalId\":\"other\",\"baseMtime\":0}\n{\"change\":[]}").expect("journal");
    fs::write(&store.file, "{damaged").expect("damaged");
    bench.refuse_moves_to(Some(".stale-"));
    let mut reopened = bench.open();
    assert_eq!(reopened.create(note("x")).expect_err("paused").code, "ESAVEBLOCKED");
    assert_eq!(read(&reopened.file), "{damaged");
}

#[test]
fn a_damaged_notes_json_whose_journal_copy_name_cannot_be_checked_opens_and_pauses_saving() {
    let bench = Bench::new();
    let mut store = compacted(&bench);
    bench.clock.tick(TEN_MINUTES + 1);
    store.create(note("second")).expect("backs up");
    let foreign = "{\"journalId\":\"other\",\"baseMtime\":0}\n{\"change\":[]}";
    fs::write(&store.journal_file, foreign).expect("journal");
    fs::write(&store.file, "{damaged").expect("damaged");
    *bench.faults.refused_checks.lock().expect("faults") = Some(".stale-");
    let mut reopened = bench.open();
    assert_eq!(reopened.create(note("x")).expect_err("paused").code, "ESAVEBLOCKED");
    assert_eq!(read(&reopened.file), "{damaged");
    assert_eq!(read(&reopened.journal_file), foreign);
}

#[test]
fn copies_set_aside_are_pruned_to_the_three_newest_under_thirty_days_old() {
    let bench = Bench::new();
    let day = 24 * 60 * 60 * 1000;
    bench.clock.tick(60 * day);
    let mut store = compacted(&bench);
    let now = store.now();
    let stale = |name: String| fs::write(bench.dir.path().join(name), "x").expect("copy");
    for at in [now - 40 * day, now - 4, now - 3, now - 2, now - 1] {
        stale(format!("notes.journal.stale-{at}"));
    }
    stale(format!("notes.json.outside-{}-1", now - 31 * day));
    stale(format!("notes.json.outside-{}", now - 1));
    stale("notes.journal.stale-before-merge".to_owned());
    stale("notes.json.outside-mine".to_owned());
    bench.clock.tick(TEN_MINUTES);
    store.create(note("compacts")).expect("save");
    assert_eq!(
        names_starting(&bench, "notes.journal.stale-"),
        [
            format!("notes.journal.stale-{}", now - 3),
            format!("notes.journal.stale-{}", now - 2),
            format!("notes.journal.stale-{}", now - 1),
            "notes.journal.stale-before-merge".to_owned()
        ],
        "a copy someone renamed is theirs and never pruned"
    );
    assert_eq!(names_starting(&bench, "notes.json.outside-"), [format!("notes.json.outside-{}", now - 1), "notes.json.outside-mine".to_owned()]);
}

fn doc(notes: Value) -> Map<String, Value> {
    json!({ "notes": notes, "folders": [], "settings": {} }).as_object().expect("object").clone()
}

fn ids(doc: &Map<String, Value>) -> Vec<&str> {
    doc["notes"].as_array().expect("notes").iter().map(|n| n["id"].as_str().unwrap_or("?")).collect()
}

#[test]
fn replay_puts_new_notes_first_in_the_order_they_were_made_and_updates_others_in_place() {
    let mut d = doc(json!([{ "id": "a" }, { "id": "b" }]));
    let records =
        Journal::parse("{\"journalId\":\"j\"}\n{\"change\":[{\"note\":{\"id\":\"x\"}}]}\n{\"change\":[{\"note\":{\"id\":\"y\"}},{\"note\":{\"id\":\"b\",\"title\":\"B\"}}]}")
            .records;
    let touched = journal::replay(&mut d, &records, false);
    assert_eq!(ids(&d), ["y", "x", "a", "b"]);
    assert_eq!(d["notes"][3]["title"], json!("B"));
    let mut touched: Vec<String> = touched.into_iter().collect();
    touched.sort();
    assert_eq!(touched, ["b", "x", "y"]);
}

#[test]
fn replay_drops_and_brings_back_by_id_and_skips_lines_it_cannot_read() {
    let mut d = doc(json!([{ "id": "a" }, { "id": "b" }, "junk", { "title": "no id" }]));
    let text = "{\"journalId\":\"j\"}\nnot json\n{\"change\":[{\"drop\":\"a\"},{\"drop\":\"b\"},{\"note\":{\"id\":\"b\",\"v\":2}}]}\n[1]\n{\"change\":[{\"folders\":[{\"id\":\"f\"}]},{\"settings\":{\"theme\":\"dark\"}},{\"vaults\":\"no\"},{\"note\":[]}]}";
    let parsed = Journal::parse(text);
    assert_eq!(parsed.journal_id.as_deref(), Some("j"));
    journal::replay(&mut d, &parsed.records, false);
    assert_eq!(ids(&d), ["b", "?", "?"]);
    assert_eq!(d["notes"][0]["v"], json!(2));
    assert_eq!(d["folders"], json!([{ "id": "f" }]));
    assert_eq!(d["settings"], json!({ "theme": "dark" }));
    assert_eq!(d.get("vaults"), None, "a non-array vaults record is ignored");
}

#[test]
fn replay_keeps_a_newer_base_row_only_when_the_base_was_edited() {
    let base = json!([{ "id": "a", "updatedAt": 20, "title": "base" }]);
    let records = Journal::parse("{\"journalId\":\"j\"}\n{\"change\":[{\"note\":{\"id\":\"a\",\"updatedAt\":10,\"title\":\"journal\"}}]}").records;
    let mut untouched = doc(base.clone());
    journal::replay(&mut untouched, &records, false);
    assert_eq!(untouched["notes"][0]["title"], json!("journal"));
    let mut edited = doc(base);
    journal::replay(&mut edited, &records, true);
    assert_eq!(edited["notes"][0]["title"], json!("base"));
}

#[test]
fn a_journal_without_a_readable_header_has_no_id() {
    for text in ["", "\n\n", "[]\n{\"change\":[]}", "{\"journalId\":5}", "not json"] {
        assert_eq!(Journal::parse(text).journal_id, None, "{text:?}");
    }
    let headless = Journal::parse("{\"change\":[]}\n{\"change\":[]}");
    assert_eq!(headless.header, None);
    assert_eq!(headless.records.len(), 2, "a first line that is a record stays a record");
    let header = Journal::header_text("id", 12, 1_734_567_890_123.456_7);
    let parsed = Journal::parse(&header);
    assert_eq!(parsed.header_number("baseSize"), Some(12.0));
    assert_eq!(parsed.header_number("baseMtime"), Some(1_734_567_890_123.456_7));
}

proptest! {
    #![proptest_config(Config { cases: 4000, rng_seed: RngSeed::Fixed(0x2026_1218), failure_persistence: None, ..Config::default() })]

    #[test]
    fn a_header_reads_back_the_exact_file_time_it_was_written_with(secs in 0u64..8_000_000_000, hundred_ns in 0u32..10_000_000, size in any::<u64>()) {
        let mtime = notes_core::disk::mtime_ms(std::time::UNIX_EPOCH + std::time::Duration::new(secs, hundred_ns * 100));
        let parsed = Journal::parse(&Journal::header_text("id", size, mtime));
        prop_assert_eq!(parsed.header_number("baseMtime"), Some(mtime));
        prop_assert_eq!(parsed.header.as_ref().and_then(|h| h["baseSize"].as_u64()), Some(size));
    }
}

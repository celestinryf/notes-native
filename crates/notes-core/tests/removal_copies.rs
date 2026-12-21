use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use notes_core::disk::{Disk, RealDisk};
use notes_core::store::{ScanOpts, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};
use tempfile::TempDir;

#[path = "support/library.rs"]
mod library;
use library::Bench;

const RECORD: &str = "removal-copies.json";

struct Setup {
    bench: Bench,
    vault: TempDir,
    store: Store,
    vault_id: String,
}

fn leaked(part: String) -> &'static str {
    Box::leak(part.into_boxed_str())
}

impl Setup {
    fn new(files: &[(&str, &str)]) -> Self {
        let bench = Bench::new();
        let vault = tempfile::Builder::new().prefix("removal-vault-").tempdir().expect("a vault");
        for (name, text) in files {
            fs::write(vault.path().join(name), text).expect("a vault file");
        }
        let mut store = bench.open();
        let vault_id = store.add_vault(&json!({ "path": vault.path() })).expect("vault").id;
        let mut setup = Self { bench, vault, store, vault_id };
        setup.scan();
        setup
    }

    fn scan(&mut self) {
        self.store.scan_vault(&self.vault_id, &ScanOpts::default()).expect("scan").expect("the vault");
    }

    fn reopen(&mut self) {
        self.bench.clock.tick(1000);
        self.store = self.bench.open();
    }

    fn id_of(&self, name: &str) -> String {
        let path = self.vault.path().join(name);
        self.store.library.notes.iter().find(|n| n.file_path.as_deref().is_some_and(|p| Path::new(p) == path)).map(|n| n.id.clone()).unwrap_or_else(|| panic!("no note for {name}"))
    }

    fn has_text(&self, text: &str) -> bool {
        self.store.library.notes.iter().any(|n| n.body.contains(text))
    }

    fn record_path(&self) -> PathBuf {
        self.bench.dir.path().join(RECORD)
    }

    fn record(&self) -> Option<Value> {
        fs::read_to_string(self.record_path()).ok().map(|t| serde_json::from_str(&t).expect("the record is JSON"))
    }

    fn states(&self) -> Vec<String> {
        self.record().and_then(|r| r.as_array().map(|list| list.iter().map(|c| c["state"].as_str().expect("state").to_owned()).collect())).unwrap_or_default()
    }

    fn copies(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.vault.path())
            .expect("vault")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".notes-removed"))
            .collect();
        names.sort();
        names
    }

    fn refuse_removes(&self, part: Option<&'static str>) {
        *self.bench.faults.refused_removes.lock().expect("faults") = part;
    }

    fn refuse_writes(&self, part: Option<(&'static str, usize)>) {
        *self.bench.faults.refused_writes.lock().expect("faults") = part;
    }

    fn refuse_moves(&self, part: Option<&'static str>) {
        self.bench.refuse_moves_to(part);
    }
}

#[test]
fn a_copy_whose_removal_fails_after_a_good_save_is_removed_by_the_next_save() {
    let mut s = Setup::new(&[("Plan.md", "plan text\n"), ("Keep.md", "keep\n")]);
    let id = s.id_of("Plan.md");
    s.refuse_removes(Some("notes-removed"));
    assert!(s.store.destroy(&id).expect("the delete lands"));
    assert_eq!(s.copies(), [".Plan.md.notes-removed"], "the removal failed, so the copy stays");
    assert_eq!(s.states(), ["committed"]);
    s.store.save().expect("save");
    assert_eq!(s.copies(), [".Plan.md.notes-removed"], "still refused");
    s.refuse_removes(None);
    s.store.save().expect("save");
    assert_eq!(s.copies(), Vec::<String>::new());
    assert_eq!(s.record(), None, "an empty record leaves no file");
}

#[test]
fn a_copy_left_when_the_app_stopped_after_the_save_is_removed_at_the_next_load() {
    let mut s = Setup::new(&[("Plan.md", "plan text\n")]);
    let id = s.id_of("Plan.md");
    s.refuse_removes(Some("notes-removed"));
    assert!(s.store.destroy(&id).expect("the delete lands"));
    assert_eq!(s.copies().len(), 1);
    s.refuse_removes(None);
    s.reopen();
    assert_eq!(s.copies(), Vec::<String>::new());
    assert_eq!(s.record(), None);
}

#[test]
fn a_copy_that_could_not_go_back_is_kept_through_saves_loads_and_scans_and_comes_back_once_its_path_is_free() {
    let mut s = Setup::new(&[("Plan.md", "the only plan text\n"), ("Keep.md", "keep\n")]);
    let id = s.id_of("Plan.md");
    s.refuse_writes(Some(("notes.json", 0)));
    s.refuse_moves(Some(leaked(format!("{MAIN_SEPARATOR}Plan.md"))));
    assert!(s.store.destroy(&id).is_err(), "the save fails");
    assert_eq!(s.copies(), [".Plan.md.notes-removed"]);
    assert_eq!(s.states(), ["kept"]);
    s.refuse_writes(None);
    s.refuse_moves(None);
    let original = s.vault.path().join("Plan.md");
    fs::write(&original, "a new file took the name\n").expect("taken");
    for _ in 0..3 {
        s.store.save().expect("the full save that persists the delete");
        s.reopen();
        s.scan();
        assert_eq!(s.states(), ["kept"]);
        assert_eq!(fs::read_to_string(s.vault.path().join(".Plan.md.notes-removed")).expect("copy"), "the only plan text\n");
    }
    fs::remove_file(&original).expect("free the name");
    s.store.save().expect("save");
    assert_eq!(s.copies(), Vec::<String>::new());
    assert_eq!(fs::read_to_string(&original).expect("back"), "the only plan text\n");
    assert_eq!(s.record(), None);
    s.scan();
    assert!(s.has_text("the only plan text"), "the scan finds the text again");
}

fn plant(s: &Setup, name: &str, text: &str, state: &str, note_id: &str) {
    let copy = s.vault.path().join(format!(".{name}.notes-removed"));
    fs::write(&copy, text).expect("copy");
    let stamp = RealDisk.stamp(&copy).expect("stamp");
    let record =
        json!([{ "copy": copy, "from": s.vault.path().join(name), "noteId": note_id, "vaultId": s.vault_id, "size": stamp.size, "mtime": stamp.mtime_ms, "state": state }]);
    fs::write(s.record_path(), record.to_string()).expect("record");
}

#[test]
fn a_pending_copy_at_load_goes_back_when_its_note_is_still_saved_and_is_removed_when_it_is_not() {
    let mut s = Setup::new(&[("Plan.md", "plan text\n"), ("Gone.md", "gone text\n")]);
    let plan = s.id_of("Plan.md");
    fs::rename(s.vault.path().join("Plan.md"), s.vault.path().join(".Plan.md.notes-removed")).expect("aside");
    plant(&s, "Plan.md", "plan text\n", "pending", &plan);
    s.reopen();
    assert_eq!(fs::read_to_string(s.vault.path().join("Plan.md")).expect("back"), "plan text\n", "the save never landed, so the text goes back");
    assert_eq!((s.copies(), s.record()), (Vec::new(), None));

    plant(&s, "Gone.md", "gone text\n", "pending", "a-note-no-longer-saved");
    fs::remove_file(s.vault.path().join("Gone.md")).expect("the delete moved it");
    s.reopen();
    assert_eq!((s.copies(), s.record()), (Vec::new(), None), "the save landed, so the copy goes");
}

#[test]
fn a_users_own_removed_looking_file_is_never_touched() {
    let mut s = Setup::new(&[("Plan.md", "plan\n"), ("x.md", "x\n")]);
    let own = s.vault.path().join(".x.md.notes-removed");
    fs::write(&own, "mine\n").expect("own");
    let id = s.id_of("Plan.md");
    assert!(s.store.destroy(&id).expect("destroy"));
    s.store.save().expect("save");
    s.reopen();
    s.scan();
    let x = s.id_of("x.md");
    assert!(s.store.destroy(&x).expect("destroy x"));
    s.reopen();
    assert_eq!(fs::read_to_string(&own).expect("still there"), "mine\n");
    assert_eq!(s.copies(), [".x.md.notes-removed"], "the delete used another name for its own copy and removed it");
}

#[test]
fn a_recorded_copy_changed_after_the_move_is_left_on_disk() {
    let mut s = Setup::new(&[("Plan.md", "plan\n")]);
    let id = s.id_of("Plan.md");
    s.refuse_removes(Some("notes-removed"));
    assert!(s.store.destroy(&id).expect("destroy"));
    fs::write(s.vault.path().join(".Plan.md.notes-removed"), "someone wrote more here\n").expect("changed");
    s.refuse_removes(None);
    s.store.save().expect("save");
    assert_eq!(s.copies(), [".Plan.md.notes-removed"]);
    assert_eq!(s.record(), None, "the entry is dropped, the file is left");
}

#[test]
fn delete_forever_fails_before_touching_the_file_when_the_record_cannot_be_written() {
    let mut s = Setup::new(&[("Plan.md", "plan\n")]);
    let id = s.id_of("Plan.md");
    s.bench.fail_writes(true);
    s.refuse_moves(Some(leaked(format!("{MAIN_SEPARATOR}Plan.md"))));
    assert!(s.store.destroy(&id).is_err(), "the record is the first write, so nothing moves");
    s.bench.fail_writes(false);
    s.refuse_moves(None);
    assert_eq!(fs::read_to_string(s.vault.path().join("Plan.md")).expect("untouched"), "plan\n");
    assert!(s.store.get(&id).is_some());
    assert_eq!(s.copies(), Vec::<String>::new());
}

#[test]
fn a_damaged_record_loads_as_empty_and_cleans_nothing() {
    let mut s = Setup::new(&[("Plan.md", "plan\n")]);
    let copy = s.vault.path().join(".Plan.md.notes-removed");
    fs::write(&copy, "plan\n").expect("copy");
    fs::write(s.record_path(), "{ not json").expect("damaged");
    s.reopen();
    s.store.save().expect("save");
    s.scan();
    assert!(copy.exists());
    assert_eq!(fs::read_to_string(s.record_path()).expect("record"), "{ not json");
}

#[test]
fn an_undo_that_moves_the_copy_back_drops_its_entry() {
    let mut s = Setup::new(&[("Plan.md", "plan\n")]);
    let id = s.id_of("Plan.md");
    s.refuse_writes(Some(("notes.json", 0)));
    assert!(s.store.destroy(&id).is_err());
    assert_eq!(fs::read_to_string(s.vault.path().join("Plan.md")).expect("back"), "plan\n");
    assert_eq!((s.copies(), s.record()), (Vec::new(), None));
}

#[test]
fn a_save_that_fails_with_the_record_unwritable_in_the_undo_still_keeps_the_text_at_the_next_load() {
    let mut s = Setup::new(&[("Plan.md", "the only text\n")]);
    let id = s.id_of("Plan.md");
    s.refuse_writes(Some(("notes.json", 0)));
    s.refuse_moves(Some(leaked(format!("{MAIN_SEPARATOR}Plan.md"))));
    *s.bench.faults.refused_writes.lock().expect("faults") = Some(("json", 1));
    assert!(s.store.destroy(&id).is_err());
    assert_eq!(s.states(), ["pending"], "the undo could not write the record");
    s.refuse_writes(None);
    s.reopen();
    assert_eq!(s.states(), ["kept"], "the note is still saved, so the save never landed");
    assert_eq!(fs::read_to_string(s.vault.path().join(".Plan.md.notes-removed")).expect("copy"), "the only text\n");
    s.refuse_moves(None);
    s.store.save().expect("save");
    assert_eq!(fs::read_to_string(s.vault.path().join("Plan.md")).expect("back"), "the only text\n");
}

#[derive(Debug, Clone)]
enum Op {
    Destroy(usize),
    FailSaves(bool),
    FailRemovals(bool),
    FailMovesBack(bool),
    Save,
    Reopen,
    Scan,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => any::<usize>().prop_map(Op::Destroy),
        1 => any::<bool>().prop_map(Op::FailSaves),
        1 => any::<bool>().prop_map(Op::FailRemovals),
        1 => any::<bool>().prop_map(Op::FailMovesBack),
        1 => Just(Op::Save),
        1 => Just(Op::Reopen),
        1 => Just(Op::Scan),
    ]
}

fn texts_on_disk(dir: &Path) -> HashSet<String> {
    fs::read_dir(dir).expect("vault").filter_map(|e| fs::read_to_string(e.expect("entry").path()).ok()).collect()
}

proptest! {
    #![proptest_config(Config { cases: 48, rng_seed: RngSeed::Fixed(0x2026_1224), failure_persistence: None, ..Config::default() })]

    #[test]
    fn no_only_copy_of_a_text_is_removed_and_no_recorded_copy_outlives_the_failures(ops in prop::collection::vec(op(), 1..30)) {
        let names: Vec<String> = (0..6).map(|i| format!("n{i}.md")).collect();
        let files: Vec<(&str, String)> = names.iter().map(|n| (n.as_str(), format!("text of {n}\n"))).collect();
        let mut s = Setup::new(&files.iter().map(|(n, t)| (*n, t.as_str())).collect::<Vec<_>>());
        let move_back = leaked(format!("{MAIN_SEPARATOR}n"));
        let mut deleted: HashSet<String> = HashSet::new();
        let text_of: HashMap<String, String> = files.iter().map(|(n, t)| ((*n).to_owned(), t.clone())).collect();
        for o in ops {
            match o {
                Op::Destroy(i) => {
                    let live: Vec<String> = names.iter().filter(|n| s.store.library.notes.iter().any(|note| note.file_path.as_deref().is_some_and(|p| Path::new(p) == s.vault.path().join(n)))).cloned().collect();
                    if let Some(name) = live.get(i % live.len().max(1)) {
                        let id = s.id_of(name);
                        if s.store.destroy(&id).unwrap_or(false) {
                            deleted.insert(name.clone());
                        }
                    }
                }
                Op::FailSaves(on) => s.refuse_writes(on.then_some(("notes.json", 0))),
                Op::FailRemovals(on) => s.refuse_removes(on.then_some("notes-removed")),
                Op::FailMovesBack(on) => s.refuse_moves(on.then_some(move_back)),
                Op::Save => { let _ = s.store.save(); }
                Op::Reopen => s.reopen(),
                Op::Scan => { let _ = s.store.scan_vault(&s.vault_id, &ScanOpts::default()); }
            }
            let on_disk = texts_on_disk(s.vault.path());
            for (name, text) in &text_of {
                prop_assert!(deleted.contains(name) || on_disk.contains(text), "{} lost its only text", name);
            }
        }
        s.refuse_writes(None);
        s.refuse_removes(None);
        s.refuse_moves(None);
        s.store.save().expect("save");
        s.reopen();
        s.store.save().expect("save");
        prop_assert_eq!(s.record(), None);
        prop_assert_eq!(s.copies(), Vec::<String>::new());
    }
}

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use notes_core::disk::RealDisk;
use notes_core::store::{NoteInput, Store, StoreError};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::library::Bench;
use super::{edit, note, rebody, refolder, retitle, root_of, s, temp, text};

const EVERY_CHECK: &str = "";

fn refuse_checks_of(bench: &Bench, name_part: Option<&'static str>) {
    *bench.faults.refused_checks.lock().expect("faults") = name_part;
}

struct Shelf {
    bench: Bench,
    store: Store,
    dir: TempDir,
    target: String,
    unfiled: String,
    source: String,
    moving: String,
    binned: String,
    old_folder: String,
    moving_folder: String,
    lifted_folder: String,
}

impl Shelf {
    fn new() -> Self {
        let bench = Bench::new();
        let mut store = bench.open();
        let unfiled = store.create(note(Some("Plan"), "written before the notes folder")).expect("unfiled").id.clone();
        let dir = temp("notes-shelf-");
        store.add_home_vault(&s(dir.path())).expect("home");
        let target = store.create_folder("To", None).expect("to").id;
        let from = store.create_folder("From", None).expect("from").id;
        let old_folder = store.create_folder("Old", Some(&target)).expect("old").id;
        let moving_folder = store.create_folder("Plan", Some(&from)).expect("plan folder").id;
        let lifted_folder = store.create_folder("Lifted", Some(&target)).expect("lifted").id;
        let mut add = |title: &str, folder: &str| store.create(NoteInput { folder_id: Some(folder.to_owned()), ..note(Some(title), title) }).expect("note").id.clone();
        let source = add("Source", &target);
        let moving = add("Plan", &from);
        let binned = add("Plan", &target);
        add("Above", &lifted_folder);
        add("Plan", &lifted_folder);
        add("Zinnias", &lifted_folder);
        store.trash(&binned).expect("trash");
        let shelf = Self { bench, store, dir, target, unfiled, source, moving, binned, old_folder, moving_folder, lifted_folder };
        for taken in ["Plan", "Plan 2", "Plan 3"] {
            fs::write(shelf.at(&["To", &format!("{taken}.md")]), "taken").expect("a note in the way");
            fs::create_dir(shelf.at(&["To", taken])).expect("a folder in the way");
            fs::write(shelf.at(&[".trash", &format!("{taken}.md")]), "in the bin").expect("a trashed note in the way");
        }
        for taken in ["localhost 3000", "localhost 3000 2", "localhost 3000 3"] {
            fs::write(shelf.at(&["To", &format!("{taken}.url")]), "taken").expect("a page in the way");
        }
        for taken in [".Source.md", ".Source.md 2", ".Source.md 3"] {
            fs::write(shelf.at(&["To", &format!("{taken}.notes-removed")]), "taken").expect("a copy in the way");
        }
        shelf
    }

    fn at(&self, parts: &[&str]) -> PathBuf {
        parts.iter().fold(self.dir.path().to_path_buf(), |p, part| p.join(part))
    }

    fn files(&self) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        let mut found = BTreeMap::new();
        let mut dirs = vec![self.dir.path().to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).expect("read dir") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    dirs.push(path.clone());
                    found.insert(path, None);
                } else {
                    let bytes = fs::read(&path).expect("read");
                    found.insert(path, Some(bytes));
                }
            }
        }
        found
    }

    fn library(&self, store: &Store) -> [Value; 4] {
        let doc = store.serialize();
        ["notes", "folders", "vaults", "settings"].map(|key| doc[key].clone())
    }
}

struct Change {
    name: &'static str,
    fourth_name: &'static str,
    lands_at: &'static [&'static str],
    run: fn(&mut Shelf) -> Result<(), StoreError>,
}

const CHANGES: &[Change] = &[
    Change {
        name: "create",
        fourth_name: "Plan 4.md",
        lands_at: &["To", "Plan 4.md"],
        run: |h| h.store.create(NoteInput { folder_id: Some(h.target.clone()), ..note(Some("Plan"), "new") }).map(drop),
    },
    Change { name: "title change", fourth_name: "Plan 4.md", lands_at: &["To", "Plan 4.md"], run: |h| h.store.update(&h.source, retitle("Plan")).map(drop) },
    Change { name: "move a note", fourth_name: "Plan 4.md", lands_at: &["To", "Plan 4.md"], run: |h| h.store.update(&h.moving, refolder(Some(&h.target))).map(drop) },
    Change { name: "adopt", fourth_name: "Plan 4.md", lands_at: &["To", "Plan 4.md"], run: |h| h.store.update(&h.unfiled, refolder(Some(&h.target))).map(drop) },
    Change { name: "trash", fourth_name: "Plan 4.md", lands_at: &[".trash", "Plan 4.md"], run: |h| h.store.trash(&h.moving).map(drop) },
    Change { name: "restore", fourth_name: "Plan 4.md", lands_at: &["To", "Plan 4.md"], run: |h| h.store.restore(&h.binned).map(drop) },
    Change { name: "create_folder", fourth_name: "Plan 4", lands_at: &["To", "Plan 4"], run: |h| h.store.create_folder("Plan", Some(&h.target)).map(drop) },
    Change { name: "rename_folder", fourth_name: "Plan 4", lands_at: &["To", "Plan 4"], run: |h| h.store.rename_folder(&h.old_folder, "Plan").map(drop) },
    Change {
        name: "move_folder",
        fourth_name: "Plan 4",
        lands_at: &["To", "Plan 4"],
        run: |h| h.store.move_folder(&h.moving_folder, Some(&h.target)).map(|moved| moved.map(drop).expect("a folder that may move")),
    },
    Change {
        name: "delete_folder",
        fourth_name: "Plan 4.md",
        lands_at: &["To", "Plan 4.md"],
        run: |h| h.store.delete_folder(&h.lifted_folder).map(|deleted| deleted.expect("the folder").map(drop).expect("a folder that may go")),
    },
    Change {
        name: "create_web_link",
        fourth_name: "localhost 3000 4",
        lands_at: &["To", "localhost 3000 4.url"],
        run: |h| h.store.create_web_link("http://localhost:3000/", Some(&h.target)).map(drop),
    },
];

fn refused_and_unchanged(shelf: &mut Shelf, change: &Change, refused: &'static str) {
    let name = change.name;
    let (files, library) = (shelf.files(), shelf.library(&shelf.store));
    refuse_checks_of(&shelf.bench, Some(refused));
    let err = (change.run)(shelf).expect_err(name);
    refuse_checks_of(&shelf.bench, None);
    assert_eq!(err.code, "EPERM", "{name}: {err}");
    assert_eq!(shelf.files(), files, "{name}: the disk is as before");
    assert_eq!(shelf.library(&shelf.store), library, "{name}: the library is as before");
    let again = shelf.bench.open();
    assert_eq!(shelf.library(&again), library, "{name}: so is the saved library");
}

#[test]
fn a_change_in_a_folder_that_cannot_be_checked_stops_with_an_error_and_changes_nothing() {
    for change in CHANGES {
        refused_and_unchanged(&mut Shelf::new(), change, EVERY_CHECK);
    }
}

#[test]
fn a_check_that_fails_after_three_taken_names_stops_the_change_and_it_works_once_the_folder_reads_again() {
    for change in CHANGES {
        let mut shelf = Shelf::new();
        assert!(!shelf.at(change.lands_at).exists());
        refused_and_unchanged(&mut shelf, change, change.fourth_name);
        (change.run)(&mut shelf).expect(change.name);
        assert!(shelf.at(change.lands_at).exists(), "{} takes the fourth name", change.name);
    }
}

#[test]
fn a_change_that_cannot_check_a_folder_it_would_make_leaves_no_folder_behind() {
    let bench = Bench::new();
    let mut store = bench.open();
    let dir = temp("notes-shelf-bin-");
    store.add_home_vault(&s(dir.path())).expect("home");
    let n = store.create(note(Some("Plan"), "words")).expect("note").id.clone();
    for refused in [EVERY_CHECK, ".trash", "Plan.md"] {
        refuse_checks_of(&bench, Some(refused));
        store.trash(&n).expect_err("the trash folder cannot be checked");
        refuse_checks_of(&bench, None);
        assert!(!store.get(&n).expect("note").is_trashed());
        assert_eq!(text(dir.path().join("Plan.md")), "words");
        assert!(!dir.path().join(".trash").exists(), "{refused:?}: no empty trash folder stays");
    }
    store.trash(&n).expect("trash");
    assert_eq!(text(dir.path().join(".trash").join("Plan.md")), "words");
}

#[test]
fn a_folder_delete_that_fails_partway_puts_back_the_files_it_already_moved() {
    for moved_first in 0..3 {
        let mut shelf = Shelf::new();
        let folder = shelf.store.create_folder("Seeds", None).expect("folder").id;
        for title in ["Basil", "Mint", "Sage"] {
            shelf.store.create(NoteInput { folder_id: Some(folder.clone()), ..note(Some(title), title) }).expect("note");
        }
        let (files, library) = (shelf.files(), shelf.library(&shelf.store));
        *shelf.bench.faults.checks_before_one_fails.lock().expect("faults") = Some(moved_first);
        assert_eq!(shelf.store.delete_folder(&folder).expect_err("one name cannot be checked").code, "EPERM");
        assert_eq!(shelf.files(), files, "{moved_first} files had moved");
        assert_eq!(shelf.library(&shelf.store), library);
        shelf.store.delete_folder(&folder).expect("delete").expect("found").expect("deleted");
        assert!(shelf.at(&["Sage.md"]).exists() && !shelf.at(&["Seeds"]).exists());
    }
}

#[test]
fn a_numbered_note_retitled_to_its_plain_name_stops_when_that_name_cannot_be_checked_but_still_saves_its_text() {
    let mut shelf = Shelf::new();
    fs::write(shelf.at(&["Trip.md"]), "taken").expect("a note in the way");
    let trip = shelf.store.create(note(Some("Trip 2"), "words")).expect("trip").id.clone();
    let (files, library) = (shelf.files(), shelf.library(&shelf.store));
    refuse_checks_of(&shelf.bench, Some(EVERY_CHECK));
    assert_eq!(shelf.store.update(&trip, retitle("Trip")).expect_err("the plain name cannot be checked").code, "EPERM");
    assert_eq!(shelf.files(), files);
    assert_eq!(shelf.library(&shelf.store), library);
    refuse_checks_of(&shelf.bench, None);
    shelf.store.update(&trip, retitle("Trip")).expect("retitled beside the other one");
    refuse_checks_of(&shelf.bench, Some(EVERY_CHECK));
    edit(&mut shelf.store, &trip, rebody("more words"));
    refuse_checks_of(&shelf.bench, None);
    assert_eq!(text(shelf.at(&["Trip 2.md"])), "more words");
}

#[test]
fn a_rename_by_capitals_only_stops_when_the_name_cannot_be_checked() {
    let mut shelf = Shelf::new();
    let garden = temp("notes-shelf-vault-");
    let vault = shelf.store.add_vault(&json!({ "path": garden.path() })).expect("vault").id;
    let root = root_of(&shelf.store, &vault);
    let seeds = shelf.store.create_vault_note(&root.id, note(Some("Seeds"), "basil")).expect("seeds");
    let (files, library) = (shelf.files(), shelf.library(&shelf.store));
    refuse_checks_of(&shelf.bench, Some(EVERY_CHECK));
    shelf.bench.faults.unmatched_entries.store(true, Ordering::SeqCst);
    assert_eq!(shelf.store.update(&seeds.id, retitle("SEEDS")).expect_err("a note").code, "EPERM");
    assert_eq!(shelf.store.rename_folder(&shelf.old_folder, "OLD").expect_err("a folder").code, "EPERM");
    refuse_checks_of(&shelf.bench, None);
    assert_eq!(shelf.files(), files);
    assert_eq!(fs::read_dir(garden.path()).expect("vault").map(|e| e.expect("entry").file_name()).collect::<Vec<_>>(), ["Seeds.md"]);
    assert_eq!(shelf.library(&shelf.store), library);
}

#[test]
fn deleting_forever_stops_when_the_name_for_the_set_aside_file_cannot_be_checked() {
    let forever = Change { name: "destroy", fourth_name: ".Source.md 4.notes-removed", lands_at: &[], run: |h| h.store.destroy(&h.source).map(drop) };
    for refused in [EVERY_CHECK, forever.fourth_name] {
        let mut shelf = Shelf::new();
        refused_and_unchanged(&mut shelf, &forever, refused);
        (forever.run)(&mut shelf).expect("destroy");
        assert!(!shelf.at(&["To", "Source.md"]).exists());
        assert!(!shelf.at(&["To", forever.fourth_name]).exists());
    }
}

#[test]
fn a_note_whose_name_comes_from_its_first_line_keeps_its_file_name_and_saves_the_text_when_the_new_name_cannot_be_checked() {
    let mut shelf = Shelf::new();
    let shopping = shelf.store.create(note(None, "Shopping\n")).expect("shopping").id.clone();
    refuse_checks_of(&shelf.bench, Some("Groceries"));
    let saved = shelf.store.update(&shopping, rebody("Groceries\n")).expect("the text is saved").expect("found");
    assert_eq!(saved.body, "Groceries\n");
    assert_eq!(text(shelf.at(&["Shopping.md"])), "Groceries\n");
    refuse_checks_of(&shelf.bench, None);
    edit(&mut shelf.store, &shopping, rebody("Groceries\n- eggs\n"));
    assert_eq!(text(shelf.at(&["Groceries.md"])), "Groceries\n- eggs\n", "the next save gives the file its name");
    assert!(!shelf.at(&["Shopping.md"]).exists());
}

#[test]
fn a_folder_replaced_by_a_file_stops_a_title_change_on_a_real_disk() {
    let bench = Bench::new();
    let mut store = bench.open().with_disk(Arc::new(RealDisk));
    let dir = temp("notes-shelf-file-");
    store.add_home_vault(&s(dir.path())).expect("home");
    let folder = store.create_folder("To", None).expect("to").id;
    let n = store.create(NoteInput { folder_id: Some(folder), ..note(Some("Source"), "x") }).expect("note");
    fs::remove_dir_all(dir.path().join("To")).expect("the folder goes away");
    fs::write(dir.path().join("To"), "a file").expect("a file takes its place");
    store.update(&n.id, retitle("Plan")).expect_err("the name cannot be checked");
    let now = store.get(&n.id).expect("note");
    assert_eq!((now.title.as_str(), &now.file_path), ("Source", &n.file_path));
    assert_eq!(text(dir.path().join("To")), "a file");
}

#[test]
fn moving_the_library_into_a_folder_whose_names_cannot_be_checked_writes_no_notes() {
    for (refused, taken) in [("Plan", 0), ("Plan 4", 3), ("Work", 0), ("Work 4", 3)] {
        let bench = Bench::new();
        let mut store = bench.open();
        store.create_folder("Work", None).expect("folder");
        store.create(note(Some("Plan"), "words")).expect("note");
        let parent = temp("notes-shelf-move-");
        let dir = parent.path().join("Notes");
        fs::create_dir(&dir).expect("notes folder");
        for n in 1..=taken {
            let number = if n == 1 { String::new() } else { format!(" {n}") };
            fs::write(dir.join(format!("Plan{number}.md")), "taken").expect("a note in the way");
            fs::create_dir(dir.join(format!("Work{number}"))).expect("a folder in the way");
        }
        let before = store.serialize();
        refuse_checks_of(&bench, Some(refused));
        let err = store.move_into_home(&s(&dir)).expect_err(refused);
        refuse_checks_of(&bench, None);
        assert_eq!(err.code, "EPERM", "{refused}: {err}");
        for key in ["notes", "folders", "vaults"] {
            assert_eq!(store.serialize()[key], before[key], "{refused}: {key}");
        }
        assert_eq!(fs::read_dir(&dir).expect("dir").count(), taken * 2, "{refused}: nothing was written");
        store.move_into_home(&s(&dir)).expect("the move works once the folder reads again");
        let free = if taken == 0 { "Plan.md" } else { "Plan 4.md" };
        assert_eq!(text(dir.join(free)), "words");
    }
}

fn numbered(n: u32) -> String {
    if n == 1 { "Plan.md".to_owned() } else { format!("Plan {n}.md") }
}

fn created_beside(existing: &[String]) -> String {
    let dir = temp("notes-shelf-names-");
    for name in existing {
        fs::write(dir.path().join(name), "taken").expect("a note in the way");
    }
    let bench = Bench::new();
    let mut store = bench.open();
    let vault = store.add_vault(&json!({ "path": dir.path() })).expect("vault").id;
    let root = root_of(&store, &vault);
    let created = store.create_vault_note(&root.id, note(Some("Plan"), "new")).expect("create");
    let path = created.file_path.as_deref().expect("file");
    assert_eq!(text(path), "new");
    for name in existing {
        assert_eq!(text(dir.path().join(name)), "taken");
    }
    Path::new(path).file_name().expect("name").to_string_lossy().into_owned()
}

#[test]
fn a_folder_with_name_to_name_5_gives_name_6() {
    let taken: Vec<String> = (1..=5).map(numbered).collect();
    assert_eq!(created_beside(&taken), "Plan 6.md");
}

proptest! {
    #![proptest_config(Config { cases: 128, rng_seed: RngSeed::Fixed(0x2026_1228), failure_persistence: None, ..Config::default() })]

    #[test]
    fn a_new_name_is_the_lowest_number_that_is_free(
        taken in prop::collection::btree_set(1u32..14, 0..13),
        beside in prop::sample::subsequence(vec!["Plan0.md", "Plan 02.md", "Plan 1.md", "Plan 2.txt", "Plans.md", "Plan 15"], 0..=6),
    ) {
        let existing: BTreeSet<String> = taken.iter().map(|n| numbered(*n)).chain(beside.into_iter().map(str::to_owned)).collect();
        let name = created_beside(&existing.iter().cloned().collect::<Vec<_>>());
        prop_assert!(!existing.contains(&name));
        let lowest = (1..).find(|n| !taken.contains(n)).expect("a free number");
        prop_assert_eq!(name, numbered(lowest));
    }
}

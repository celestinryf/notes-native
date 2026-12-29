use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use notes_core::model::Note;
use notes_core::recycle_bin::{Bin, Recycled};
use notes_core::store::{Counts, ListOpts, NoteInput, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use tempfile::TempDir;

#[path = "support/library.rs"]
mod library;
use library::Bench;

struct KeepBin;

impl Bin for KeepBin {
    fn recycle(&self, _: &str) -> Recycled {
        Recycled::Kept
    }

    fn name(&self) -> &'static str {
        "Recycle Bin"
    }
}

fn set(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn add(store: &mut Store, title: &str) -> String {
    store.create(NoteInput { title: Some(title.to_owned()), body: Some(format!("{title} text")), ..NoteInput::default() }).expect("create").id.clone()
}

fn trashed(store: &mut Store, title: &str) -> String {
    let id = add(store, title);
    store.trash(&id).expect("trash");
    id
}

fn notes(store: &Store) -> Vec<Arc<Note>> {
    store.library.notes.clone()
}

struct Home {
    bench: Bench,
    dir: TempDir,
    store: Store,
}

impl Home {
    fn new() -> Self {
        let bench = Bench::new();
        let dir = tempfile::Builder::new().prefix("destroy-home-").tempdir().expect("home");
        let mut store = bench.open().with_bin(Arc::new(KeepBin));
        store.add_home_vault(&dir.path().to_string_lossy()).expect("a home folder");
        Self { bench, dir, store }
    }

    fn in_trash(&self) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(self.dir.path().join(".trash")).expect("the trash folder").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn refuse_moves(&self, part: Option<&'static str>) {
        self.bench.refuse_moves_to(part);
    }
}

fn file_of(store: &Store, id: &str) -> PathBuf {
    PathBuf::from(store.get(id).and_then(|n| n.file_path.clone()).expect("a file"))
}

#[test]
fn only_the_named_notes_that_are_in_the_trash_go() {
    let bench = Bench::new();
    let mut store = bench.open();
    let live = add(&mut store, "Live");
    let a = trashed(&mut store, "A");
    let b = trashed(&mut store, "B");
    let c = trashed(&mut store, "C");
    let kept = [&live, &b].map(|id| store.get(id).cloned().expect("a note"));
    bench.clock.tick(5_000);
    assert_eq!(store.destroy_trashed(&set(&[&a, &c, &live, "nobody"])).expect("destroy"), 2);
    assert!(store.get(&a).is_none() && store.get(&c).is_none());
    assert!(store.get(&b).is_some_and(|n| n.is_trashed()), "a trashed note that was not named stays");
    assert!(store.get(&live).is_some_and(|n| !n.is_trashed()), "a note out of the trash is never deleted, even when named");
    assert_eq!([&live, &b].map(|id| store.get(id).cloned().expect("a note")), kept, "the notes that stay keep their dates");
    assert_eq!(store.counts(), Counts { all: 1, trash: 1, ..Counts::default() });
    assert_eq!(notes(&bench.open()), notes(&store), "the library on disk says the same");
}

#[test]
fn naming_nothing_in_the_trash_writes_nothing() {
    let bench = Bench::new();
    let mut store = bench.open();
    let live = add(&mut store, "Live");
    trashed(&mut store, "A");
    bench.fail_writes(true);
    assert_eq!(store.destroy_trashed(&HashSet::new()).expect("nothing to do"), 0);
    assert_eq!(store.destroy_trashed(&set(&[&live])).expect("nothing to do"), 0);
}

#[test]
fn the_files_of_the_named_notes_leave_the_vault_trash_and_the_others_stay() {
    let mut h = Home::new();
    let a = trashed(&mut h.store, "Alpha");
    trashed(&mut h.store, "Beta");
    let c = trashed(&mut h.store, "Gamma");
    let gone = trashed(&mut h.store, "Missing");
    fs::remove_file(file_of(&h.store, &gone)).expect("someone else removed the file");
    assert_eq!(h.in_trash(), ["Alpha.md", "Beta.md", "Gamma.md"]);
    assert_eq!(h.store.destroy_trashed(&set(&[&a, &c, &gone])).expect("destroy"), 3, "a note whose file is already missing goes too");
    assert_eq!(h.in_trash(), ["Beta.md"]);
}

#[test]
fn when_one_file_cannot_go_every_note_and_file_stays() {
    let mut h = Home::new();
    let ids = ["Alpha", "Beta", "Gamma"].map(|title| trashed(&mut h.store, title));
    let before = notes(&h.store);
    h.refuse_moves(Some(".Beta.md"));
    let err = h.store.destroy_trashed(&set(&[&ids[0], &ids[1], &ids[2]])).expect_err("the second file is locked");
    assert!(err.message.contains("locked"), "{err}");
    assert_eq!(notes(&h.store), before);
    assert_eq!(h.in_trash(), ["Alpha.md", "Beta.md", "Gamma.md"], "the file moved first is back");
    for id in &ids {
        assert!(fs::read_to_string(file_of(&h.store, id)).expect("the file reads").ends_with("text"));
    }
    h.refuse_moves(None);
    assert_eq!(notes(&h.bench.open()), before, "the library on disk is as it was");
    assert_eq!(h.store.empty_trash().expect("empty"), 3, "and the trash can be emptied once the file is free");
    assert!(h.in_trash().is_empty());
}

#[test]
fn when_the_save_fails_after_the_file_steps_every_note_and_file_stays() {
    let mut h = Home::new();
    let ids = ["Alpha", "Beta"].map(|title| trashed(&mut h.store, title));
    let before = notes(&h.store);
    *h.bench.faults.refused_writes.lock().expect("faults") = Some(("notes.json", 0));
    h.store.destroy_trashed(&set(&[&ids[0], &ids[1]])).expect_err("the save fails");
    assert_eq!(notes(&h.store), before);
    assert_eq!(h.in_trash(), ["Alpha.md", "Beta.md"]);
}

fn queries() -> impl Strategy<Value = Option<&'static str>> {
    prop_oneof![Just(None), Just(Some("garden")), Just(Some("milk")), Just(Some("garden milk")), Just(Some("zebra"))]
}

const WORDS: [&str; 4] = ["Garden plan", "Milk and eggs", "Garden milk", "Something else"];

proptest! {
    #![proptest_config(Config { cases: 128, rng_seed: RngSeed::Fixed(122), ..Config::default() })]

    #[test]
    fn a_random_filter_deletes_the_trashed_notes_it_lists_and_changes_no_other(
        mix in proptest::collection::vec((0..WORDS.len(), any::<bool>()), 0..14),
        query in queries(),
        home in any::<bool>(),
    ) {
        let mut h = Home::new();
        let bench = Bench::new();
        let mut store = if home { std::mem::replace(&mut h.store, Store::new(Path::new("unused"))) } else { bench.open() };
        for (word, in_trash) in mix {
            let id = add(&mut store, WORDS[word]);
            if in_trash {
                store.trash(&id).expect("trash");
            }
        }
        let before = notes(&store);
        let files: Vec<PathBuf> = before.iter().filter_map(|n| n.file_path.as_ref().map(PathBuf::from)).collect();
        prop_assert!(files.iter().all(|f| f.exists()));
        let opts = ListOpts { trashed: true, query: query.map(str::to_owned), ..ListOpts::default() };
        let listed: HashSet<String> = store.list(&opts, None).iter().map(|n| n.id.clone()).collect();
        prop_assert_eq!(store.destroy_trashed(&listed).expect("destroy"), listed.len());
        let kept: Vec<Arc<Note>> = before.iter().filter(|n| !listed.contains(&n.id)).cloned().collect();
        prop_assert_eq!(notes(&store), kept);
        prop_assert!(before.iter().filter(|n| !n.is_trashed()).all(|n| store.get(&n.id) == Some(n)), "no live note changes");
        for n in &before {
            if let Some(file) = &n.file_path {
                prop_assert_eq!(Path::new(file).exists(), !listed.contains(&n.id));
            }
        }
        if query.is_none() {
            prop_assert_eq!(store.counts().trash, 0);
        }
    }
}

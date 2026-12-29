use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime};

use notes_core::history::stamp_of;
use notes_core::model::Note;
use notes_core::store::{CONFLICT, LinkOpts, NoteInput, NotePatch, ScanOpts, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::json;
use tempfile::TempDir;

#[path = "support/faulty_disk.rs"]
mod faulty_disk;
use faulty_disk::{Faults, FaultyDisk};

struct Bench {
    dir: TempDir,
    faults: Arc<Faults>,
    time: Arc<AtomicI64>,
}

impl Bench {
    fn new() -> Self {
        Self { dir: temp("notes-store-"), faults: Arc::default(), time: Arc::new(AtomicI64::new(1_000_000)) }
    }

    fn open(&self) -> Store {
        let time = Arc::clone(&self.time);
        Store::new(self.dir.path())
            .with_clock(Arc::new(move || time.load(Ordering::SeqCst)))
            .with_disk(Arc::new(FaultyDisk(Arc::clone(&self.faults))))
            .with_locale(&"en-US".parse().expect("locale"))
            .load()
    }

    fn tick(&self, ms: i64) {
        self.time.fetch_add(ms, Ordering::SeqCst);
    }

    fn fail_writes(&self, on: bool) {
        self.faults.writes.store(on, Ordering::SeqCst);
        self.faults.appends.store(on, Ordering::SeqCst);
    }
}

fn temp(prefix: &str) -> TempDir {
    tempfile::Builder::new().prefix(prefix).tempdir().expect("a temp dir")
}

fn s(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().into_owned()
}

fn later(path: impl AsRef<Path>) {
    let file = fs::OpenOptions::new().write(true).open(path).expect("open");
    file.set_modified(SystemTime::now() + Duration::from_secs(5)).expect("set mtime");
}

fn changed_outside(note: &Note, text: &str) {
    let path = note.file_path.as_deref().expect("a file");
    fs::write(path, text).expect("their edit");
    later(path);
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn conflict_of(store: &mut Store, note: &Note, typed: &str) {
    let refused = store.update(&note.id, NotePatch { body: Some(typed.to_owned()), ..NotePatch::default() }).expect_err("the file changed on disk");
    assert_eq!(refused.code, CONFLICT);
}

fn copy_of(store: &mut Store, id: &str, typed: &str) -> Arc<Note> {
    store.keep_conflict_copy(id, typed).expect("copy").expect("the note is there")
}

struct Home {
    bench: Bench,
    store: Store,
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        let bench = Bench::new();
        let mut store = bench.open();
        let dir = temp("notes-home-");
        store.add_home_vault(&s(dir.path())).expect("home");
        Self { bench, store, dir }
    }

    fn at(&self, parts: &[&str]) -> PathBuf {
        parts.iter().fold(self.dir.path().to_path_buf(), |p, part| p.join(part))
    }
}

fn stamp(store: &Store) -> String {
    stamp_of(store.now())
}

#[test]
fn a_home_note_gets_its_conflict_copy_in_its_own_folder_with_its_tags_and_history_choice_but_no_pin_or_reminder() {
    let mut h = Home::new();
    let trips = h.store.create_folder("Trips", None).expect("folder");
    let made = NoteInput {
        title: Some("Lisbon".to_owned()),
        body: Some("---\ntags: [travel]\n---\nflights\n".to_owned()),
        folder_id: Some(trips.id.clone()),
        pinned: Some(true),
        remind_at: Some(5_000_000.0),
        keep_out_of_history: Some(true),
        ..NoteInput::default()
    };
    let note = h.store.create(made).expect("note");
    changed_outside(&note, "---\ntags: [travel]\n---\nhotel booked by phone\n");
    let typed = "---\ntags: [travel]\n---\nflights and a car\n";
    conflict_of(&mut h.store, &note, typed);
    let copy = copy_of(&mut h.store, &note.id, typed);
    assert_eq!(copy.title, format!("Lisbon (conflict {})", stamp(&h.store)));
    assert_eq!(copy.body, typed);
    assert_eq!(copy.folder_id.as_deref(), Some(trips.id.as_str()));
    assert_eq!(copy.tags, vec!["travel".to_owned()]);
    assert!(copy.keep_out_of_history);
    assert!(!copy.pinned, "the pin stays with the original");
    assert_eq!(copy.remind_at, None, "the reminder stays with the original");
    let file = copy.file_path.as_deref().expect("the copy is a file in the notes folder");
    assert!(Path::new(file).starts_with(h.at(&["Trips"])));
    assert_eq!(fs::read_to_string(file).expect("copy text"), typed);
    assert_eq!(
        fs::read_to_string(note.file_path.as_deref().expect("file")).expect("theirs"),
        "---\ntags: [travel]\n---\nhotel booked by phone\n",
        "the edit made outside stays on disk"
    );
}

#[test]
fn a_vault_note_gets_its_copy_beside_it_in_the_vault() {
    let bench = Bench::new();
    let mut store = bench.open();
    let dir = temp("notes-vault-");
    fs::create_dir(dir.path().join("Projects")).expect("dir");
    fs::write(dir.path().join("Projects").join("Plan.md"), "plan\n").expect("plan");
    let vault = store.add_vault(&json!({ "path": dir.path() })).expect("vault").id;
    store.scan_vault(&vault, &ScanOpts::default()).expect("scan");
    let plan = store.library.notes.iter().find(|n| n.title == "Plan").cloned().expect("plan");
    changed_outside(&plan, "plan from git\n");
    conflict_of(&mut store, &plan, "plan typed here\n");
    let copy = copy_of(&mut store, &plan.id, "plan typed here\n");
    let name = format!("Plan (conflict {}).md", stamp(&store));
    assert_eq!(copy.title, name.trim_end_matches(".md"));
    assert_eq!(copy.folder_id, plan.folder_id);
    assert_eq!(copy.vault_id.as_deref(), Some(vault.as_str()));
    assert_eq!(fs::read_to_string(dir.path().join("Projects").join(&name)).expect("copy"), "plan typed here\n");
}

#[test]
fn a_linked_outside_file_gets_an_ordinary_library_note_and_no_file_beside_it() {
    let bench = Bench::new();
    let mut store = bench.open();
    let outside = temp("notes-outside-");
    let file = outside.path().join("todo.txt");
    fs::write(&file, "milk\n").expect("file");
    let linked = store.link_file(&s(&file), LinkOpts::default()).expect("link");
    changed_outside(&linked, "milk\nbread\n");
    conflict_of(&mut store, &linked, "milk\neggs\n");
    let copy = copy_of(&mut store, &linked.id, "milk\neggs\n");
    assert_eq!(copy.file_path, None, "the copy lives in the library");
    assert_eq!(copy.vault_id, None);
    assert_eq!(copy.body, "milk\neggs\n");
    assert_eq!(copy.title, format!("todo.txt (conflict {})", stamp(&store)));
    assert_eq!(files_in(outside.path()), vec!["todo.txt".to_owned()], "nothing is written next to a file that was only linked");
}

#[test]
fn an_untitled_note_is_copied_under_its_derived_title() {
    let mut h = Home::new();
    let note = h.store.create(NoteInput { body: Some("Groceries\n- eggs\n".to_owned()), ..NoteInput::default() }).expect("note");
    assert_eq!(note.title, "");
    changed_outside(&note, "Groceries\n- milk\n");
    let copy = copy_of(&mut h.store, &note.id, "Groceries\n- eggs\n- rice\n");
    assert_eq!(copy.title, format!("Groceries (conflict {})", stamp(&h.store)));
}

#[test]
fn two_copies_in_the_same_minute_get_two_names() {
    let mut h = Home::new();
    let note = h.store.create(NoteInput { title: Some("Log".to_owned()), body: Some("a\n".to_owned()), ..NoteInput::default() }).expect("note");
    let first = copy_of(&mut h.store, &note.id, "first\n");
    h.bench.tick(5_000);
    let second = copy_of(&mut h.store, &note.id, "second\n");
    assert_eq!(first.title, format!("Log (conflict {})", stamp(&h.store)));
    assert_eq!(second.title, format!("Log (conflict {} 2)", stamp(&h.store)));
    assert_ne!(first.file_path, second.file_path);
    assert_eq!(fs::read_to_string(first.file_path.as_deref().expect("first")).expect("first"), "first\n");
    assert_eq!(fs::read_to_string(second.file_path.as_deref().expect("second")).expect("second"), "second\n");
}

#[test]
fn a_copy_the_disk_refuses_adds_no_note_and_leaves_the_original_as_it_was() {
    let mut h = Home::new();
    let note = h.store.create(NoteInput { title: Some("Draft".to_owned()), body: Some("mine\n".to_owned()), ..NoteInput::default() }).expect("note");
    changed_outside(&note, "theirs\n");
    let before = h.store.library.notes.len();
    let files_before = files_in(h.dir.path());
    *h.bench.faults.new_files_before_failure.lock().expect("faults") = Some(0);
    h.store.keep_conflict_copy(&note.id, "typed\n").expect_err("the disk refuses the new file");
    assert_eq!(h.store.library.notes.len(), before, "no note is added");
    assert_eq!(h.store.get(&note.id).expect("note").body, "mine\n");
    assert_eq!(fs::read_to_string(note.file_path.as_deref().expect("file")).expect("theirs"), "theirs\n");
    assert_eq!(files_in(h.dir.path()), files_before);
}

#[test]
fn a_copy_the_library_cannot_record_leaves_no_note_and_no_file() {
    let mut h = Home::new();
    let note = h.store.create(NoteInput { title: Some("Draft".to_owned()), body: Some("mine\n".to_owned()), ..NoteInput::default() }).expect("note");
    let before = h.store.library.notes.len();
    let files_before = files_in(h.dir.path());
    h.bench.fail_writes(true);
    h.store.keep_conflict_copy(&note.id, "typed\n").expect_err("the library refuses the new note");
    h.bench.fail_writes(false);
    assert_eq!(h.store.library.notes.len(), before);
    assert_eq!(files_in(h.dir.path()), files_before, "the copy's file is taken back");
}

#[test]
fn a_copy_keeps_typed_front_matter_byte_for_byte_even_when_a_tag_is_also_inline() {
    let mut h = Home::new();
    let note = h.store.create(NoteInput { title: Some("Ideas".to_owned()), body: Some("---\ntags: [a]\n---\nstart\n".to_owned()), ..NoteInput::default() }).expect("note");
    let typed = "---\ntags: [a]\n---\n#a and more\n";
    let copy = copy_of(&mut h.store, &note.id, typed);
    assert_eq!(copy.body, typed);
    assert_eq!(fs::read_to_string(copy.file_path.as_deref().expect("copy")).expect("copy"), typed);
    assert_eq!(copy.tags, vec!["a".to_owned()]);
}

#[test]
fn a_vault_note_copy_keeps_the_tags_in_its_text() {
    let bench = Bench::new();
    let mut store = bench.open();
    let dir = temp("notes-vault-");
    fs::write(dir.path().join("Plan.md"), "---\ntags: [work]\n---\nplan\n").expect("plan");
    let vault = store.add_vault(&json!({ "path": dir.path() })).expect("vault").id;
    store.scan_vault(&vault, &ScanOpts::default()).expect("scan");
    let plan = store.library.notes.iter().find(|n| n.title == "Plan").cloned().expect("plan");
    let copy = copy_of(&mut store, &plan.id, "---\ntags: [work]\n---\nplan typed\n");
    assert_eq!(copy.tags, vec!["work".to_owned()]);
    assert_eq!(copy.body, "---\ntags: [work]\n---\nplan typed\n");
}

#[test]
fn a_linked_file_in_a_notes_folder_folder_gets_its_copy_in_that_folder_with_its_tags() {
    let mut h = Home::new();
    let trips = h.store.create_folder("Trips", None).expect("folder");
    let outside = temp("notes-outside-");
    let file = outside.path().join("todo.txt");
    fs::write(&file, "milk\n").expect("file");
    let linked = h.store.link_file(&s(&file), LinkOpts { folder_id: Some(trips.id.clone()), tags: Some("shop".into()), ..LinkOpts::default() }).expect("link");
    assert_eq!(linked.folder_id.as_deref(), Some(trips.id.as_str()));
    let copy = copy_of(&mut h.store, &linked.id, "milk\neggs\n");
    assert_eq!(copy.folder_id.as_deref(), Some(trips.id.as_str()));
    assert_eq!(copy.tags, vec!["shop".to_owned()]);
    assert!(copy.body.ends_with("milk\neggs\n"), "the typed text is there in full: {:?}", copy.body);
    assert_eq!(files_in(outside.path()), vec!["todo.txt".to_owned()]);
}

#[test]
fn a_typed_title_and_tags_name_the_copy_of_a_linked_file() {
    let bench = Bench::new();
    let mut store = bench.open();
    let outside = temp("notes-outside-");
    let file = outside.path().join("todo.txt");
    fs::write(&file, "milk\n").expect("file");
    let linked = store.link_file(&s(&file), LinkOpts { tags: Some("shop".into()), ..LinkOpts::default() }).expect("link");
    let copy = store.keep_typed_conflict_copy(&linked.id, "milk\neggs\n", Some("Groceries"), Some("food, home")).expect("copy").expect("found");
    assert!(copy.title.starts_with("Groceries (conflict "), "{}", copy.title);
    assert_eq!(copy.tags, vec!["food".to_owned(), "home".to_owned()], "the typed tags, kept in the library");
    assert_eq!(copy.body, "milk\neggs\n");
    let cleared = store.keep_typed_conflict_copy(&linked.id, "Shopping list\neggs\n", Some(""), None).expect("copy").expect("found");
    assert!(cleared.title.starts_with("todo.txt (conflict "), "a linked file with no title goes by its file name: {}", cleared.title);
    assert_eq!(cleared.tags, vec!["shop".to_owned()]);
}

#[test]
fn typed_tags_for_a_note_that_keeps_them_in_its_file_go_into_the_copy_front_matter() {
    let mut h = Home::new();
    let note = h.store.create(NoteInput { title: Some("Ideas".to_owned()), body: Some("start\n".to_owned()), ..NoteInput::default() }).expect("note");
    let copy = h.store.keep_typed_conflict_copy(&note.id, "typed\n", None, Some("idea")).expect("copy").expect("found");
    assert_eq!(copy.tags, vec!["idea".to_owned()]);
    assert!(copy.body.starts_with("---\n") && copy.body.ends_with("typed\n"), "{:?}", copy.body);
    let cleared = h.store.keep_typed_conflict_copy(&note.id, "Shopping list\neggs\n", Some(""), None).expect("copy").expect("found");
    assert!(cleared.title.starts_with("Shopping list (conflict "), "a cleared title names the copy from the typed text: {}", cleared.title);
}

const PIECES: [&str; 12] = ["---\n", "tags: [a, b]\n", "tag: x\n", "#idea ", "word ", "\n", "\r\n", "  ", "é", "🙂", "- item\n", "title: T\n"];

fn text_of(parts: &[usize]) -> String {
    parts.iter().map(|i| PIECES[*i % PIECES.len()]).collect()
}

proptest! {
    #![proptest_config(Config { cases: 128, rng_seed: RngSeed::Fixed(0x2026_1229), failure_persistence: None, ..Config::default() })]

    #[test]
    fn after_a_conflict_both_texts_read_back_in_full(disk in proptest::collection::vec(0usize..12, 1..24), typed in proptest::collection::vec(0usize..12, 1..24), lead in any::<bool>()) {
        let mut h = Home::new();
        let note = h.store.create(NoteInput { title: Some("Prop".to_owned()), body: Some("start\n".to_owned()), ..NoteInput::default() }).expect("note");
        let disk = format!("from disk {}", text_of(&disk));
        let typed = if lead { text_of(&typed) } else { format!("typed {}", text_of(&typed)) };
        changed_outside(&note, &disk);
        let copy = copy_of(&mut h.store, &note.id, &typed);
        h.store.refresh_file_note(&note.id).expect("reread");
        prop_assert_eq!(&copy.body, &typed);
        prop_assert_eq!(fs::read_to_string(copy.file_path.as_deref().expect("copy")).expect("copy text"), typed.clone());
        prop_assert_eq!(fs::read(note.file_path.as_deref().expect("file")).expect("disk bytes"), disk.clone().into_bytes());
        prop_assert_eq!(&h.store.get(&note.id).expect("note").body, &disk.replace("\r\n", "\n"));
    }
}

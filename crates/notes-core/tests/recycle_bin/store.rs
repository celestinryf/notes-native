use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use notes_core::model::Note;
use notes_core::recycle_bin::{Bin, Recycled, bin_reachable};
use notes_core::store::{LinkOpts, NoteInput, ScanOpts, Store, StoreError};
use tempfile::TempDir;

use super::library::Bench;
use super::s;

#[derive(Default)]
struct Behaviour {
    refuses: AtomicBool,
    loses_track: AtomicBool,
    unreachable: AtomicBool,
    fills_the_old_place: AtomicBool,
    sent: AtomicUsize,
}

struct FakeBin {
    dir: PathBuf,
    does: Arc<Behaviour>,
}

impl Bin for FakeBin {
    fn recycle(&self, file_path: &str) -> Recycled {
        if self.does.refuses.load(Ordering::SeqCst) {
            return Recycled::Kept;
        }
        let n = self.does.sent.fetch_add(1, Ordering::SeqCst);
        let ext = Path::new(file_path).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let bin_path = self.dir.join(format!("$R{n}{ext}"));
        fs::rename(file_path, &bin_path).expect("into the bin");
        fs::write(self.dir.join(format!("$I{n}{ext}")), file_path).expect("record");
        if self.does.fills_the_old_place.load(Ordering::SeqCst) {
            fs::write(file_path, "someone else's file").expect("a new file in the old place");
        }
        let bin_path = (!self.does.loses_track.load(Ordering::SeqCst)).then(|| s(&bin_path));
        Recycled::Sent { from: file_path.to_owned(), bin_path }
    }

    fn name(&self) -> &'static str {
        "Recycle Bin"
    }

    fn holds(&self, path: &str) -> bool {
        Path::new(path).parent() == Some(self.dir.as_path())
    }

    fn record_of(&self, bin_path: &str) -> Option<String> {
        let name = Path::new(bin_path).file_name()?.to_string_lossy().into_owned();
        name.strip_prefix("$R").map(|rest| s(self.dir.join(format!("$I{rest}"))))
    }

    fn reachable(&self, bin_path: &str) -> bool {
        !self.does.unreachable.load(Ordering::SeqCst) && bin_reachable(bin_path)
    }
}

struct Setup {
    bench: Bench,
    store: Store,
    home: TempDir,
    bin_dir: TempDir,
    does: Arc<Behaviour>,
}

impl Setup {
    fn new() -> Self {
        let bench = Bench::new();
        let home = tempfile::Builder::new().prefix("notes-bin-home-").tempdir().expect("home");
        let bin_dir = tempfile::Builder::new().prefix("notes-bin-").tempdir().expect("bin");
        let does = Arc::new(Behaviour::default());
        let bin = FakeBin { dir: bin_dir.path().to_path_buf(), does: Arc::clone(&does) };
        let mut store = bench.open().with_bin(Arc::new(bin));
        store.add_home_vault(&s(home.path())).expect("home vault");
        Self { bench, store, home, bin_dir, does }
    }

    fn reopen(&mut self) {
        let bin = FakeBin { dir: self.bin_dir.path().to_path_buf(), does: Arc::clone(&self.does) };
        self.store = self.bench.open().with_bin(Arc::new(bin));
    }

    fn note(&mut self, title: &str) -> Arc<Note> {
        self.store.create(NoteInput { title: Some(title.to_owned()), body: Some(format!("{title} text")), ..NoteInput::default() }).expect("create")
    }

    fn get(&self, id: &str) -> Arc<Note> {
        self.store.get(id).cloned().expect("the note")
    }

    fn in_bin(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.bin_dir.path()).expect("bin").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn saved(&self) -> String {
        fs::read_to_string(&self.store.file).unwrap_or_default()
    }
}

fn file_of(n: &Note) -> PathBuf {
    PathBuf::from(n.file_path.clone().expect("a file"))
}

fn expect_err<T: std::fmt::Debug>(r: Result<T, StoreError>, code: &str, words: &str) {
    let err = r.expect_err(code);
    assert_eq!(err.code, code, "{err}");
    assert!(err.message.contains(words), "{err}");
}

#[test]
fn a_note_sent_to_the_bin_comes_back_from_it_to_where_it_was() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    let file = file_of(&n);
    let trashed = t.store.trash(&n.id).expect("trash").expect("still listed");
    assert!(trashed.is_trashed());
    assert_eq!(trashed.trashed_from.as_deref(), Some(s(&file).as_str()));
    assert_eq!(trashed.file_path, Some(s(t.bin_dir.path().join("$R0.md"))));
    assert!(!file.exists());
    assert_eq!(t.in_bin(), ["$I0.md", "$R0.md"]);

    t.reopen();
    t.bench.clock.tick(60_000);
    let back = t.store.restore(&n.id).expect("restore").expect("note");
    assert!(!back.is_trashed());
    assert_eq!(back.updated_at, t.store.now(), "a restore counts as an edit, as in notes-app");
    assert_eq!(back.file_path, Some(s(&file)));
    assert_eq!(back.trashed_from, None);
    assert_eq!(fs::read_to_string(&file).expect("file back"), "Plan text");
    assert!(t.in_bin().is_empty(), "the file and its record leave the bin");
}

#[test]
fn deleting_forever_a_note_in_the_bin_clears_its_file_and_its_record_from_the_bin() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    t.store.trash(&n.id).expect("trash");
    assert!(t.store.destroy(&n.id).expect("destroy"));
    assert!(t.store.get(&n.id).is_none());
    assert!(t.in_bin().is_empty());
}

#[test]
fn emptying_the_trash_clears_the_bin_and_notes_own_trash_together() {
    let mut t = Setup::new();
    let binned = t.note("Binned");
    let kept = t.note("Kept back");
    t.store.trash(&binned.id).expect("trash");
    t.does.refuses.store(true, Ordering::SeqCst);
    let own = t.store.trash(&kept.id).expect("trash").expect("note");
    let own_file = file_of(&own);
    assert!(own_file.exists());
    assert_eq!(t.store.empty_trash().expect("empty"), 2);
    assert!(t.in_bin().is_empty());
    assert!(!own_file.exists());
}

#[test]
fn a_bin_that_refuses_the_file_leaves_it_to_notes_own_trash_as_in_notes_app() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    t.does.refuses.store(true, Ordering::SeqCst);
    let trashed = t.store.trash(&n.id).expect("trash").expect("note");
    assert!(trashed.is_trashed());
    assert_eq!(file_of(&trashed), t.home.path().join(".trash").join("Plan.md"));
    assert!(t.in_bin().is_empty());
}

#[test]
fn a_bin_that_refuses_the_file_when_notes_own_trash_also_fails_keeps_the_note_live_and_saves_nothing() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    let file = file_of(&n);
    let before = t.store.serialize();
    let saved = t.saved();
    t.does.refuses.store(true, Ordering::SeqCst);
    t.bench.refuse_moves_to(Some(".trash"));
    t.store.trash(&n.id).expect_err("nowhere to put the file");
    assert!(!t.get(&n.id).is_trashed());
    assert!(file.exists());
    assert_eq!(t.store.serialize(), before);
    assert_eq!(t.saved(), saved, "no save was attempted");
}

#[test]
fn a_bin_notes_cannot_read_forgets_the_note_and_leaves_the_file_where_the_bin_put_it() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    t.does.loses_track.store(true, Ordering::SeqCst);
    assert_eq!(t.store.trash(&n.id).expect("trash"), None, "the note is forgotten, as in notes-app");
    assert!(t.store.get(&n.id).is_none());
    assert_eq!(t.in_bin(), ["$I0.md", "$R0.md"]);
    t.reopen();
    assert!(t.store.get(&n.id).is_none(), "the drop was saved");
}

#[test]
fn restoring_from_a_bin_notes_may_no_longer_open_says_so_and_keeps_the_note_in_the_trash() {
    let mut t = Setup::new();
    let n = t.note("Locked away");
    t.store.trash(&n.id).expect("trash");
    fs::remove_file(t.bin_dir.path().join("$R0.md")).expect("hidden from Notes");
    t.does.unreachable.store(true, Ordering::SeqCst);
    expect_err(t.store.restore(&n.id), "EACCES", "Notes cannot open the Recycle Bin right now, so it cannot bring this note back.");
    assert!(t.get(&n.id).is_trashed());
    assert_eq!(t.store.forget_emptied_bin().expect("forget"), 0, "a bin Notes cannot open is not an emptied one");
    assert!(t.store.get(&n.id).is_some());
}

#[test]
fn restoring_a_note_whose_file_left_the_bin_says_it_is_gone_and_keeps_the_note_in_the_trash() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    t.store.trash(&n.id).expect("trash");
    fs::remove_file(t.bin_dir.path().join("$R0.md")).expect("emptied");
    expect_err(t.store.restore(&n.id), "EGONE", "This note is no longer in the Recycle Bin.");
    assert!(t.get(&n.id).is_trashed());
}

#[test]
fn a_note_is_forgotten_once_its_file_is_emptied_from_the_bin() {
    let mut t = Setup::new();
    let gone = t.note("Gone");
    let still = t.note("Still there");
    t.store.trash(&gone.id).expect("trash");
    t.store.trash(&still.id).expect("trash");
    fs::remove_file(t.bin_dir.path().join("$R0.md")).expect("emptied");
    assert_eq!(t.store.forget_emptied_bin().expect("forget"), 1);
    assert!(t.store.get(&gone.id).is_none());
    assert!(t.get(&still.id).is_trashed());
    assert_eq!(t.store.forget_emptied_bin().expect("again"), 0);
}

#[test]
fn a_note_restored_in_explorer_is_not_forgotten_and_the_scan_brings_the_same_note_back() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    let file = file_of(&n);
    t.store.trash(&n.id).expect("trash");
    fs::rename(t.bin_dir.path().join("$R0.md"), &file).expect("put back in Explorer");
    fs::remove_file(t.bin_dir.path().join("$I0.md")).expect("Explorer drops the record");
    assert_eq!(t.store.forget_emptied_bin().expect("forget"), 0);
    let home = t.store.home_vault().expect("home").id.clone();
    t.store.scan_vault(&home, &ScanOpts::default()).expect("scan").expect("vault");
    let back = t.get(&n.id);
    assert!(!back.is_trashed(), "the same note is live again");
    assert_eq!(back.file_path, Some(s(&file)));
    assert_eq!(t.store.library.notes.iter().filter(|x| x.title == "Plan").count(), 1, "no second copy");
}

#[test]
fn a_linked_file_is_never_sent_to_the_bin_and_never_deleted() {
    let mut t = Setup::new();
    let outside = tempfile::Builder::new().prefix("notes-outside-").tempdir().expect("dir");
    let file = outside.path().join("report.md");
    fs::write(&file, "mine\n").expect("file");
    let n = t.store.link_file(&s(&file), LinkOpts::default()).expect("link");
    t.store.trash(&n.id).expect("trash");
    assert_eq!(t.does.sent.load(Ordering::SeqCst), 0);
    assert!(t.in_bin().is_empty());
    assert!(t.store.destroy(&n.id).expect("destroy"));
    assert_eq!(fs::read_to_string(&file).expect("still on disk"), "mine\n");
}

#[test]
fn a_failed_save_after_a_recycle_brings_the_file_back_out_of_the_bin() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    let file = file_of(&n);
    t.bench.fail_writes(true);
    t.store.trash(&n.id).expect_err("the save fails");
    let live = t.get(&n.id);
    assert!(!live.is_trashed());
    assert_eq!(live.file_path, Some(s(&file)));
    assert_eq!(fs::read_to_string(&file).expect("back in place"), "Plan text");
    assert!(t.in_bin().is_empty(), "the stale record is forgotten too");
}

#[test]
fn a_failed_save_after_a_recycle_names_the_bin_when_the_file_cannot_come_back() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    let file = file_of(&n);
    t.bench.fail_writes(true);
    t.bench.refuse_moves_to(Some("Plan.md"));
    t.store.trash(&n.id).expect_err("the save fails");
    let note = t.get(&n.id);
    assert_eq!(note.file_path, Some(s(t.bin_dir.path().join("$R0.md"))), "the note says where its file is");
    assert_eq!(note.trashed_from, Some(s(&file)));
    assert!(note.is_trashed());
    assert!(!file.exists());
    t.bench.fail_writes(false);
    t.bench.refuse_moves_to(None);
    t.store.save().expect("a later save");
    t.reopen();
    assert_eq!(t.get(&n.id).file_path, Some(s(t.bin_dir.path().join("$R0.md"))));
    t.store.restore(&n.id).expect("restore");
    assert_eq!(fs::read_to_string(&file).expect("back"), "Plan text");
}

#[test]
fn a_failed_save_after_a_recycle_leaves_the_file_in_the_bin_when_its_old_place_was_taken_meanwhile() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    let file = file_of(&n);
    t.does.fills_the_old_place.store(true, Ordering::SeqCst);
    t.bench.fail_writes(true);
    t.store.trash(&n.id).expect_err("the save fails");
    assert_eq!(
        fs::read_to_string(&file).expect("the newcomer"),
        "someone else's file",
        "deliberate difference: notes-app puts the file back as \"Plan 2.md\"; the port, as for its own trash, never moves a file onto a taken name and keeps the note in the bin"
    );
    let note = t.get(&n.id);
    assert!(note.is_trashed());
    assert_eq!(note.file_path, Some(s(t.bin_dir.path().join("$R0.md"))));
}

#[test]
fn a_failed_save_after_a_restore_from_the_bin_puts_the_file_and_its_record_back_in_the_bin() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    let file = file_of(&n);
    t.store.trash(&n.id).expect("trash");
    t.bench.fail_writes(true);
    t.store.restore(&n.id).expect_err("the save fails");
    let note = t.get(&n.id);
    assert!(note.is_trashed());
    assert_eq!(note.file_path, Some(s(t.bin_dir.path().join("$R0.md"))));
    assert!(!file.exists());
    assert_eq!(t.in_bin(), ["$I0.md", "$R0.md"]);
}

#[test]
fn a_failed_save_after_deleting_forever_from_the_bin_leaves_the_bin_untouched() {
    let mut t = Setup::new();
    let n = t.note("Plan");
    t.store.trash(&n.id).expect("trash");
    t.bench.fail_writes(true);
    t.store.destroy(&n.id).expect_err("the save fails");
    assert!(t.store.get(&n.id).is_some());
    assert_eq!(t.in_bin(), ["$I0.md", "$R0.md"]);
}

#[test]
fn a_store_sends_nothing_to_a_bin_unless_it_is_given_one() {
    let bench = Bench::new();
    let home = tempfile::Builder::new().prefix("notes-bin-home-").tempdir().expect("home");
    let mut store = bench.open();
    store.add_home_vault(&s(home.path())).expect("home vault");
    let n = store.create(NoteInput { title: Some("Plan".to_owned()), ..NoteInput::default() }).expect("create");
    let trashed = store.trash(&n.id).expect("trash").expect("note");
    assert_eq!(file_of(&trashed), home.path().join(".trash").join("Plan.md"));
}

#[test]
fn deleting_some_of_the_trash_empties_only_their_places_in_the_bin_and_a_failed_save_empties_none() {
    let mut t = Setup::new();
    let ids: Vec<String> = ["Alpha", "Beta"].iter().map(|title| t.note(title).id.clone()).collect();
    for id in &ids {
        t.store.trash(id).expect("trash");
    }
    let first = std::collections::HashSet::from([ids[0].clone()]);
    t.bench.fail_writes(true);
    t.store.destroy_trashed(&first).expect_err("the save fails");
    assert_eq!(t.in_bin(), ["$I0.md", "$I1.md", "$R0.md", "$R1.md"]);
    t.bench.fail_writes(false);
    assert_eq!(t.store.destroy_trashed(&first).expect("destroy"), 1);
    assert_eq!(t.in_bin(), ["$I1.md", "$R1.md"]);
    assert!(t.get(&ids[1]).is_trashed());
}

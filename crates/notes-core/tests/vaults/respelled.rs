use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use notes_core::recycle_bin::{Bin, Recycled};
use notes_core::store::{ScanOpts, Store, VaultScan};
use serde_json::json;
use tempfile::TempDir;

use super::library::Bench;
use super::{Home, add, by_path, by_title, case_sensitive, edit, folder_named, later, lock_json, make_vault_dir, mutate, note, rebody, refolder, retitle, s, scan, temp, text};

struct Vault {
    bench: Bench,
    store: Store,
    dir: TempDir,
    id: String,
}

impl Vault {
    fn new() -> Self {
        let dir = make_vault_dir();
        let bench = Bench::new();
        let mut store = bench.open();
        let id = add(&mut store, dir.path());
        scan(&mut store, &id);
        Self { bench, store, dir, id }
    }

    fn at(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.dir.path().to_path_buf(), |p, part| p.join(part))
    }

    fn respell(&self, from: &str, to: &str) {
        fs::rename(self.at(from), self.at(to)).expect("rename");
    }

    fn scan(&mut self) -> VaultScan {
        scan(&mut self.store, &self.id)
    }

    fn scan_paths(&mut self, paths: &[&str]) -> VaultScan {
        let paths = paths.iter().map(|p| s(p.split('/').collect::<PathBuf>())).collect();
        self.store.scan_vault(&self.id, &ScanOpts { allow_removals: true, paths: Some(paths) }).expect("scan").expect("vault")
    }

    fn shown(&self, id: &str) -> (String, String) {
        let n = self.store.get(id).expect("the same note");
        (n.title.clone(), rel_to(self.dir.path(), n.file_path.as_deref().expect("path")))
    }
}

fn rel_to(root: &Path, path: &str) -> String {
    Path::new(path).strip_prefix(root).expect("inside the vault").components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).collect();
    names.sort();
    names
}

fn pair(title: &str, rel: &str) -> (String, String) {
    (title.to_owned(), rel.to_owned())
}

#[test]
fn a_vault_note_renamed_by_capitals_outside_shows_its_new_title_and_keeps_it_when_moved_restored_and_reopened() {
    let mut v = Vault::new();
    let inbox = by_title(&v.store, "Inbox");
    let projects = folder_named(&v.store, "Projects");
    v.respell("Inbox.md", "INBOX.md");
    let r = v.scan();
    assert_eq!((r.added, r.updated, r.removed), (0, 1, 0), "the window hears about it");
    assert_eq!(v.shown(&inbox.id), pair("INBOX", "INBOX.md"));
    assert_eq!(v.scan().updated, 0, "the next scan finds nothing new");

    edit(&mut v.store, &inbox.id, rebody("edited\n"));
    assert_eq!(text(v.at("INBOX.md")), "edited\n");
    edit(&mut v.store, &inbox.id, refolder(Some(&projects.id)));
    assert_eq!(names_in(&v.at("Projects")), ["Deep", "INBOX.md", "Plan.md", "image.png"]);
    assert_eq!(v.shown(&inbox.id), pair("INBOX", "Projects/INBOX.md"));
    v.store.trash(&inbox.id).expect("trash");
    v.store.restore(&inbox.id).expect("restore");
    assert_eq!(names_in(&v.at("Projects")), ["Deep", "INBOX.md", "Plan.md", "image.png"]);
    let again = v.bench.open();
    assert_eq!(again.get(&inbox.id).expect("inbox").title, "INBOX", "the new title was saved");
}

#[test]
fn a_folder_renamed_by_capitals_outside_takes_its_notes_along_and_keeps_its_name_when_it_moves() {
    let mut v = Vault::new();
    let (plan, deep_note) = (by_title(&v.store, "Plan"), by_title(&v.store, "notes"));
    let (projects, deep) = (folder_named(&v.store, "Projects"), folder_named(&v.store, "Deep"));
    v.respell("Projects/Deep", "Projects/DEEP");
    v.respell("Projects", "PROJECTS");
    let r = v.scan();
    assert_eq!((r.added, r.updated, r.removed, r.folders), (0, 2, 0, Some(3)));
    assert_eq!(v.shown(&plan.id), pair("Plan", "PROJECTS/Plan.md"));
    assert_eq!(v.shown(&deep_note.id), pair("notes", "PROJECTS/DEEP/notes.txt"));
    for (id, name, rel) in [(&projects.id, "PROJECTS", "PROJECTS"), (&deep.id, "DEEP", "PROJECTS/DEEP")] {
        let f = v.store.get_folder(id).expect("the same folder");
        assert_eq!((f.name.as_str(), rel_to(v.dir.path(), f.dir_path.as_deref().expect("dir")).as_str()), (name, rel));
    }
    assert_eq!(v.scan().updated, 0);

    let root = v.store.vault_root_folder(&v.id).expect("root").id.clone();
    v.store.move_folder(&deep.id, Some(&root)).expect("move").expect("moved");
    assert_eq!(names_in(v.dir.path()), ["DEEP", "Inbox.md", "PROJECTS"]);
    assert_eq!(v.shown(&deep_note.id), pair("notes", "DEEP/notes.txt"));
    edit(&mut v.store, &plan.id, refolder(Some(&deep.id)));
    assert_eq!(names_in(&v.at("DEEP")), ["Plan.md", "notes.txt"]);
}

#[test]
fn a_note_in_the_trash_goes_back_to_its_folder_under_the_folders_new_name() {
    let mut v = Vault::new();
    let deep_note = by_title(&v.store, "notes");
    let deep = folder_named(&v.store, "Deep");
    v.store.trash(&deep_note.id).expect("trash");
    v.respell("Projects", "PROJECTS");
    v.scan();
    let from = v.store.get(&deep_note.id).expect("note").trashed_from.clone().expect("origin");
    assert_eq!(rel_to(v.dir.path(), &from), "PROJECTS/Deep/notes.txt");
    v.store.restore(&deep_note.id).expect("restore");
    assert_eq!(names_in(v.dir.path()), ["Inbox.md", "PROJECTS"]);
    assert_eq!(v.shown(&deep_note.id), pair("notes", "PROJECTS/Deep/notes.txt"));
    assert_eq!(v.store.get(&deep_note.id).expect("note").folder_id, Some(deep.id));
}

#[test]
fn a_rename_by_capitals_and_new_text_arrive_in_one_scan_and_count_once() {
    let mut v = Vault::new();
    let inbox = by_title(&v.store, "Inbox");
    v.respell("Inbox.md", "inbox.md");
    fs::write(v.at("inbox.md"), "from the other computer\n").expect("write");
    later(v.at("inbox.md"));
    assert_eq!(v.scan().updated, 1);
    assert_eq!(v.shown(&inbox.id), pair("inbox", "inbox.md"));
    assert_eq!(v.store.get(&inbox.id).expect("inbox").body, "from the other computer\n");
}

#[test]
fn a_renamed_note_whose_text_cannot_be_read_still_gets_its_new_name() {
    let mut v = Vault::new();
    let inbox = by_title(&v.store, "Inbox");
    v.respell("Inbox.md", "INBOX.md");
    fs::write(v.at("INBOX.md"), [0xff, 0xfe, 0x41]).expect("not text");
    later(v.at("INBOX.md"));
    assert_eq!(v.scan().updated, 1);
    assert_eq!(v.shown(&inbox.id), pair("INBOX", "INBOX.md"));
    assert_eq!(v.store.get(&inbox.id).expect("inbox").body, inbox.body, "its last text is kept");
    assert_eq!(v.scan().updated, 0);
}

#[test]
fn a_name_outside_ascii_and_an_extension_are_respelled_too() {
    let mut v = Vault::new();
    fs::write(v.at("été.md"), "summer\n").expect("write");
    fs::write(v.at("Loud.MD"), "loud\n").expect("write");
    v.scan();
    let (summer, loud) = (by_title(&v.store, "été"), by_title(&v.store, "Loud"));
    v.respell("été.md", "Été.md");
    v.respell("Loud.MD", "Loud.md");
    assert_eq!(v.scan().updated, 2);
    assert_eq!(v.shown(&summer.id), pair("Été", "Été.md"));
    assert_eq!(v.shown(&loud.id), pair("Loud", "Loud.md"));
}

#[test]
fn a_save_that_fails_during_the_scan_leaves_the_old_title_and_paths_for_the_next_one() {
    let mut v = Vault::new();
    let plan = by_title(&v.store, "Plan");
    v.respell("Projects/Plan.md", "Projects/PLAN.md");
    v.respell("Projects", "PROJECTS");
    let before = v.store.serialize();
    v.bench.fail_writes(true);
    v.store.scan_vault(&v.id, &ScanOpts::default()).expect_err("the library cannot be saved");
    v.bench.fail_writes(false);
    let after = v.store.serialize();
    for key in ["notes", "folders"] {
        assert_eq!(after[key], before[key], "{key}");
    }
    assert_eq!(names_in(&v.at("PROJECTS")), ["Deep", "PLAN.md", "image.png"], "a scan never touches a file");
    assert_eq!(v.scan().updated, 2);
    assert_eq!(v.shown(&plan.id), pair("PLAN", "PROJECTS/PLAN.md"));
}

#[test]
fn where_a_disk_keeps_both_spellings_a_scan_never_swaps_one_for_the_other() {
    let mut v = Vault::new();
    if !case_sensitive(v.dir.path()) {
        return;
    }
    let (inbox, projects) = (by_title(&v.store, "Inbox"), folder_named(&v.store, "Projects"));
    fs::copy(v.at("Inbox.md"), v.at("INBOX.md")).expect("copy");
    fs::create_dir(v.at("PROJECTS")).expect("mkdir");
    for _ in 0..3 {
        v.scan();
        v.scan_paths(&["Inbox.md", "INBOX.md", "PROJECTS", "Projects"]);
        assert_eq!(v.shown(&inbox.id), pair("Inbox", "Inbox.md"));
        let f = v.store.get_folder(&projects.id).expect("projects");
        assert_eq!((f.name.as_str(), f.dir_path.as_deref()), ("Projects", projects.dir_path.as_deref()));
    }
    fs::remove_file(v.at("Inbox.md")).expect("rm");
    v.scan();
    assert_eq!(v.shown(&inbox.id), pair("INBOX", "INBOX.md"), "once one is left, the note follows it");
}

#[test]
fn a_note_or_folder_whose_file_is_gone_never_takes_the_path_of_another_one() {
    let mut v = Vault::new();
    if !case_sensitive(v.dir.path()) {
        return;
    }
    let root = v.store.vault_root_folder(&v.id).expect("root").id.clone();
    let make = |v: &mut Vault, title: &str| v.store.create_vault_note(&root, note(Some(title), title)).expect("create");
    let (lower, upper) = (make(&mut v, "draft"), make(&mut v, "Draft"));
    let work = v.store.create_folder("work", Some(&root)).expect("folder");
    let other = v.store.create_folder("Work", Some(&root)).expect("folder");
    fs::write(v.at("work/one.md"), "one\n").expect("write");
    v.scan();
    fs::remove_file(v.at("Draft.md")).expect("rm");
    fs::remove_dir(v.at("Work")).expect("rmdir");
    v.scan();
    assert_eq!(v.shown(&lower.id), pair("draft", "draft.md"));
    assert!(v.store.get(&upper.id).is_none_or(|n| n.file_path == upper.file_path), "the other note does not point at the same file");
    assert_eq!(v.store.get_folder(&work.id).expect("work").dir_path, work.dir_path);
    assert!(v.store.get_folder(&other.id).is_none_or(|f| f.dir_path == other.dir_path), "the other folder does not point at the same directory");
}

#[test]
fn a_scan_of_named_paths_reads_the_file_it_is_given_where_two_folders_differ_in_capitals() {
    let mut v = Vault::new();
    if !case_sensitive(v.dir.path()) {
        return;
    }
    let root = v.store.vault_root_folder(&v.id).expect("root").id.clone();
    for name in ["Work", "work"] {
        v.store.create_folder(name, Some(&root)).expect("folder");
    }
    fs::write(v.at("Work/one.md"), "upper\n").expect("write");
    v.scan();
    let one = by_title(&v.store, "one");
    fs::write(v.at("work/one.md"), "lower\n").expect("write");
    fs::write(v.at("Work/one.md"), "upper, edited\n").expect("write");
    later(v.at("Work/one.md"));
    v.scan_paths(&["Work/one.md"]);
    assert_eq!(v.shown(&one.id), pair("one", "Work/one.md"));

    fs::create_dir(v.at("PROJECTS")).expect("mkdir");
    fs::write(v.at("PROJECTS/Other.md"), "there\n").expect("write");
    v.scan();
    let other = by_title(&v.store, "Other");
    fs::write(v.at("Projects/Other.md"), "here\n").expect("write");
    v.scan_paths(&["Projects/Other.md"]);
    assert_eq!(v.shown(&other.id), pair("Other", "PROJECTS/Other.md"), "its own file is still there");
}

#[test]
fn a_scan_of_named_paths_goes_by_the_spelling_on_the_disk() {
    for paths in [&["INBOX.md"][..], &["Inbox.md", "INBOX.md"], &["INBOX.md", "Inbox.md"]] {
        let mut v = Vault::new();
        let inbox = by_title(&v.store, "Inbox");
        v.respell("Inbox.md", "INBOX.md");
        let r = v.scan_paths(paths);
        assert_eq!((r.added, r.updated, r.removed, r.notes), (0, 1, 0, None), "{paths:?}");
        assert_eq!(v.shown(&inbox.id), pair("INBOX", "INBOX.md"), "{paths:?}");
    }
}

#[test]
fn a_late_word_of_the_old_name_does_not_bring_it_back() {
    let mut v = Vault::new();
    if case_sensitive(v.dir.path()) {
        return;
    }
    let inbox = by_title(&v.store, "Inbox");
    v.respell("Inbox.md", "INBOX.md");
    assert_eq!(v.scan_paths(&["Inbox.md"]).updated, 1, "the old name alone is enough to find the new one");
    assert_eq!(v.shown(&inbox.id), pair("INBOX", "INBOX.md"));
    assert_eq!(v.scan_paths(&["Inbox.md", "inbox.md"]).updated, 0);
    assert_eq!(v.shown(&inbox.id), pair("INBOX", "INBOX.md"));
    fs::write(v.at("Fresh.md"), "fresh\n").expect("write");
    assert_eq!(v.scan_paths(&["FRESH.md"]).added, 1);
    assert_eq!(by_title(&v.store, "Fresh").file_path, Some(s(v.at("Fresh.md"))));
}

#[test]
fn a_file_named_inside_a_folder_with_new_capitals_is_enough_to_find_the_folders_new_name() {
    let mut v = Vault::new();
    let plan = by_title(&v.store, "Plan");
    v.respell("Projects", "PROJECTS");
    fs::write(v.at("PROJECTS/New.md"), "new\n").expect("write");
    assert_eq!(v.scan_paths(&["PROJECTS/New.md"]).added, 1);
    assert_eq!(by_title(&v.store, "New").file_path, Some(s(v.at("PROJECTS/New.md"))));
    assert_eq!(v.shown(&plan.id), pair("Plan", "PROJECTS/Plan.md"));
}

#[test]
fn a_scan_of_named_paths_sees_a_folder_renamed_by_capitals_and_leaves_an_unchanged_one_alone() {
    let mut v = Vault::new();
    let (plan, projects) = (by_title(&v.store, "Plan"), folder_named(&v.store, "Projects"));
    let r = v.scan_paths(&["Projects", "Projects/Deep"]);
    assert_eq!((r.updated, r.notes), (0, None), "nothing asks for the whole folder");
    v.respell("Projects", "PROJECTS");
    assert_eq!(v.scan_paths(&["Projects", "PROJECTS"]).updated, 2);
    assert_eq!(v.store.get_folder(&projects.id).expect("projects").name, "PROJECTS");
    assert_eq!(v.shown(&plan.id), pair("Plan", "PROJECTS/Plan.md"));
}

#[test]
fn a_note_in_the_notes_folder_takes_the_new_title_and_one_named_by_its_first_line_keeps_an_empty_one() {
    let mut h = Home::new();
    let named = h.store.create(note(Some("Trip"), "pack\n")).expect("named");
    let by_line = h.store.create(note(None, "shopping\n- eggs\n")).expect("by line");
    let by_hand = h.store.create(note(None, "ideas\n")).expect("by hand");
    fs::rename(h.at(&["Trip.md"]), h.at(&["TRIP.md"])).expect("rename");
    fs::rename(h.at(&["shopping.md"]), h.at(&["Shopping.md"])).expect("rename");
    fs::write(h.at(&["Shopping.md"]), "Shopping\n- eggs\n").expect("write");
    later(h.at(&["Shopping.md"]));
    fs::rename(h.at(&["ideas.md"]), h.at(&["Ideas.md"])).expect("rename");
    let id = h.id.clone();
    assert_eq!(scan(&mut h.store, &id).updated, 3);
    let title = |id: &str| h.store.get(id).expect("note").title.clone();
    assert_eq!((title(&named.id).as_str(), title(&by_line.id).as_str(), title(&by_hand.id).as_str()), ("TRIP", "", "Ideas"));

    let folder = h.store.create_folder("Work", None).expect("folder");
    for n in [&named, &by_line, &by_hand] {
        edit(&mut h.store, &n.id, refolder(Some(&folder.id)));
    }
    assert_eq!(names_in(&h.at(&["Work"])), ["Ideas.md", "Shopping.md", "TRIP.md"]);
}

#[test]
fn a_note_whose_title_says_more_than_its_file_name_keeps_it_when_only_its_folder_is_renamed() {
    let mut h = Home::new();
    let work = h.store.create_folder("work", None).expect("folder");
    let inside = |title: &str| notes_core::store::NoteInput { folder_id: Some(work.id.clone()), ..note(Some(title), "x\n") };
    let (first, second) = (h.store.create(inside("Plan: trip?")).expect("first"), h.store.create(inside("Plan: trip?")).expect("second"));
    assert_eq!(h.file_name(&second.id), "Plan trip 2.md");
    fs::rename(h.at(&["work"]), h.at(&["Work"])).expect("rename");
    let id = h.id.clone();
    assert_eq!(scan(&mut h.store, &id).updated, 2);
    for n in [&first, &second] {
        assert_eq!(h.store.get(&n.id).expect("note").title, "Plan: trip?");
    }
    assert_eq!(by_path(&h.store, &h.at(&["Work", "Plan trip 2.md"])).file_path, Some(s(h.at(&["Work", "Plan trip 2.md"]))));
}

struct SystemBinIn(PathBuf);

impl Bin for SystemBinIn {
    fn recycle(&self, file_path: &str) -> Recycled {
        let bin_path = self.0.join("binned.md");
        fs::rename(file_path, &bin_path).expect("into the bin");
        Recycled::Sent { from: file_path.to_owned(), bin_path: Some(s(&bin_path)) }
    }

    fn name(&self) -> &'static str {
        "Recycle Bin"
    }

    fn holds(&self, path: &str) -> bool {
        Path::new(path).parent() == Some(self.0.as_path())
    }

    fn record_of(&self, _bin_path: &str) -> Option<String> {
        None
    }

    fn reachable(&self, _bin_path: &str) -> bool {
        true
    }
}

#[test]
fn a_note_put_back_from_the_system_bin_under_other_capitals_comes_back_with_its_new_title() {
    let mut v = Vault::new();
    let bin = temp("notes-respelled-bin-");
    v.store = v.store.with_bin(Arc::new(SystemBinIn(bin.path().to_path_buf())));
    let inbox = by_title(&v.store, "Inbox");
    v.store.trash(&inbox.id).expect("trash");
    fs::rename(bin.path().join("binned.md"), v.at("INBOX.md")).expect("put back");
    assert_eq!(v.scan().updated, 1);
    assert_eq!(v.shown(&inbox.id), pair("INBOX", "INBOX.md"));
    let back = v.store.get(&inbox.id).expect("inbox");
    assert_eq!((back.is_trashed(), back.trashed_from.clone()), (false, None));
}

#[test]
fn a_note_put_back_from_the_system_bin_into_a_folder_made_again_under_other_capitals_points_at_its_file() {
    let mut v = Vault::new();
    let bin = temp("notes-respelled-bin-");
    v.store = v.store.with_bin(Arc::new(SystemBinIn(bin.path().to_path_buf())));
    let deep = by_title(&v.store, "notes");
    v.store.trash(&deep.id).expect("trash");
    fs::remove_dir(v.at("Projects/Deep")).expect("rmdir");
    v.scan();
    fs::create_dir(v.at("Projects/DEEP")).expect("mkdir");
    v.scan();
    fs::rename(bin.path().join("binned.md"), v.at("Projects/DEEP/notes.txt")).expect("put back");
    v.scan_paths(&["Projects/DEEP/notes.txt"]);
    assert_eq!(v.shown(&deep.id), pair("notes", "Projects/DEEP/notes.txt"));
}

#[test]
fn a_locked_note_takes_the_new_title_and_stays_locked() {
    let mut h = Home::new();
    let id = h.id.clone();
    fs::write(h.at(&["diary.mdlock"]), lock_json().to_string()).expect("lock");
    fs::write(h.at(&["locked note.mdlock"]), lock_json().to_string()).expect("lock");
    scan(&mut h.store, &id);
    let (diary, unnamed) = (by_title(&h.store, "diary"), by_title(&h.store, "locked note"));
    fs::rename(h.at(&["diary.mdlock"]), h.at(&["Diary.mdlock"])).expect("rename");
    fs::rename(h.at(&["locked note.mdlock"]), h.at(&["Locked note.mdlock"])).expect("rename");
    assert_eq!(scan(&mut h.store, &id).updated, 2);
    let now = h.store.get(&diary.id).expect("diary");
    assert_eq!((now.title.as_str(), now.body.as_str(), now.lock == diary.lock), ("Diary", "", true));
    assert_eq!(h.store.get(&unnamed.id).expect("unnamed").title, "", "the name of a locked note without a title");
}

#[test]
fn a_linked_file_that_turns_up_in_a_new_vault_under_other_capitals_keeps_the_title_it_was_given() {
    let dir = temp("notes-vault-linked-");
    fs::write(dir.path().join("Thesis.md"), "draft\n").expect("write");
    let bench = Bench::new();
    let mut store = bench.open();
    let given = json!({ "id": "linked", "title": "My thesis", "filePath": dir.path().join("thesis.md"), "fileKind": "text", "body": "draft\n" });
    store.library.notes.push(Arc::new(notes_core::model::sanitize_note(&given, 0).expect("note")));
    let id = add(&mut store, dir.path());
    scan(&mut store, &id);
    let n = store.get("linked").expect("the linked note");
    assert_eq!((n.title.as_str(), n.file_path.clone(), n.vault_id.as_deref()), ("My thesis", Some(s(dir.path().join("Thesis.md"))), Some(id.as_str())));
}

#[test]
fn a_library_saved_with_the_old_spelling_is_put_right_by_its_next_scan() {
    let mut v = Vault::new();
    let plan = by_title(&v.store, "Plan");
    edit(&mut v.store, &plan.id, retitle("PLAN"));
    let old = s(v.at("Projects/Plan.md"));
    mutate(&mut v.store, &plan.id, |n| {
        n.title = "Plan".to_owned();
        n.file_path = Some(old);
    });
    v.store.save().expect("save");
    v.store = v.bench.open();
    assert_eq!(v.shown(&plan.id), pair("Plan", "Projects/Plan.md"));
    assert_eq!(v.scan().updated, 1);
    assert_eq!(v.shown(&plan.id), pair("PLAN", "Projects/PLAN.md"));
}

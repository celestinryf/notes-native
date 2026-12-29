use std::collections::{BTreeMap, BTreeSet};
#[path = "support/faulty_disk.rs"]
mod faulty_disk;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use faulty_disk::{Faults, FaultyDisk, Step};
use notes_core::disk::{Disk, RealDisk};
use notes_core::git::Git;
use notes_core::history::{
    CommitResult, History, HistoryOptions, Hooks, KeptOut, Pulled, StageEntry, SyncResult, TreeChange, conflict_name, parse_diff_tree, parse_merge_tree, stamp_of,
};
use notes_core::version_timing::uniform_timing;
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

const T0: i64 = 1_700_000_000_000;

fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().expect("a temp dir")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn git_fails(dir: &Path, args: &[&str]) -> bool {
    !Command::new("git").args(args).current_dir(dir).output().expect("git runs").status.success()
}

fn bare() -> tempfile::TempDir {
    let dir = tmp();
    git(dir.path(), &["init", "-q", "--bare", "-b", "main"]);
    dir
}

fn write(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir");
    }
    fs::write(path, text).expect("write a file");
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("read a file")
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = walk(dir, dir);
    out.sort();
    out
}

fn walk(root: &Path, dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .expect("read dir")
        .flat_map(|e| {
            let path = e.expect("entry").path();
            if path.is_dir() { walk(root, &path) } else { vec![path.strip_prefix(root).expect("inside").to_string_lossy().replace('\\', "/")] }
        })
        .collect()
}

struct Computer {
    _data: tempfile::TempDir,
    tree: tempfile::TempDir,
    history: History,
    pulled: Arc<Mutex<Vec<Pulled>>>,
}

impl Computer {
    fn with_disk(remote: &Path, disk: Option<Arc<FaultyDisk>>, kept: Vec<String>) -> Self {
        let data = tmp();
        let tree = tmp();
        let tree_path = tree.path().to_path_buf();
        let pulled = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&pulled);
        let kept_root = tree.path().to_path_buf();
        let hooks = Hooks {
            work_tree: Box::new(move || Some(tree_path.clone())),
            kept_out: Box::new(move || kept.iter().map(|rel| KeptOut { id: rel.clone(), file_path: Some(kept_root.join(rel)) }).collect()),
            on_pulled: Box::new(move |p| {
                record.lock().expect("pulled").push(p.clone());
                Ok(())
            }),
            ..Hooks::default()
        };
        let mut options = HistoryOptions { timing: uniform_timing(10), git: Git::find(), hooks, ..HistoryOptions::default() };
        if let Some(disk) = disk {
            options.disk = disk;
        }
        let mut history = History::new(data.path(), options);
        history.configure(true, &remote.to_string_lossy());
        Self { _data: data, tree, history, pulled }
    }

    fn new(remote: &Path) -> Self {
        Self::with_disk(remote, None, Vec::new())
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.tree.path().join(rel)
    }

    fn put(&self, rel: &str, text: &str) {
        write(&self.at(rel), text);
    }

    fn text(&self, rel: &str) -> String {
        read(&self.at(rel))
    }

    fn files(&self) -> Vec<String> {
        files_in(self.tree.path())
    }

    fn sync(&mut self, now: i64) -> SyncResult {
        self.history.sync(now)
    }
}

fn copy_name(rel: &str, now: i64, n: u32) -> String {
    let count = if n > 1 { format!(" {n}") } else { String::new() };
    let (stem, ext) = rel.rsplit_once('.').map_or((rel.to_owned(), String::new()), |(s, e)| (s.to_owned(), format!(".{e}")));
    format!("{stem} (conflict {}{count}){ext}", stamp_of(now))
}

#[test]
fn an_edit_synced_on_one_computer_reaches_the_other() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("Plan.md", "from A\n");
    assert_eq!(a.sync(T0), SyncResult::Done);
    assert_eq!(git(remote.path(), &["rev-list", "--count", "main"]), "1");
    assert_eq!(b.sync(T0 + 1000), SyncResult::Done);
    assert_eq!(b.text("Plan.md"), "from A\n");
    assert_eq!(b.pulled.lock().expect("pulled").last().map(|p| p.changed.clone()), Some(vec!["Plan.md".to_owned()]));
    assert_eq!(b.history.status().commits, 1);
}

#[test]
fn edits_to_different_notes_on_both_computers_both_survive_on_both() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("Shared.md", "start\n");
    a.sync(T0);
    b.sync(T0);
    a.put("A.md", "only on A\n");
    b.put("B.md", "only on B\n");
    assert_eq!(a.sync(T0 + 1000), SyncResult::Done);
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    assert!(b.pulled.lock().expect("pulled").last().is_some_and(|p| p.merged && p.changed == ["A.md"]));
    assert_eq!(a.sync(T0 + 3000), SyncResult::Done);
    for c in [&a, &b] {
        assert_eq!(c.files(), ["A.md", "B.md", "Shared.md"]);
        assert_eq!(c.text("A.md"), "only on A\n");
        assert_eq!(c.text("B.md"), "only on B\n");
    }
    assert!(git(a.history.dir(), &["log", "-1", "--format=%s"]).starts_with("sync "));
}

#[test]
fn the_same_note_edited_on_both_keeps_one_text_and_makes_the_other_a_conflict_copy_numbered_within_a_minute() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("Note.md", "start\n");
    a.sync(T0);
    b.sync(T0);
    a.put("Note.md", "A's words\n");
    b.put("Note.md", "B's words\n");
    a.sync(T0 + 1000);
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    let first = copy_name("Note.md", T0 + 2000, 1);
    assert_eq!(b.text("Note.md"), "B's words\n", "this computer keeps its own text");
    assert_eq!(b.text(&first), "A's words\n", "the other computer's text is a copy");
    assert!(b.files().iter().all(|f| !f.contains(".tmp")));
    assert!(!b.text("Note.md").contains("<<<<<<<"));
    a.sync(T0 + 3000);
    assert_eq!(a.text("Note.md"), "B's words\n");
    assert_eq!(a.text(&first), "A's words\n");

    a.put("Note.md", "A again\n");
    b.put("Note.md", "B again\n");
    a.sync(T0 + 4000);
    assert_eq!(b.sync(T0 + 5000), SyncResult::Done);
    assert_eq!(stamp_of(T0 + 5000), stamp_of(T0 + 2000), "both conflicts fall in the same minute");
    let second = copy_name("Note.md", T0 + 5000, 2);
    assert_eq!(b.text(&second), "A again\n");
    assert_eq!(b.text(&first), "A's words\n");
    assert_eq!(b.text("Note.md"), "B again\n");
}

#[test]
fn two_computers_that_saved_versions_before_ever_syncing_merge_their_notes() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.history.state.remote.clear();
    b.history.state.remote.clear();
    a.put("From A.md", "a\n");
    b.put("From B.md", "b\n");
    assert_eq!(a.history.commit(T0, None), CommitResult::Committed);
    assert_eq!(b.history.commit(T0, None), CommitResult::Committed);
    a.history.state.remote = remote.path().to_string_lossy().into_owned();
    b.history.state.remote = remote.path().to_string_lossy().into_owned();
    assert_eq!(a.sync(T0 + 1000), SyncResult::Done);
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done, "{:?}", b.history.status().last_error);
    assert_eq!(b.files(), ["From A.md", "From B.md"]);
    assert_eq!(a.sync(T0 + 3000), SyncResult::Done);
    assert_eq!(a.files(), ["From A.md", "From B.md"]);
}

#[test]
fn a_note_deleted_on_one_computer_and_edited_on_the_other_keeps_the_edit() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("Doomed.md", "start\n");
    a.sync(T0);
    b.sync(T0);
    fs::remove_file(a.at("Doomed.md")).expect("remove");
    b.put("Doomed.md", "kept by an edit\n");
    a.sync(T0 + 1000);
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    assert_eq!(b.text("Doomed.md"), "kept by an edit\n");
    assert_eq!(b.files(), ["Doomed.md"]);
    a.sync(T0 + 3000);
    assert_eq!(a.text("Doomed.md"), "kept by an edit\n");
}

#[test]
fn a_note_deleted_on_one_computer_leaves_the_other_when_it_was_untouched_there() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    let discarded = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&discarded);
    b.history.hooks.discard_file = Some(Box::new(move |file: &Path| {
        seen.lock().expect("discarded").push(file.to_path_buf());
        fs::remove_file(file)
    }));
    a.put("Old.md", "old\n");
    a.put("Keep.md", "keep\n");
    a.sync(T0);
    b.sync(T0);
    fs::remove_file(a.at("Old.md")).expect("remove");
    a.sync(T0 + 1000);
    b.sync(T0 + 2000);
    assert_eq!(b.files(), ["Keep.md"]);
    assert_eq!(*discarded.lock().expect("discarded"), [b.at("Old.md")]);
}

#[test]
fn renames_on_one_computer_reach_the_other_including_a_case_only_rename() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("folder/First.md", "first\n");
    a.put("case.md", "case\n");
    a.sync(T0);
    b.sync(T0);
    fs::rename(a.at("folder/First.md"), a.at("Moved.md")).expect("rename");
    fs::rename(a.at("case.md"), a.at("Case.md")).expect("rename");
    assert_eq!(a.sync(T0 + 1000), SyncResult::Done);
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    assert_eq!(b.files(), ["Case.md", "Moved.md"]);
    assert_eq!(b.text("Moved.md"), "first\n");
    assert_eq!(b.text("Case.md"), "case\n");
}

#[test]
fn a_case_only_folder_rename_reaches_the_other_computer_and_is_not_undone_by_later_syncs() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("outer/inner/One.md", "one\n");
    a.put("outer/inner/Two.md", "two\n");
    a.sync(T0);
    b.sync(T0);
    fs::rename(a.at("outer/inner"), a.at("outer/Inner")).expect("rename");
    fs::rename(a.at("outer"), a.at("Outer")).expect("rename");
    assert_eq!(a.sync(T0 + 1000), SyncResult::Done);
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    let renamed = git(remote.path(), &["rev-parse", "main"]);
    for round in 0..2 {
        assert_eq!(b.sync(T0 + 3000 + round), SyncResult::Done);
        assert_eq!(a.sync(T0 + 4000 + round), SyncResult::Done);
    }
    assert_eq!(git(remote.path(), &["rev-parse", "main"]), renamed, "nothing renames it back");
    for c in [&a, &b] {
        assert_eq!(c.files(), ["Outer/Inner/One.md", "Outer/Inner/Two.md"]);
        assert_eq!(c.text("Outer/Inner/One.md"), "one\n");
    }
}

#[test]
fn a_folder_renamed_together_with_its_only_note_keeps_its_new_name() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("folder/Old.md", "text\n");
    a.sync(T0);
    b.sync(T0);
    fs::rename(a.at("folder"), a.at("Folder")).expect("rename");
    fs::rename(a.at("Folder/Old.md"), a.at("Folder/New.md")).expect("rename");
    for at in [T0 + 1000, T0 + 2000] {
        assert_eq!(a.sync(at), SyncResult::Done);
        assert_eq!(b.sync(at + 1), SyncResult::Done);
    }
    for c in [&a, &b] {
        assert_eq!(c.files(), ["Folder/New.md"]);
    }
}

#[test]
fn a_note_renamed_two_ways_or_renamed_and_edited_ends_as_one_name_without_losing_text() {
    for edited in [false, true] {
        let remote = bare();
        let mut a = Computer::new(remote.path());
        let mut b = Computer::new(remote.path());
        a.put("note.md", "start\n");
        a.sync(T0);
        b.sync(T0);
        fs::rename(a.at("note.md"), a.at("Note.md")).expect("rename");
        if edited {
            a.put("Note.md", "a new text from A\n");
            b.put("note.md", "start\nand B\n");
        } else {
            fs::rename(b.at("note.md"), b.at("NOTE.md")).expect("rename");
        }
        for round in 1..=3 {
            assert_eq!(a.sync(T0 + 1000 * round), SyncResult::Done);
            assert_eq!(b.sync(T0 + 1000 * round + 1), SyncResult::Done);
        }
        let settled = git(remote.path(), &["rev-parse", "main"]);
        assert_eq!(a.sync(T0 + 9000), SyncResult::Done);
        assert_eq!(b.sync(T0 + 9001), SyncResult::Done);
        assert_eq!(git(remote.path(), &["rev-parse", "main"]), settled, "the syncs settle");
        assert_eq!(a.files(), b.files());
        let texts: Vec<String> = a.files().iter().map(|f| a.text(f)).collect();
        if edited {
            assert_eq!(texts.len(), 2, "{:?}", a.files());
            assert!(texts.contains(&"a new text from A\n".to_owned()) && texts.contains(&"start\nand B\n".to_owned()), "{texts:?}");
        } else {
            assert_eq!(texts, ["start\n"]);
        }
    }
}

#[test]
fn a_note_renamed_two_ways_with_the_same_line_edited_keeps_both_texts_and_no_conflict_marks() {
    let lines = |word: &str| format!("one\ntwo\nthree\n{word}\nfive\nsix\nseven\n");
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("note.md", &lines("four"));
    a.sync(T0);
    b.sync(T0);
    for (c, name, word) in [(&a, "Note.md", "from A"), (&b, "NOTE.md", "from B")] {
        fs::rename(c.at("note.md"), c.at(name)).expect("rename");
        c.put(name, &lines(word));
    }
    settle(remote.path(), &mut a, &mut b);
    let files = b.files();
    assert_eq!(files.len(), 2, "{files:?}");
    let copy = files.iter().find(|f| f.contains("(conflict ")).expect("the conflict copy");
    assert!(files.contains(&"NOTE.md".to_owned()), "{files:?}");
    assert_eq!(b.text("NOTE.md"), lines("from B"));
    assert_eq!(b.text(copy), lines("from A"));
}

#[test]
fn two_new_notes_of_one_name_in_a_folder_renamed_two_ways_are_both_kept() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("folder/one.md", "one\n");
    a.sync(T0);
    b.sync(T0);
    for (c, name) in [(&a, "FOLDER"), (&b, "Folder")] {
        fs::rename(c.at("folder"), c.at(name)).expect("rename");
        c.put(&format!("{name}/new.md"), &format!("from {name}\n"));
    }
    settle(remote.path(), &mut a, &mut b);
    let files = b.files();
    assert_eq!(files.len(), 3, "{files:?}");
    let copy = files.iter().find(|f| f.contains("(conflict ")).expect("the conflict copy");
    assert!(files.contains(&"Folder/new.md".to_owned()), "{files:?}");
    assert_eq!(b.text("Folder/new.md"), "from Folder\n");
    assert_eq!(b.text(copy), "from FOLDER\n");
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn a_note_moved_into_a_renamed_folder_never_replaces_the_one_already_there() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("folder/Note.md", "upper\n");
    a.put("folder/note.md", "lower\n");
    a.sync(T0);
    b.sync(T0);
    a.put("folder/note.md", "lower\nedited on A\n");
    fs::rename(b.at("folder"), b.at("Folder")).expect("rename");
    b.put("Folder/note.md", "a new text from B\n");
    settle(remote.path(), &mut a, &mut b);
    assert_eq!(b.text("Folder/note.md"), "a new text from B\n");
    let mut texts: Vec<String> = b.files().iter().map(|f| b.text(f)).collect();
    texts.sort();
    assert_eq!(texts, ["a new text from B\n", "lower\nedited on A\n", "upper\n"]);
}

fn commit_elsewhere(remote: &Path, notes: &[(&str, &str)]) {
    let texts = tmp();
    git(remote, &["read-tree", "--empty"]);
    for (name, text) in notes {
        let file = texts.path().join("text");
        write(&file, text);
        let blob = git(remote, &["hash-object", "-w", "--no-filters", &file.to_string_lossy()]);
        git(remote, &["-c", "core.ignorecase=false", "update-index", "--add", "--cacheinfo", &format!("100644,{blob},{name}")]);
    }
    let tree = git(remote, &["write-tree"]);
    let commit = git(remote, &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit-tree", &tree, "-p", "main", "-m", "elsewhere"]);
    git(remote, &["update-ref", "refs/heads/main", &commit]);
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn deleting_one_note_and_editing_another_whose_name_differs_in_capitals_does_both() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    for (name, text) in [("NOTE.md", "upper\n"), ("Note.md", "middle\n"), ("note.md", "lower\n")] {
        a.put(name, text);
    }
    a.sync(T0);
    b.sync(T0);
    fs::remove_file(a.at("NOTE.md")).expect("delete");
    fs::remove_file(a.at("note.md")).expect("delete");
    a.put("Note.md", "middle\nedited\n");
    settle(remote.path(), &mut a, &mut b);
    assert_eq!(b.files(), ["Note.md"]);
    assert_eq!(b.text("Note.md"), "middle\nedited\n");
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn a_folder_renamed_inside_one_spelling_of_its_parent_leaves_the_other_parent_alone() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("folder/sub/a.md", "a\n");
    a.sync(T0);
    b.sync(T0);
    fs::rename(a.at("folder/sub"), a.at("folder/SUB")).expect("rename");
    b.put("Folder/sub/b.md", "b\n");
    settle(remote.path(), &mut a, &mut b);
    assert_eq!(a.files(), ["Folder/sub/b.md", "folder/SUB/a.md"]);
}

#[test]
fn two_notes_that_arrive_under_one_name_on_this_disk_both_keep_their_text() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    a.put("note.md", "first\n");
    a.sync(T0);
    commit_elsewhere(remote.path(), &[("NOTE.md", "second\n"), ("Note.md", "first\n")]);
    for round in 1..=3 {
        assert_eq!(a.sync(T0 + 1000 * round), SyncResult::Done);
    }
    let mut texts: Vec<String> = a.files().iter().map(|f| a.text(f)).collect();
    texts.sort();
    assert_eq!(texts, ["first\n", "second\n"], "{:?}", a.files());
}

#[test]
fn deleting_one_of_two_spellings_of_a_note_elsewhere_keeps_the_other_one_here() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    a.put("Note.md", "text\n");
    a.sync(T0);
    let elsewhere = |names: &[&str]| commit_elsewhere(remote.path(), &names.iter().map(|name| (*name, "text\n")).collect::<Vec<_>>());
    elsewhere(&["NOTE.md", "Note.md"]);
    assert_eq!(a.sync(T0 + 1000), SyncResult::Done);
    elsewhere(&["Note.md"]);
    assert_eq!(a.sync(T0 + 2000), SyncResult::Done);
    assert_eq!(a.sync(T0 + 3000), SyncResult::Done);
    assert_eq!(a.files(), ["Note.md"]);
    assert_eq!(a.text("Note.md"), "text\n");
    assert_eq!(git(remote.path(), &["ls-tree", "--name-only", "main"]), "Note.md");
    elsewhere(&["NOTE.md", "Note.md"]);
    assert_eq!(a.sync(T0 + 4000), SyncResult::Done);
    elsewhere(&["note.md"]);
    assert_eq!(a.sync(T0 + 5000), SyncResult::Done);
    assert_eq!(a.sync(T0 + 6000), SyncResult::Done);
    assert_eq!(a.files(), ["note.md"]);
    assert_eq!(a.text("note.md"), "text\n");
}

#[test]
fn a_folder_renamed_on_one_computer_and_its_note_on_the_other_end_as_one_name() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("folder/one.md", "one\n");
    a.sync(T0);
    b.sync(T0);
    fs::rename(a.at("folder"), a.at("FOLDER")).expect("rename");
    fs::rename(b.at("folder/one.md"), b.at("folder/ONE.md")).expect("rename");
    for round in 1..=3 {
        assert_eq!(a.sync(T0 + 1000 * round), SyncResult::Done);
        assert_eq!(b.sync(T0 + 1000 * round + 1), SyncResult::Done);
    }
    assert_eq!(a.files(), b.files());
    let names = git(remote.path(), &["ls-tree", "-r", "--name-only", "main"]);
    assert_eq!(names.lines().collect::<Vec<_>>(), a.files());
}

fn settle(remote: &Path, a: &mut Computer, b: &mut Computer) {
    for round in 1..=3 {
        assert_eq!(a.sync(T0 + 1000 * round), SyncResult::Done);
        assert_eq!(b.sync(T0 + 1000 * round + 1), SyncResult::Done);
    }
    let head = git(remote, &["rev-parse", "main"]);
    assert_eq!(a.sync(T0 + 9000), SyncResult::Done);
    assert_eq!(b.sync(T0 + 9001), SyncResult::Done);
    assert_eq!(git(remote, &["rev-parse", "main"]), head, "the syncs settle");
    assert_eq!(a.files(), b.files());
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn one_folder_made_with_different_capitals_on_two_computers_settles_on_one_name() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("Start.md", "start\n");
    a.sync(T0);
    b.sync(T0);
    a.put("Folder/a.md", "a\n");
    b.put("folder/b.md", "b\n");
    settle(remote.path(), &mut a, &mut b);
    assert_eq!(a.files(), ["Start.md", "folder/a.md", "folder/b.md"]);
}

#[test]
fn a_folder_renamed_two_ways_with_a_new_note_settles_on_one_name() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("folder/one.md", "one\n");
    a.sync(T0);
    b.sync(T0);
    fs::rename(a.at("folder"), a.at("FOLDER")).expect("rename");
    a.put("FOLDER/new.md", "new\n");
    fs::rename(b.at("folder"), b.at("Folder")).expect("rename");
    settle(remote.path(), &mut a, &mut b);
    assert_eq!(a.files(), ["Folder/new.md", "Folder/one.md"]);
}

#[test]
fn a_folder_renamed_on_one_computer_keeps_the_new_name_when_the_other_added_a_note() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("folder/one.md", "one\n");
    a.sync(T0);
    b.sync(T0);
    fs::rename(a.at("folder"), a.at("Folder")).expect("rename");
    b.put("folder/new.md", "new\n");
    settle(remote.path(), &mut a, &mut b);
    assert_eq!(a.files(), ["Folder/new.md", "Folder/one.md"]);
}

#[derive(Clone, Debug)]
enum Act {
    Add { folder: usize, name: usize, spelling: usize },
    EditLine { note: usize, line: usize },
    Move { note: usize, folder: usize, name: usize, spelling: usize },
    RespellFolder { folder: usize, spelling: usize },
    Delete { note: usize },
    Sync,
}

fn acts() -> impl Strategy<Value = Vec<(bool, Act)>> {
    let act = prop_oneof![
        2 => (0..3_usize, 0..3_usize, 0..3_usize).prop_map(|(folder, name, spelling)| Act::Add { folder, name, spelling }),
        3 => (0..8_usize, 0..6_usize).prop_map(|(note, line)| Act::EditLine { note, line }),
        4 => (0..8_usize, 0..3_usize, 0..3_usize, 0..3_usize).prop_map(|(note, folder, name, spelling)| Act::Move { note, folder, name, spelling }),
        2 => (0..2_usize, 0..3_usize).prop_map(|(folder, spelling)| Act::RespellFolder { folder, spelling }),
        1 => (0..8_usize).prop_map(|note| Act::Delete { note }),
        3 => Just(Act::Sync),
    ];
    prop::collection::vec((any::<bool>(), act), 4..16)
}

fn spelled(word: &str, spelling: usize) -> String {
    match spelling {
        0 => word.to_lowercase(),
        1 => word.to_uppercase(),
        _ => word[..1].to_uppercase() + &word[1..],
    }
}

fn note_path(folder: usize, name: usize, spelling: usize) -> String {
    let name = format!("{}.md", spelled(["one", "two", "new"][name], spelling));
    match folder {
        0 => name,
        folder => format!("{}/{name}", ["folder", "extra"][folder - 1]),
    }
}

fn six_lines(mark: &str) -> String {
    (0..6).map(|line| format!("{mark} line {line}\n")).collect()
}

fn lines_on(c: &Computer) -> BTreeMap<String, usize> {
    let mut lines = BTreeMap::new();
    for file in c.files() {
        for line in c.text(&file).lines() {
            *lines.entry(line.to_owned()).or_insert(0) += 1;
        }
    }
    lines
}

fn perform(c: &Computer, act: &Act, mark: &str) {
    let files = c.files();
    let pick = |note: usize| files.get(note % files.len().max(1));
    match act {
        Act::Add { folder, name, spelling } => {
            let path = note_path(*folder, *name, *spelling);
            if !c.at(&path).exists() {
                c.put(&path, &six_lines(mark));
            }
        }
        Act::EditLine { note, line } => {
            if let Some(file) = pick(*note) {
                let text = c.text(file);
                let edited: String = text.lines().enumerate().map(|(i, old)| if i == *line { format!("{mark} edit\n") } else { format!("{old}\n") }).collect();
                c.put(file, &edited);
            }
        }
        Act::Move { note, folder, name, spelling } => {
            let path = note_path(*folder, *name, *spelling);
            if let Some(file) = pick(*note)
                && (!c.at(&path).exists() || RealDisk.same_entry(&c.at(file), &c.at(&path)))
            {
                fs::create_dir_all(c.at(&path).parent().expect("a parent")).expect("mkdir");
                fs::rename(c.at(file), c.at(&path)).expect("move");
            }
        }
        Act::RespellFolder { folder, spelling } => {
            let folder = ["folder", "extra"][*folder];
            let now = files.iter().filter_map(|f| f.split_once('/')).map(|(now, _)| now).find(|now| now.eq_ignore_ascii_case(folder));
            let to = spelled(folder, *spelling);
            if let Some(now) = now
                && !files.iter().any(|f| f.starts_with(&format!("{to}/")))
            {
                fs::rename(c.at(now), c.at(&to)).expect("rename");
            }
        }
        Act::Delete { note } => {
            if let Some(file) = pick(*note) {
                fs::remove_file(c.at(file)).expect("delete");
            }
        }
        Act::Sync => {}
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4, max_shrink_iters: 200, rng_seed: RngSeed::Fixed(20_261_222), failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn moves_capital_renames_edits_deletes_and_syncs_in_any_order_never_lose_a_line(acts in acts()) {
        let remote = bare();
        let mut a = Computer::new(remote.path());
        let mut b = Computer::new(remote.path());
        a.put("folder/one.md", &six_lines("first"));
        a.put("two.md", &six_lines("second"));
        a.sync(T0);
        b.sync(T0);
        let mut live: BTreeSet<String> = lines_on(&a).into_keys().collect();
        let mut now = T0;
        for (i, (on_a, act)) in acts.iter().enumerate() {
            now += 60_000;
            let c = if *on_a { &mut a } else { &mut b };
            if matches!(act, Act::Sync) {
                prop_assert_eq!(c.sync(now), SyncResult::Done);
                continue;
            }
            let before = lines_on(c);
            perform(c, act, &format!("step {i}"));
            let after = lines_on(c);
            live.retain(|line| after.get(line).unwrap_or(&0) >= before.get(line).unwrap_or(&0));
            live.extend(after.into_keys().filter(|line| !before.contains_key(line)));
        }
        for _ in 0..4 {
            now += 60_000;
            prop_assert_eq!(a.sync(now), SyncResult::Done);
            prop_assert_eq!(b.sync(now + 1), SyncResult::Done);
        }
        let head = git(remote.path(), &["rev-parse", "main"]);
        prop_assert_eq!(a.sync(now + 60_000), SyncResult::Done);
        prop_assert_eq!(b.sync(now + 60_001), SyncResult::Done);
        prop_assert_eq!(git(remote.path(), &["rev-parse", "main"]), head);
        prop_assert_eq!(a.files(), b.files());
        for c in [&a, &b] {
            let lines = lines_on(c);
            for line in &live {
                prop_assert!(lines.contains_key(line), "{:?} is gone from {:?}", line, c.files());
            }
        }
    }
}

#[test]
fn a_new_note_that_git_moves_beside_another_spelling_is_kept() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    a.put("old/a.md", "a\n");
    a.put("new/Note.md", "the first note\n");
    a.sync(T0);
    b.sync(T0);
    fs::rename(a.at("old/a.md"), a.at("new/a.md")).expect("move");
    fs::remove_dir(a.at("old")).expect("rmdir");
    b.put("old/note.md", "an unrelated note\n");
    b.sync(T0 + 500);
    settle(remote.path(), &mut a, &mut b);
    let texts: Vec<String> = a.files().iter().map(|f| a.text(f)).collect();
    assert_eq!(texts.len(), 3, "{:?}", a.files());
    assert!(texts.contains(&"an unrelated note\n".to_owned()) && texts.contains(&"the first note\n".to_owned()), "{texts:?}");
}

#[test]
fn a_draft_that_takes_over_a_notes_name_keeps_the_edits_made_to_both_elsewhere() {
    for draft_moves_on_a in [false, true] {
        let remote = bare();
        let mut a = Computer::new(remote.path());
        let mut b = Computer::new(remote.path());
        a.put("note.md", &six_lines("note"));
        a.put("draft.md", &six_lines("draft"));
        a.sync(T0);
        b.sync(T0);
        let (mover, editor) = if draft_moves_on_a { (&a, &b) } else { (&b, &a) };
        fs::remove_file(mover.at("note.md")).expect("delete");
        fs::rename(mover.at("draft.md"), mover.at("Note.md")).expect("rename");
        editor.put("note.md", &(six_lines("note") + "note edited\n"));
        editor.put("draft.md", &(six_lines("draft") + "draft edited\n"));
        settle(remote.path(), &mut a, &mut b);
        let lines = lines_on(&a);
        assert!(lines.contains_key("note edited") && lines.contains_key("draft edited"), "{:?}", a.files());
    }
}

#[test]
fn a_folder_that_cannot_be_renamed_yet_fails_the_sync_and_the_next_one_finishes() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let faults = Arc::new(Faults::default());
    let mut b = Computer::with_disk(remote.path(), Some(Arc::new(FaultyDisk(Arc::clone(&faults)))), Vec::new());
    a.put("folder/Note.md", "note\n");
    a.sync(T0);
    b.sync(T0);
    fs::rename(a.at("folder"), a.at("Folder")).expect("rename");
    a.sync(T0 + 1000);
    *faults.refused_moves.lock().expect("faults") = Some("Folder");
    let failed = b.sync(T0 + 2000);
    assert!(matches!(&failed, SyncResult::Failed(e) if e.contains("locked")), "{failed:?}");
    assert_eq!(b.files(), ["folder/Note.md"]);
    assert_eq!(b.text("folder/Note.md"), "note\n");
    *faults.refused_moves.lock().expect("faults") = None;
    assert_eq!(b.sync(T0 + 3000), SyncResult::Done);
    assert_eq!(b.files(), ["Folder/Note.md"]);
}

fn sync_stops_until_the_copy_name_can_be_checked(b: &mut Computer, faults: &Faults, refused: &'static str) {
    let (files, head) = (b.files(), git(b.history.dir(), &["rev-parse", "refs/remotes/origin/main"]));
    let texts: Vec<String> = files.iter().map(|f| b.text(f)).collect();
    *faults.refused_checks.lock().expect("faults") = Some(refused);
    let failed = b.sync(T0 + 2000);
    *faults.refused_checks.lock().expect("faults") = None;
    assert!(matches!(&failed, SyncResult::Failed(e) if e.contains("locked")), "{failed:?}");
    assert_eq!(b.files(), files, "no note was added or removed");
    assert_eq!(b.files().iter().map(|f| b.text(f)).collect::<Vec<_>>(), texts, "no text changed");
    let theirs = git(b.history.dir(), &["rev-parse", "refs/remotes/origin/main"]);
    assert_ne!(theirs, head, "the other computer's version was fetched");
    assert!(git_fails(b.history.dir(), &["merge-base", "--is-ancestor", &theirs, "HEAD"]), "it does not count as merged");
}

#[test]
fn a_conflict_copy_whose_name_cannot_be_checked_fails_the_sync_and_the_next_one_keeps_both_texts() {
    for (refused, taken) in [("(conflict ", 0), (" 4).md", 3)] {
        let remote = bare();
        let mut a = Computer::new(remote.path());
        let faults = Arc::new(Faults::default());
        let mut b = Computer::with_disk(remote.path(), Some(Arc::new(FaultyDisk(Arc::clone(&faults)))), Vec::new());
        a.put("Note.md", "start\n");
        a.sync(T0);
        b.sync(T0);
        for n in 1..=taken {
            b.put(&copy_name("Note.md", T0 + 2000, n), "an older copy\n");
        }
        a.put("Note.md", "A's words\n");
        b.put("Note.md", "B's words\n");
        a.sync(T0 + 1000);
        sync_stops_until_the_copy_name_can_be_checked(&mut b, &faults, refused);
        assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
        assert_eq!(b.text("Note.md"), "B's words\n");
        assert_eq!(b.text(&copy_name("Note.md", T0 + 2000, taken + 1)), "A's words\n");
    }
}

#[test]
fn a_copy_of_a_note_respelled_two_ways_whose_name_cannot_be_checked_fails_the_sync_and_the_next_one_keeps_both_texts() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let faults = Arc::new(Faults::default());
    let mut b = Computer::with_disk(remote.path(), Some(Arc::new(FaultyDisk(Arc::clone(&faults)))), Vec::new());
    a.put("note.md", &six_lines("note"));
    a.sync(T0);
    b.sync(T0);
    fs::rename(a.at("note.md"), a.at("Note.md")).expect("rename");
    fs::rename(b.at("note.md"), b.at("NOTE.md")).expect("rename");
    a.put("Note.md", &(six_lines("note") + "A's words\n"));
    b.put("NOTE.md", &(six_lines("note") + "B's words\n"));
    a.sync(T0 + 1000);
    sync_stops_until_the_copy_name_can_be_checked(&mut b, &faults, "(conflict ");
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    let lines = lines_on(&b);
    assert!(lines.contains_key("A's words") && lines.contains_key("B's words"), "{:?}", b.files());
}

#[test]
fn a_pulled_note_that_needs_a_copy_beside_a_private_one_fails_the_sync_when_the_name_cannot_be_checked() {
    for (refused, taken) in [("(conflict ", 0), (" 4).md", 3)] {
        let remote = bare();
        let mut a = Computer::new(remote.path());
        let faults = Arc::new(Faults::default());
        let mut b = Computer::with_disk(remote.path(), Some(Arc::new(FaultyDisk(Arc::clone(&faults)))), vec!["Diary.md".to_owned()]);
        a.put("Open.md", "public\n");
        a.sync(T0);
        b.sync(T0);
        b.put("Diary.md", "private words\n");
        for n in 1..=taken {
            b.put(&copy_name("Diary.md", T0 + 2000, n), "an older copy\n");
        }
        a.put("Diary.md", "A's words\n");
        a.sync(T0 + 1000);
        sync_stops_until_the_copy_name_can_be_checked(&mut b, &faults, refused);
        assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
        assert_eq!(b.text("Diary.md"), "private words\n");
        assert_eq!(b.text(&copy_name("Diary.md", T0 + 2000, taken + 1)), "A's words\n");
    }
}

const TYPED: &str = "typed while the sync ran\n";

fn meddled_computer(remote: &Path, kept: Vec<String>) -> (Computer, Arc<Faults>) {
    let faults = Arc::new(Faults::default());
    (Computer::with_disk(remote, Some(Arc::new(FaultyDisk(Arc::clone(&faults)))), kept), faults)
}

fn write_before(faults: &Faults, step: Step, part: &'static str, file: PathBuf, text: &'static str) {
    faults.once_before.lock().expect("faults").push((step, part, Box::new(move || write(&file, text))));
}

fn shared_note_edited_on_both(remote: &Path) -> (Computer, Computer, Arc<Faults>) {
    let mut a = Computer::new(remote);
    let (mut b, faults) = meddled_computer(remote, Vec::new());
    a.put("Note.md", "start\n");
    a.sync(T0);
    b.sync(T0);
    a.put("Note.md", "A's words\n");
    a.sync(T0 + 1000);
    write_before(&faults, Step::Stamp, "Note.md", b.at("Note.md"), TYPED);
    (a, b, faults)
}

fn sync_fails_without_its_copy(b: &mut Computer, written: &[&str]) {
    let reports = b.pulled.lock().expect("pulled").len();
    let failed = b.sync(T0 + 2000);
    assert!(matches!(&failed, SyncResult::Failed(e) if e == "could not write a conflict copy"), "{failed:?}");
    let changed: Vec<String> = written.iter().map(|f| (*f).to_owned()).collect();
    let expected = if changed.is_empty() { Vec::new() } else { vec![Pulled { changed, copies: Vec::new(), merged: false }] };
    assert_eq!(b.pulled.lock().expect("pulled")[reports..], expected, "only what was written is reported");
    assert!(b.files().iter().all(|f| !f.contains(".tmp")), "{:?}", b.files());
    let theirs = git(b.history.dir(), &["rev-parse", "refs/remotes/origin/main"]);
    assert!(git_fails(b.history.dir(), &["merge-base", "--is-ancestor", &theirs, "HEAD"]), "their version does not count as merged");
}

#[test]
fn a_note_typed_in_during_a_sync_keeps_its_text_and_the_other_computers_text_is_listed_as_one_copy() {
    let remote = bare();
    let (_, mut b, _) = shared_note_edited_on_both(remote.path());
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    let copy = copy_name("Note.md", T0 + 2000, 1);
    assert_eq!(b.pulled.lock().expect("pulled").last(), Some(&Pulled { changed: Vec::new(), copies: vec![copy.clone()], merged: false }));
    assert_eq!((b.text("Note.md"), b.text(&copy)), (TYPED.to_owned(), "A's words\n".to_owned()));
}

#[test]
fn a_conflict_copy_whose_name_is_taken_while_it_is_written_fails_the_sync_and_the_next_one_keeps_every_text() {
    let remote = bare();
    let (mut a, mut b, faults) = shared_note_edited_on_both(remote.path());
    let (taken, copy) = (copy_name("Note.md", T0 + 2000, 1), copy_name("Note.md", T0 + 2000, 2));
    write_before(&faults, Step::WriteInPlace, "(conflict ", b.at(&taken), "another program's file\n");
    sync_fails_without_its_copy(&mut b, &[]);
    assert_eq!((b.text("Note.md"), b.text(&taken)), (TYPED.to_owned(), "another program's file\n".to_owned()));
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    assert_eq!(a.sync(T0 + 3000), SyncResult::Done);
    for c in [&a, &b] {
        assert_eq!(c.files().len(), 3, "{:?}", c.files());
        assert_eq!(c.text("Note.md"), TYPED);
        assert_eq!(c.text(&taken), "another program's file\n");
        assert_eq!(c.text(&copy), "A's words\n");
    }
}

#[test]
fn a_conflict_copy_whose_name_cannot_be_checked_again_before_it_lands_fails_the_sync_and_the_next_one_keeps_both_texts() {
    let remote = bare();
    let (mut a, mut b, faults) = shared_note_edited_on_both(remote.path());
    let copy = copy_name("Note.md", T0 + 2000, 1);
    let failing = Arc::clone(&faults);
    let checks_fail = Box::new(move || *failing.refused_checks.lock().expect("faults") = Some("(conflict "));
    faults.once_before.lock().expect("faults").push((Step::WriteInPlace, "(conflict ", checks_fail));
    sync_fails_without_its_copy(&mut b, &[]);
    assert_eq!(b.files(), ["Note.md"]);
    *faults.refused_checks.lock().expect("faults") = None;
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    assert_eq!(a.sync(T0 + 3000), SyncResult::Done);
    for c in [&a, &b] {
        assert_eq!(c.files().len(), 2, "{:?}", c.files());
        assert_eq!((c.text("Note.md"), c.text(&copy)), (TYPED.to_owned(), "A's words\n".to_owned()));
    }
}

#[test]
fn a_note_that_landed_before_a_conflict_copy_failed_is_reported_and_is_not_copied_by_the_next_sync() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let (mut b, faults) = meddled_computer(remote.path(), Vec::new());
    a.put("Alpha.md", "first\n");
    a.put("Note.md", "start\n");
    a.sync(T0);
    b.sync(T0);
    a.put("Alpha.md", "first, edited on A\n");
    a.put("Note.md", "A's words\n");
    a.sync(T0 + 1000);
    write_before(&faults, Step::Stamp, "Note.md", b.at("Note.md"), TYPED);
    let (taken, copy) = (copy_name("Note.md", T0 + 2000, 1), copy_name("Note.md", T0 + 2000, 2));
    write_before(&faults, Step::WriteInPlace, "(conflict ", b.at(&taken), "another program's file\n");
    sync_fails_without_its_copy(&mut b, &["Alpha.md"]);
    assert_eq!(b.text("Alpha.md"), "first, edited on A\n");
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    assert_eq!(b.files().len(), 4, "{:?}", b.files());
    assert_eq!(b.text("Alpha.md"), "first, edited on A\n");
    assert_eq!((b.text("Note.md"), b.text(&copy)), (TYPED.to_owned(), "A's words\n".to_owned()));
}

#[test]
fn a_private_note_is_never_changed_when_the_copy_beside_it_cannot_be_written() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let (mut b, faults) = meddled_computer(remote.path(), vec!["Diary.md".to_owned()]);
    a.put("Open.md", "public\n");
    a.sync(T0);
    b.sync(T0);
    b.put("Diary.md", "private words\n");
    a.put("Diary.md", "A's words\n");
    a.sync(T0 + 1000);
    let (taken, copy) = (copy_name("Diary.md", T0 + 2000, 1), copy_name("Diary.md", T0 + 2000, 2));
    write_before(&faults, Step::WriteInPlace, "(conflict ", b.at(&taken), "another program's file\n");
    sync_fails_without_its_copy(&mut b, &[]);
    assert_eq!((b.text("Diary.md"), b.text(&taken)), ("private words\n".to_owned(), "another program's file\n".to_owned()));
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    assert_eq!((b.text("Diary.md"), b.text(&copy)), ("private words\n".to_owned(), "A's words\n".to_owned()));
}

#[test]
fn two_notes_that_arrive_under_one_name_on_a_disk_that_ignores_capitals_both_survive_a_copy_that_cannot_be_written() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    a.put("Old.md", "gone\n");
    a.sync(T0);
    commit_elsewhere(remote.path(), &[("NOTE.md", "loud words\n"), ("Note.md", "quiet words\n")]);
    let (mut b, faults) = meddled_computer(remote.path(), Vec::new());
    faults.ignores_capitals.store(true, Ordering::SeqCst);
    let taken = copy_name("Note.md", T0 + 2000, 1);
    write_before(&faults, Step::WriteInPlace, "(conflict ", b.at(&taken), "another program's file\n");
    sync_fails_without_its_copy(&mut b, &["NOTE.md"]);
    assert_eq!((b.text("NOTE.md"), b.text(&taken)), ("loud words\n".to_owned(), "another program's file\n".to_owned()));
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    let texts: Vec<String> = b.files().iter().map(|f| b.text(f)).collect();
    for text in ["loud words\n", "quiet words\n", "another program's file\n"] {
        assert!(texts.iter().any(|t| t == text), "{text:?} is kept: {:?}", b.files());
    }
}

#[test]
fn a_note_kept_out_of_history_never_reaches_the_remote() {
    let remote = bare();
    let mut a = Computer::with_disk(remote.path(), None, vec!["Diary.md".to_owned()]);
    a.put("Diary.md", "private words\n");
    a.put("Open.md", "public\n");
    assert_eq!(a.sync(T0), SyncResult::Done);
    a.put("Diary.md", "more private words\n");
    a.put("Open.md", "public, edited\n");
    assert_eq!(a.sync(T0 + 1000), SyncResult::Done);
    let commits = git(remote.path(), &["rev-list", "--all"]);
    for commit in commits.lines() {
        let names = git(remote.path(), &["ls-tree", "-r", "--name-only", commit]);
        assert!(!names.contains("Diary"), "{names}");
    }
    let mut b = Computer::new(remote.path());
    b.sync(T0 + 2000);
    assert_eq!(b.files(), ["Open.md"]);
}

#[test]
fn a_pulled_note_whose_write_fails_halfway_is_never_left_cut_short() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let long = "a line that makes the note long enough to cut in half\n".repeat(200);
    a.put("Long.md", &long);
    a.put("Other.md", "other\n");
    a.sync(T0);
    let faults = Arc::new(Faults::default());
    let mut b = Computer::with_disk(remote.path(), Some(Arc::new(FaultyDisk(Arc::clone(&faults)))), Vec::new());
    faults.partial_file_writes.store(true, Ordering::SeqCst);
    let failed = b.sync(T0 + 1000);
    assert!(matches!(&failed, SyncResult::Failed(e) if e.contains("locked")), "{failed:?}");
    assert!(b.history.status().last_error.as_deref().is_some_and(|e| e.starts_with("sync failed: ")));
    for file in b.files() {
        assert!(!file.contains(".tmp"), "no temporary file is left: {file}");
        let text = b.text(&file);
        assert!(text == long || text == "other\n", "{file} is whole");
    }
    assert!(git_fails(b.history.dir(), &["rev-parse", "--verify", "-q", "HEAD"]), "the repository did not move");
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    assert_eq!(b.text("Long.md"), long);
    assert_eq!(b.text("Other.md"), "other\n");
}

fn refusing_server() -> (u16, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut seen = Vec::new();
            let mut buf = [0_u8; 4096];
            while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => seen.extend_from_slice(&buf[..n]),
                }
            }
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"GitHub\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    (port, handle)
}

fn closed_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.local_addr().expect("addr").port()
}

type RemoteEnv = Box<dyn Fn(&str) -> Vec<(String, String)> + Send>;

fn point_github_at(port: u16) -> RemoteEnv {
    Box::new(move |_| {
        [
            ("GIT_CONFIG_COUNT", "2".to_owned()),
            ("GIT_CONFIG_KEY_0", format!("url.http://127.0.0.1:{port}/.insteadOf")),
            ("GIT_CONFIG_VALUE_0", "https://github.com/".to_owned()),
            ("GIT_CONFIG_KEY_1", "credential.helper".to_owned()),
            ("GIT_CONFIG_VALUE_1", String::new()),
            ("GIT_TERMINAL_PROMPT", "0".to_owned()),
            ("GCM_INTERACTIVE", "never".to_owned()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
    })
}

#[test]
fn pushes_to_a_remote_after_committing_and_reports_push_failures() {
    let dir = tmp();
    let remote = bare();
    write(&dir.path().join("notes.json"), r#"{"v":1}"#);
    let mut h = History::new(dir.path(), HistoryOptions { timing: uniform_timing(10), ..HistoryOptions::default() });
    h.configure(true, &remote.path().to_string_lossy());
    assert_eq!(git(h.dir(), &["remote", "get-url", "origin"]), remote.path().to_string_lossy());
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert!(h.status().last_push_at.is_some(), "pushed after commit");
    assert_eq!(git(remote.path(), &["rev-list", "--count", "main"]), "1");

    h.configure(true, &remote.path().join("does-not-exist").to_string_lossy());
    write(&dir.path().join("notes.json"), r#"{"v":2}"#);
    h.commit(T0, None);
    assert!(h.status().last_error.as_deref().is_some_and(|e| e.contains("push failed")), "{:?}", h.status().last_error);

    h.configure(true, "");
    assert!(git_fails(h.dir(), &["remote", "get-url", "origin"]), "remote removed when cleared");
}

#[test]
fn a_push_or_sync_that_github_refuses_for_the_sign_in_asks_for_the_sign_in_to_be_checked_once_per_attempt() {
    let (port, _server) = refusing_server();
    let dir = tmp();
    let tree = tmp();
    write(&tree.path().join("Groceries.md"), "Lemons\n");
    let checked = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&checked);
    let tree_path = tree.path().to_path_buf();
    let remote = "https://github.com/me/notes.git";
    let hooks = Hooks {
        work_tree: Box::new(move || Some(tree_path.clone())),
        remote_env: point_github_at(port),
        on_auth_failed: Box::new(move |url| {
            record.lock().expect("checked").push(url.to_owned());
            Ok(true)
        }),
        ..Hooks::default()
    };
    let mut h = History::new(dir.path(), HistoryOptions { timing: uniform_timing(10), hooks, ..HistoryOptions::default() });
    h.configure(true, remote);
    h.commit_with(T0, None, false);
    let error = h.status().last_error.unwrap_or_default();
    assert!(error.starts_with("push failed: ") && error.contains("could not read Username"), "{error}");
    assert_eq!(*checked.lock().expect("checked"), [remote]);
    assert!(!h.sync(T0).ok());
    assert!(h.status().last_error.unwrap_or_default().starts_with("sync failed: "));
    assert_eq!(*checked.lock().expect("checked"), [remote, remote]);
}

#[test]
fn a_push_that_fails_for_any_other_reason_does_not_check_the_sign_in_and_a_failing_check_never_breaks_the_sync() {
    let port = closed_port();
    let checks = Arc::new(Mutex::new(0));
    let failing_check = |checks: &Arc<Mutex<u32>>| {
        let checks = Arc::clone(checks);
        Box::new(move |_: &str| {
            *checks.lock().expect("checks") += 1;
            Err("the check itself failed".to_owned())
        }) as Box<dyn FnMut(&str) -> Result<bool, String> + Send>
    };
    let dir = tmp();
    write(&dir.path().join("notes.json"), r#"{"v":1}"#);
    let hooks = Hooks { remote_env: point_github_at(port), on_auth_failed: failing_check(&checks), ..Hooks::default() };
    let mut h = History::new(dir.path(), HistoryOptions { timing: uniform_timing(10), hooks, ..HistoryOptions::default() });
    h.configure(true, "https://github.com/me/notes.git");
    h.commit_with(T0, None, false);
    assert!(h.status().last_error.unwrap_or_default().starts_with("push failed: "));
    assert_eq!(*checks.lock().expect("checks"), 0, "an unreachable remote is not a refused sign-in");

    let (port, _server) = refusing_server();
    let other = tmp();
    write(&other.path().join("notes.json"), r#"{"v":2}"#);
    let hooks = Hooks { remote_env: point_github_at(port), on_auth_failed: failing_check(&checks), ..Hooks::default() };
    let mut refusing = History::new(other.path(), HistoryOptions { timing: uniform_timing(10), hooks, ..HistoryOptions::default() });
    refusing.configure(true, "https://github.com/me/notes.git");
    assert_eq!(refusing.commit_with(T0, None, false), CommitResult::Committed, "the version is still saved on this PC");
    assert_eq!(*checks.lock().expect("checks"), 1);
    let error = refusing.status().last_error.unwrap_or_default();
    assert!(error.starts_with("push failed: ") && error.contains("could not read Username"), "{error}");
}

#[test]
fn a_remote_that_looks_like_an_option_is_refused() {
    let dir = tmp();
    let mut h = History::new(dir.path(), HistoryOptions { timing: uniform_timing(10), ..HistoryOptions::default() });
    let status = h.configure(true, "--upload-pack=touch /tmp/x");
    assert_eq!(status.remote, "");
    assert_eq!(status.last_error.as_deref(), Some("That does not look like a repository URL."));
    assert!(git_fails(h.dir(), &["remote", "get-url", "origin"]));
}

#[test]
fn conflict_names_count_up_inside_the_brackets_and_keep_the_folder_and_extension() {
    let none = &mut |_: &str| Ok(false);
    assert_eq!(conflict_name("Note.md", "2026-12-22 09-05", none).expect("a free name"), "Note (conflict 2026-12-22 09-05).md");
    assert_eq!(conflict_name("a/b/Note.md", "S", none).expect("a free name"), "a/b/Note (conflict S).md");
    assert_eq!(conflict_name(".hidden", "S", none).expect("a free name"), ".hidden (conflict S)");
    assert_eq!(conflict_name("archive.tar.gz", "S", none).expect("a free name"), "archive.tar (conflict S).gz");
    assert_eq!(conflict_name("dir.d/README", "S", none).expect("a free name"), "dir.d/README (conflict S)");
    let mut taken = |c: &str| Ok(c == "Note (conflict S).md" || c == "Note (conflict S 2).md");
    assert_eq!(conflict_name("Note.md", "S", &mut taken).expect("a free name"), "Note (conflict S 3).md");
}

#[test]
fn a_conflict_name_that_cannot_be_checked_is_an_error_at_the_first_or_a_later_name() {
    for fails_at in [1, 4] {
        let mut asked = 0;
        let failed = conflict_name("Note.md", "S", &mut |_| {
            asked += 1;
            if asked == fails_at { Err(std::io::Error::other("the folder is gone")) } else { Ok(true) }
        });
        assert_eq!(failed.expect_err("no name").to_string(), "the folder is gone");
        assert_eq!(asked, fails_at, "it stops at the check that failed");
    }
}

#[test]
fn stamp_of_is_local_minutes_with_dashes() {
    let stamp = stamp_of(T0);
    assert!(regex_like_stamp(&stamp), "{stamp}");
    assert_eq!(stamp_of(T0 + 59_000 - (T0 % 60_000)), stamp_of(T0 - (T0 % 60_000)));
    let zone = jiff::tz::TimeZone::system();
    let local = jiff::Timestamp::from_millisecond(T0).expect("a time").to_zoned_datetime(zone);
    assert_eq!(stamp, format!("{:04}-{:02}-{:02} {:02}-{:02}", local.year(), local.month(), local.day(), local.hour(), local.minute()));
}

fn regex_like_stamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 16
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 | 13 => *c == b'-',
            10 => *c == b' ',
            _ => c.is_ascii_digit(),
        })
}

#[test]
fn merge_tree_and_diff_tree_output_parse_like_notes_app() {
    let out = ["abc123", "100644 1111 2\tNote.md", "100644 2222 3\tNote.md", "", "Auto-merging Note.md", ""].join("\0");
    let (tree, entries) = parse_merge_tree(&out);
    assert_eq!(tree, "abc123");
    assert_eq!(
        entries,
        [
            StageEntry { mode: "100644".to_owned(), oid: "1111".to_owned(), stage: 2, path: "Note.md".to_owned() },
            StageEntry { mode: "100644".to_owned(), oid: "2222".to_owned(), stage: 3, path: "Note.md".to_owned() },
        ]
    );
    let diff = ":100644 100644 aaaa bbbb M\0a.md\0:000000 100644 0000 cccc A\0b c.md\0:100644 000000 dddd 0000 D\0gone.md\0";
    assert_eq!(
        parse_diff_tree(diff),
        [
            TreeChange { path: "a.md".to_owned(), old_oid: Some("aaaa".to_owned()), new_oid: Some("bbbb".to_owned()), mode: "100644".to_owned() },
            TreeChange { path: "b c.md".to_owned(), old_oid: None, new_oid: Some("cccc".to_owned()), mode: "100644".to_owned() },
            TreeChange { path: "gone.md".to_owned(), old_oid: Some("dddd".to_owned()), new_oid: None, mode: "100644".to_owned() },
        ]
    );
}

proptest! {
    #[test]
    fn a_conflict_name_is_never_taken_and_keeps_the_extension(
        dir in prop::sample::select(vec!["", "a/", "a b/c/"]),
        stem in "[A-Za-z ]{1,8}",
        ext in prop::sample::select(vec!["", ".md", ".txt", ".tar.gz"]),
        taken_count in 0usize..6,
    ) {
        let rel = format!("{dir}{stem}{ext}");
        let stamp = "2026-12-22 09-05";
        let taken: Vec<String> = (1..=taken_count).map(|n| {
            let first = conflict_name(&rel, stamp, &mut |_| Ok(false)).expect("a free name");
            if n == 1 { first } else { first.replacen(&format!("{stamp})"), &format!("{stamp} {n})"), 1) }
        }).collect();
        let name = conflict_name(&rel, stamp, &mut |c| Ok(taken.iter().any(|t| t == c))).expect("a free name");
        prop_assert!(!taken.contains(&name));
        let last_ext = ext.rfind('.').map_or("", |i| &ext[i..]);
        let ending = format!("){last_ext}");
        prop_assert!(name.ends_with(&ending));
        prop_assert!(name.starts_with(dir));
    }
}

#[test]
fn recording_a_version_saves_it_here_and_leaves_the_push_to_the_next_sync() {
    let port = closed_port();
    let dir = tmp();
    write(&dir.path().join("notes.json"), r#"{"v":1}"#);
    let hooks = Hooks { remote_env: point_github_at(port), ..Hooks::default() };
    let mut h = History::new(dir.path(), HistoryOptions { timing: uniform_timing(10), hooks, ..HistoryOptions::default() });
    h.configure(true, "https://github.com/me/notes.git");
    assert_eq!(h.record(T0), CommitResult::Committed);
    assert_eq!(h.status().last_error, None, "nothing was pushed");
    assert_eq!(h.record(T0), CommitResult::NothingToCommit);
    h.configure(false, "https://github.com/me/notes.git");
    assert_eq!(h.record(T0), CommitResult::Disabled);
}

#[test]
fn a_picture_committed_and_pushed_on_one_computer_arrives_in_the_other_notes_folder() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    let bytes: Vec<u8> = (0..=255_u8).cycle().take(5000).collect();
    fs::create_dir_all(a.at("Trip")).expect("mkdir");
    fs::write(a.at("Trip/IMG_0002.JPG"), &bytes).expect("write");
    a.put("Trip/Notes.md", "see the picture\n");
    assert_eq!(a.sync(T0), SyncResult::Done);
    assert_eq!(b.sync(T0 + 1000), SyncResult::Done);
    assert_eq!(fs::read(b.at("Trip/IMG_0002.JPG")).expect("the picture arrived"), bytes, "the bytes arrive unchanged");
    assert_eq!(b.text("Trip/Notes.md"), "see the picture\n");
}

#[test]
fn a_picture_changed_on_both_computers_keeps_both_versions_one_as_the_conflict_copy() {
    let remote = bare();
    let mut a = Computer::new(remote.path());
    let mut b = Computer::new(remote.path());
    fs::write(a.at("ridge.png"), [1_u8; 300]).expect("write");
    assert_eq!(a.sync(T0), SyncResult::Done);
    assert_eq!(b.sync(T0), SyncResult::Done);
    fs::write(a.at("ridge.png"), [2_u8; 400]).expect("write");
    fs::write(b.at("ridge.png"), [3_u8; 500]).expect("write");
    assert_eq!(a.sync(T0 + 1000), SyncResult::Done);
    assert_eq!(b.sync(T0 + 2000), SyncResult::Done);
    assert_eq!(fs::read(b.at("ridge.png")).expect("read"), vec![3_u8; 500], "this computer keeps its own picture");
    assert_eq!(fs::read(b.at(&copy_name("ridge.png", T0 + 2000, 1))).expect("the conflict copy"), vec![2_u8; 400], "the other computer's picture is the copy");
    assert_eq!(b.files().iter().filter(|f| f.ends_with(".png")).count(), 2, "the picture and its conflict copy: {:?}", b.files());
}

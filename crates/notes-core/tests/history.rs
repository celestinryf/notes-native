use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use notes_core::git::Git;
use notes_core::history::{BlobBefore, CommitResult, FileCommit, History, HistoryOptions, Hooks, KeptOut, MAX_PICTURE_BYTES, parse_version, tree_exclude};
use notes_core::version_timing::{DEFAULT_TIMING, VersionTiming, uniform_timing};

const T0: i64 = 1_700_000_000_000;

fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().expect("a temp dir")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn history_with(dir: &Path, timing: VersionTiming, hooks: Hooks) -> History {
    History::new(dir, HistoryOptions { timing, git: Git::find(), hooks, ..HistoryOptions::default() })
}

fn history(dir: &Path) -> History {
    history_with(dir, uniform_timing(10), Hooks::default())
}

fn write(path: &Path, text: &str) {
    fs::write(path, text).expect("write a file");
}

fn tree_hooks(tree: &Path) -> Hooks {
    let tree = tree.to_path_buf();
    Hooks { work_tree: Box::new(move || Some(tree.clone())), ..Hooks::default() }
}

fn texts_of(h: &History, commits: &[FileCommit]) -> (bool, Vec<Option<String>>) {
    let mut out = vec![None; commits.len()];
    let ok = h.each_file_at(commits, &mut |i, text| out[i] = text);
    (ok, out)
}

fn notes_at(h: &History, hashes: &[String]) -> (bool, Vec<Option<String>>) {
    let mut out = vec![None; hashes.len()];
    let ok = h.each_notes_at(hashes, &mut |i, text| out[i] = text);
    (ok, out)
}

fn tracked(h: &History) -> Vec<String> {
    let mut files: Vec<String> =
        git(h.dir(), &["-c", "core.quotePath=false", "ls-tree", "-r", "--name-only", "HEAD"]).split('\n').filter(|l| !l.is_empty()).map(str::to_owned).collect();
    files.sort();
    files
}

fn some(text: &str) -> Option<String> {
    Some(text.to_owned())
}

#[test]
fn commits_snapshots_of_notes_json_into_history_skips_empty_commits_and_keeps_the_data_folder_repo_free() {
    let dir = tmp();
    write(&dir.path().join("notes.json"), r#"{"v":1}"#);
    write(&dir.path().join("runtime.json"), "{}");
    let mut h = history(dir.path());
    let status = h.configure(true, "");
    assert!(status.initialized);
    assert_eq!(status.repo_dir, dir.path().join("history"));
    assert!(!dir.path().join(".git").exists());

    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(h.status().commits, 1);
    assert_eq!(h.commit(T0, None), CommitResult::NothingToCommit);
    assert_eq!(git(h.dir(), &["ls-files"]), "notes.json", "only the snapshot is tracked");

    write(&dir.path().join("notes.json"), r#"{"v":2}"#);
    h.note_changed(T0);
    assert!(h.status().pending);
    assert_eq!(h.flush(T0), Some(CommitResult::Committed));
    assert_eq!(h.status().commits, 2);
    assert!(!h.status().pending);
    assert!(h.status().last_commit_at.is_some());

    let entries = h.history(Some(10), None);
    assert_eq!(entries.len(), 2);
    assert!(entries[0].subject.starts_with("notes 2023-"), "{}", entries[0].subject);
    assert_eq!(notes_at(&h, &[entries[1].hash.clone(), entries[0].hash.clone()]), (true, vec![some(r#"{"v":1}"#), some(r#"{"v":2}"#)]));
    assert_eq!(notes_at(&h, &[entries[0].hash.clone(), "f".repeat(40)]), (true, vec![some(r#"{"v":2}"#), None]));
    assert_eq!(notes_at(&h, &[]), (true, vec![]));
}

#[test]
fn does_nothing_while_disabled() {
    let dir = tmp();
    write(&dir.path().join("notes.json"), "{}");
    let mut h = history(dir.path());
    h.configure(false, "");
    h.note_changed(T0);
    assert_eq!(h.flush(T0), None);
    assert_eq!(h.commit(T0, None), CommitResult::Disabled);
    assert!(!dir.path().join("history").join(".git").exists());
}

fn set_read_only(path: &Path, read_only: bool) {
    let mut perms = fs::metadata(path).expect("metadata").permissions();
    perms.set_readonly(read_only);
    fs::set_permissions(path, perms).expect("set permissions");
}

#[test]
fn a_read_only_notes_file_does_not_poison_later_snapshots() {
    let dir = tmp();
    let file = dir.path().join("notes.json");
    write(&file, r#"{"v":1}"#);
    set_read_only(&file, true);
    let mut h = history(dir.path());
    h.configure(true, "");
    assert_eq!(h.commit(T0, None), CommitResult::Committed, "snapshot of a read-only source commits");
    set_read_only(&file, false);
    write(&file, r#"{"v":2}"#);
    assert_eq!(h.commit(T0, None), CommitResult::Committed, "second snapshot overwrites the first");
    assert_eq!(h.status().commits, 2);
    assert_eq!(h.status().last_error, None);
}

#[test]
fn a_read_only_snapshot_left_behind_is_replaced_by_the_next_one() {
    let dir = tmp();
    let file = dir.path().join("notes.json");
    write(&file, r#"{"v":1}"#);
    let mut h = history(dir.path());
    h.configure(true, "");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    set_read_only(&h.dir().join("notes.json"), true);
    write(&file, r#"{"v":2}"#);
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(git(h.dir(), &["show", "HEAD:notes.json"]), r#"{"v":2}"#);
}

#[test]
fn a_missing_notes_file_is_not_an_error() {
    let dir = tmp();
    let mut h = history(dir.path());
    h.configure(true, "");
    assert_eq!(h.commit(T0, None), CommitResult::NothingToCommit);
}

#[test]
fn with_a_notes_folder_history_commits_its_files_instead_of_a_copy_of_notes_json_and_follows_renames() {
    let dir = tmp();
    let tree = tmp();
    write(&dir.path().join("notes.json"), r#"{"notes":[{"id":"a","body":"old"}]}"#);
    let home: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
    let compacts = Arc::new(Mutex::new(true));
    let (home_read, compacts_read) = (Arc::clone(&home), Arc::clone(&compacts));
    let hooks = Hooks {
        work_tree: Box::new(move || home_read.lock().expect("home").clone()),
        before_snapshot: Box::new(move || if *compacts_read.lock().expect("flag") { Ok(()) } else { Err("a tree commit never compacts the library".to_owned()) }),
        ..Hooks::default()
    };
    let mut h = history_with(dir.path(), uniform_timing(10), hooks);
    h.configure(true, "");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    *compacts.lock().expect("flag") = false;
    *home.lock().expect("home") = Some(tree.path().to_path_buf());
    fs::create_dir(tree.path().join("Folder")).expect("mkdir");
    fs::create_dir(tree.path().join(".trash")).expect("mkdir");
    let lines: String = (0..8).map(|i| format!("line {i} of a note long enough for git to see the rename\n")).collect();
    write(&tree.path().join("Folder").join("Note.md"), &format!("first\n{lines}"));
    write(&tree.path().join(".trash").join("Gone.md"), "binned\n");
    write(&tree.path().join("Write.md.tmp"), "half written");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(git(h.dir(), &["ls-tree", "-r", "--name-only", "HEAD"]), "Folder/Note.md", "notes.json is gone from the tree; trash and temp files stay out");
    assert!(!h.dir().join("notes.json").exists(), "the old snapshot copy is removed");
    fs::rename(tree.path().join("Folder").join("Note.md"), tree.path().join("Renamed.md")).expect("rename");
    write(&tree.path().join("Renamed.md"), &format!("renamed\n{lines}"));
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    let commits = h.file_history("Renamed.md", Some(10));
    assert_eq!(commits.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["Renamed.md", "Folder/Note.md"]);
    assert_eq!(texts_of(&h, &commits), (true, vec![Some(format!("renamed\n{lines}")), Some(format!("first\n{lines}"))]));
    assert_eq!(h.history(Some(10), Some("notes.json")).len(), 2, "the snapshot commits stay readable");
    assert_eq!(h.commit(T0, None), CommitResult::NothingToCommit);
}

fn age(path: &Path, seconds: u64) {
    let file = fs::File::options().write(true).open(path).expect("open");
    file.set_modified(SystemTime::now() - Duration::from_secs(seconds)).expect("set mtime");
}

#[test]
fn history_of_the_notes_folder_survives_a_nested_repository_a_stale_lock_and_a_case_only_rename_and_leaves_other_files_out() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    for nested in ["proj", "sub/p 2", "p[3]"] {
        let at = tree.path().join(nested);
        fs::create_dir_all(&at).expect("mkdir");
        git(&at, &["init", "-q"]);
        write(&at.join("inside.md"), "their repo\n");
    }
    write(&tree.path().join("case.md"), "case one\n");
    fs::write(tree.path().join("data.bin"), [0_u8; 64]).expect("write");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(git(h.dir(), &["ls-tree", "-r", "--name-only", "HEAD"]), "case.md", "a file that is neither a note nor a picture, and the nested repository, stay out");
    let lock = h.git_dir().join("index.lock");
    write(&lock, "");
    age(&lock, 60);
    fs::rename(tree.path().join("case.md"), tree.path().join("Case.md")).expect("rename");
    write(&tree.path().join("Case.md"), "case one\ncase two\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed, "a stale index.lock does not block the commit");
    assert_eq!(h.file_history("Case.md", Some(10)).len(), 2, "a case-only rename keeps the history");
}

#[test]
fn a_case_only_rename_of_a_note_or_a_folder_is_committed_under_the_new_name() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    fs::create_dir(tree.path().join("folder")).expect("mkdir");
    write(&tree.path().join("note.md"), "note\n");
    write(&tree.path().join("folder").join("inside.md"), "inside\n");
    write(&tree.path().join("same.md"), "same\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    fs::rename(tree.path().join("note.md"), tree.path().join("Note.md")).expect("rename");
    fs::rename(tree.path().join("folder"), tree.path().join("Folder")).expect("rename");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["Folder/inside.md", "Note.md", "same.md"]);
    assert_eq!(h.commit(T0, None), CommitResult::NothingToCommit);
}

#[test]
fn a_case_only_rename_is_committed_when_an_edit_or_a_new_note_was_staged_under_the_old_name() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    write(&tree.path().join("note.md"), "one\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    write(&tree.path().join("note.md"), "one\ntwo\n");
    write(&tree.path().join("new.md"), "new\n");
    let (git_dir, work_tree) = (h.git_dir().to_string_lossy().into_owned(), tree.path().to_string_lossy().into_owned());
    git(tree.path(), &["--git-dir", &git_dir, "--work-tree", &work_tree, "add", "note.md", "new.md"]);
    fs::rename(tree.path().join("note.md"), tree.path().join("Note.md")).expect("rename");
    fs::rename(tree.path().join("new.md"), tree.path().join("New.md")).expect("rename");
    write(&tree.path().join("Note.md"), "one\ntwo\nthree\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["New.md", "Note.md"]);
    assert_eq!(git(h.dir(), &["show", "HEAD:Note.md"]), "one\ntwo\nthree");
}

#[test]
fn a_folder_rename_carries_notes_with_capital_extensions() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    fs::create_dir(tree.path().join("folder")).expect("mkdir");
    write(&tree.path().join("folder").join("a.md"), "a\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    write(&tree.path().join("folder").join("README.MD"), "read me\n");
    let (git_dir, work_tree) = (h.git_dir().to_string_lossy().into_owned(), tree.path().to_string_lossy().into_owned());
    git(tree.path(), &["--git-dir", &git_dir, "--work-tree", &work_tree, "add", "folder/README.MD"]);
    git(h.dir(), &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "track it"]);
    fs::rename(tree.path().join("folder"), tree.path().join("Folder")).expect("rename");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    let names = tracked(&h);
    assert!(names.contains(&"Folder/a.md".to_owned()), "{names:?}");
    assert!(names.iter().all(|n| n.starts_with("Folder/")), "{names:?}");
    if cfg!(any(windows, target_os = "macos")) {
        assert_eq!(names, ["Folder/README.MD", "Folder/a.md"]);
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn a_tracked_note_that_is_now_ignored_stays_in_history_through_a_case_only_rename() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    write(&tree.path().join("note.md"), "one\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    write(&tree.path().join(".gitignore"), "note.md\nNote.md\n");
    fs::rename(tree.path().join("note.md"), tree.path().join("Note.md")).expect("rename");
    write(&tree.path().join("Note.md"), "two\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["Note.md"]);
    assert_eq!(git(h.dir(), &["show", "HEAD:Note.md"]), "two");
}

#[test]
fn a_case_only_rename_outside_ascii_leaves_one_name() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    write(&tree.path().join("école.md"), "school\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    fs::rename(tree.path().join("école.md"), tree.path().join("École.md")).expect("rename");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["École.md"]);
}

#[test]
fn a_note_that_replaces_a_folder_of_the_same_name_is_committed() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    fs::create_dir(tree.path().join("Plan.md")).expect("mkdir");
    write(&tree.path().join("Plan.md").join("a.md"), "inside\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    fs::remove_dir_all(tree.path().join("Plan.md")).expect("remove the folder");
    write(&tree.path().join("Plan.md"), "a note now\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["Plan.md"]);
}

#[cfg(target_os = "linux")]
#[test]
fn two_notes_whose_names_differ_only_in_case_both_stay_where_the_disk_keeps_both() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    write(&tree.path().join("Note.md"), "upper\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    write(&tree.path().join("note.md"), "lower\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["Note.md", "note.md"]);
}

#[cfg(unix)]
#[test]
fn a_commit_fails_and_the_next_one_works_when_git_cannot_list_the_new_files() {
    let dir = tmp();
    let tree = tmp();
    let flag = dir.path().join("fail");
    let options = HistoryOptions { timing: uniform_timing(10), git: failing_git(dir.path(), &flag, "--others"), hooks: tree_hooks(tree.path()), ..HistoryOptions::default() };
    let mut h = History::new(dir.path(), options);
    h.configure(true, "");
    write(&tree.path().join("note.md"), "note\n");
    write(&flag, "");
    assert_eq!(h.commit(T0, None), CommitResult::Failed("boom".to_owned()));
    assert_eq!(h.status().commits, 0);
    fs::remove_file(&flag).expect("remove the flag");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["note.md"]);
}

#[cfg(unix)]
const A: &str = "a1111111-aaaa-4aaa-8aaa-111111111111";
#[cfg(unix)]
const B: &str = "b2222222-bbbb-4bbb-8bbb-222222222222";
#[cfg(unix)]
const G: &str = "c3333333-cccc-4ccc-8ccc-333333333333";

#[cfg(unix)]
fn at(id: &str, leaf: &str) -> String {
    format!(".linked/{}/{id}/{leaf}", &id[..2])
}

#[cfg(unix)]
fn linked(id: &str, path: &Path) -> notes_core::history::LinkedFile {
    notes_core::history::LinkedFile { id: id.to_owned(), file_path: path.to_path_buf() }
}

#[cfg(unix)]
fn linked_versions(h: &History, id: &str) -> Vec<String> {
    let commits = h.linked_history(id, Some(10));
    texts_of(h, &commits).1.into_iter().map(|t| t.expect("a version's text")).collect()
}

#[cfg(unix)]
fn write_from_another_process(path: &Path, text: &str) {
    let written = Command::new("sh").args(["-c", "printf %s \"$1\" > \"$0\""]).arg(path).arg(text).status().expect("sh runs");
    assert!(written.success());
}

#[cfg(unix)]
fn failing_git(dir: &Path, flag: &Path, failing_arg: &str) -> Git {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("git-that-fails");
    write_from_another_process(
        &script,
        &format!("#!/bin/sh\nfor a in \"$@\"; do if [ \"$a\" = {failing_arg} ] && [ -e '{}' ]; then echo boom >&2; exit 1; fi; done\nexec git \"$@\"\n", flag.display()),
    );
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
    Git::at(script)
}

#[cfg(unix)]
#[test]
fn files_outside_the_notes_folder_keep_their_history_by_id_at_linked_and_a_problem_with_them_never_blocks_the_notes_folder() {
    let dir = tmp();
    let tree = tmp();
    let outside = tmp();
    let tools = tmp();
    let flag = tools.path().join("fail-update-index");
    write(&tree.path().join("Home.md"), "home one\n");
    let agents = outside.path().join("AGENTS.md");
    let memory = outside.path().join("memory.md");
    let big = outside.path().join("big.log");
    write(&agents, "\u{feff}agents one\r\n");
    write(&memory, "memory one\n");
    fs::write(&big, vec![b'a'; 4 * 1024 * 1024 + 1]).expect("write");
    let files = Arc::new(Mutex::new(vec![linked(A, &agents), linked(B, &memory), linked("d4444444", &big), linked("../escape", &agents)]));
    let read = Arc::clone(&files);
    let tree_path = tree.path().to_path_buf();
    let hooks = Hooks { work_tree: Box::new(move || Some(tree_path.clone())), linked_files: Box::new(move || read.lock().expect("files").clone()), ..Hooks::default() };
    let mut h = History::new(dir.path(), HistoryOptions { timing: uniform_timing(10), git: failing_git(tools.path(), &flag, "update-index"), hooks, ..HistoryOptions::default() });
    h.configure(true, "");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), [at(A, "AGENTS.md"), at(B, "memory.md"), "Home.md".to_owned()], "readable files by id and name; over 4 MB and unsafe ids stay out");
    assert_eq!(h.commit(T0, None), CommitResult::NothingToCommit);

    write(&agents, "\u{feff}agents two\r\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed, "an edit made outside Notes is a new version");
    let renamed = outside.path().join("AGENTS renamed.md");
    fs::rename(&agents, &renamed).expect("rename");
    write(&renamed, "agents three\n");
    fs::remove_file(&memory).expect("remove");
    *files.lock().expect("files") = vec![linked(A, &renamed), linked(B, &memory)];
    fs::create_dir(tree.path().join(".linked")).expect("mkdir");
    write(&tree.path().join(".linked").join("own.md"), "a real folder of that name\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), [at(A, "AGENTS renamed.md"), "Home.md".to_owned()], "a missing file leaves the tree; a real .linked folder stays out");
    assert_eq!(linked_versions(&h, A), ["agents three\n", "\u{feff}agents two\r\n", "\u{feff}agents one\r\n"], "history follows the id across a rename, byte for byte");
    assert_eq!(linked_versions(&h, B), ["memory one\n"], "a removed file keeps its versions");

    write(&flag, "");
    write(&tree.path().join("Home.md"), "home two\n");
    write(&renamed, "agents four\n");
    age(&renamed, 60);
    assert_eq!(h.commit(T0, None), CommitResult::Committed, "the notes folder still commits");
    assert_eq!(tracked(&h), [at(A, "AGENTS renamed.md"), "Home.md".to_owned()]);
    assert_eq!(linked_versions(&h, A)[0], "agents three\n", "linked files keep their last good state");
    let error = h.status().last_error.expect("a notice");
    assert!(error.contains("outside the notes folder") && error.contains("boom"), "{error}");
    fs::remove_file(&flag).expect("remove");

    let parked = outside.path().join("parked.md");
    fs::rename(&renamed, &parked).expect("rename");
    std::os::unix::fs::symlink(&renamed, &renamed).expect("a symlink loop");
    write(&tree.path().join("Home.md"), "home busy\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), [at(A, "AGENTS renamed.md"), "Home.md".to_owned()], "a file that cannot be read for now keeps its last version");
    assert_eq!(linked_versions(&h, A)[0], "agents three\n");
    fs::remove_file(&renamed).expect("remove");
    fs::rename(&parked, &renamed).expect("rename");

    let dot_git = outside.path().join(".git");
    write(&dot_git, "gitdir: elsewhere\n");
    *files.lock().expect("files") = vec![linked(G, &dot_git)];
    write(&tree.path().join("Home.md"), "home three\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(h.status().last_error, None, "the error clears once linked files stage again");
    assert_eq!(tracked(&h), [at(G, "file"), "Home.md".to_owned()], "a name git refuses is kept under a plain leaf; unlinked files leave");
    assert_eq!(h.file_history("Home.md", Some(10)).len(), 4, "the notes folder history is untouched");
    let hashed = h.hash_files(&[renamed.clone(), outside.path().join("nope.md"), dot_git.clone()]);
    assert_eq!(hashed[1], None, "a file that cannot be read costs its own slot");
    assert!(hashed[0].as_ref().is_some_and(|h| h.len() == 40) && hashed[2].as_ref().is_some_and(|h| h.len() == 40), "the rest of the batch is still hashed");
}

fn note_doc(v: u32, body: &str) -> String {
    serde_json::json!({ "v": v, "notes": [{ "id": "n1", "body": body }] }).to_string()
}

#[test]
fn typing_with_short_pauses_makes_no_version_and_one_comes_after_the_quiet() {
    let dir = tmp();
    let file = dir.path().join("notes.json");
    write(&file, &note_doc(1, ""));
    let mut h = history_with(dir.path(), VersionTiming { quiet_ms: 2500, max_wait_ms: 60_000 }, Hooks::default());
    h.configure(true, "");
    let sentences = ["Half a sent", "Half a sentence, finished.", "Half a sentence, finished.\n\nA new paragraph.", "Half a sentence, finished.\n\nA new paragraph. And mo"];
    let mut now = T0;
    for (i, sentence) in sentences.iter().enumerate() {
        write(&file, &note_doc(u32::try_from(i).expect("small") + 2, sentence));
        h.note_changed(now);
        now += 150;
        assert_eq!(h.tick(now), None);
        assert_eq!(h.status().commits, 0);
        assert!(h.status().pending);
    }
    let due = h.changes().due().expect("a version is due");
    assert_eq!(due, now - 150 + 2500);
    assert_eq!(h.tick(due - 1), None);
    assert_eq!(h.tick(due), Some(CommitResult::Committed));
    assert_eq!(h.status().commits, 1, "{:?}", h.status().last_error);
    assert!(!h.status().pending);
    let last = h.history(Some(1), None)[0].hash.clone();
    assert!(notes_at(&h, &[last]).1[0].as_deref().is_some_and(|t| t.contains("And mo")));
    assert_eq!(h.tick(due + 400), None);
    assert_eq!(h.status().commits, 1);
    assert_eq!(h.flush(due + 400), None);
}

#[test]
fn continuous_typing_still_gets_a_version_at_the_cap() {
    let dir = tmp();
    let file = dir.path().join("notes.json");
    write(&file, r#"{"v":1}"#);
    let mut h = history_with(dir.path(), VersionTiming { quiet_ms: 5000, max_wait_ms: 600 }, Hooks::default());
    h.configure(true, "");
    let mut now = T0;
    let mut started = None;
    for i in 2..12 {
        write(&file, &format!(r#"{{"v":{i}}}"#));
        h.note_changed(now);
        now += 150;
        if let Some(r) = h.tick(now) {
            started = Some((i, r));
            break;
        }
    }
    let (at_change, result) = started.expect("the cap started a version while the typing went on");
    assert_eq!(result, CommitResult::Committed);
    assert_eq!(at_change, 5, "the change at 600 ms waits 0 ms");
    assert_eq!(h.status().commits, 1, "{:?}", h.status().last_error);
}

#[test]
fn quitting_and_save_a_version_now_do_not_wait_for_the_quiet() {
    let dir = tmp();
    let file = dir.path().join("notes.json");
    write(&file, r#"{"v":1}"#);
    let mut h = history_with(dir.path(), VersionTiming { quiet_ms: 60_000, max_wait_ms: 600_000 }, Hooks::default());
    h.configure(true, "");
    write(&file, r#"{"v":2}"#);
    h.note_changed(T0);
    assert!(h.commit(T0, Some("manual commit")).ok());
    assert_eq!(h.status().commits, 1);
    assert!(!h.status().pending);
    write(&file, r#"{"v":3}"#);
    h.note_changed(T0 + 10);
    assert_eq!(h.flush(T0 + 20), Some(CommitResult::Committed));
    assert_eq!(h.status().commits, 2);
    assert_eq!(h.changes().due(), None);
    assert_eq!(h.history(Some(2), None)[1].subject, "manual commit");
}

#[test]
fn a_background_sync_is_not_due_while_edits_wait_for_their_quiet() {
    let dir = tmp();
    write(&dir.path().join("notes.json"), r#"{"v":1}"#);
    let mut h = history_with(dir.path(), VersionTiming { quiet_ms: 60_000, max_wait_ms: 600_000 }, Hooks::default());
    h.configure(true, "");
    h.state.remote = "https://example.invalid/notes.git".to_owned();
    assert!(h.sync_due(T0, 0));
    h.note_changed(T0);
    assert!(!h.sync_due(T0, 0));
    h.flush(T0);
    assert!(h.sync_due(T0, 0));
}

#[test]
fn a_change_does_nothing_while_history_is_off() {
    let dir = tmp();
    let h = history(dir.path());
    assert_eq!(h.note_changed(T0), None);
    assert_eq!(h.changes().due(), None);
    assert!(!h.status().pending);
}

#[test]
fn built_with_the_default_options_history_uses_the_default_timing_and_a_uniform_timing_sets_every_delay() {
    let dir = tmp();
    assert_eq!(History::new(dir.path(), HistoryOptions::default()).changes().timing(), DEFAULT_TIMING);
    assert_eq!(history(dir.path()).changes().timing(), uniform_timing(10));
    assert_eq!(history_with(dir.path(), VersionTiming { quiet_ms: 99, ..uniform_timing(10) }, Hooks::default()).changes().timing().quiet_ms, 99);
}

#[test]
fn a_failed_commit_attempt_restarts_the_wait_cap() {
    let dir = tmp();
    write(&dir.path().join("notes.json"), r#"{"v":1}"#);
    let hooks = Hooks { before_snapshot: Box::new(|| Err("no snapshot today".to_owned())), ..Hooks::default() };
    let mut h = history_with(dir.path(), VersionTiming { quiet_ms: 20, max_wait_ms: 500 }, hooks);
    h.configure(true, "");
    h.note_changed(T0);
    assert_eq!(h.tick(T0 + 20), Some(CommitResult::Failed("no snapshot today".to_owned())));
    assert!(h.status().last_error.as_deref().is_some_and(|e| e.contains("no snapshot today")));
    assert_eq!(h.changes().pending_since(), None);
}

#[test]
fn an_edit_made_while_a_version_is_written_keeps_its_own_wait() {
    let dir = tmp();
    let file = dir.path().join("notes.json");
    write(&file, r#"{"v":1}"#);
    let handle: Arc<Mutex<Option<notes_core::history::Changes>>> = Arc::new(Mutex::new(None));
    let in_hook = Arc::clone(&handle);
    let hooks = Hooks {
        before_snapshot: Box::new(move || {
            if let Some(changes) = in_hook.lock().expect("handle").take() {
                changes.note_changed(T0 + 5);
            }
            Ok(())
        }),
        ..Hooks::default()
    };
    let mut h = history_with(dir.path(), VersionTiming { quiet_ms: 60_000, max_wait_ms: 600_000 }, hooks);
    h.configure(true, "");
    *handle.lock().expect("handle") = Some(h.changes());
    h.note_changed(T0);
    assert!(h.commit(T0, Some("first")).ok());
    assert_eq!(h.status().commits, 1);
    assert!(h.status().pending);
    assert!(h.changes().due().is_some());
    assert!(h.changes().pending_since().is_some());
    h.state.remote = "https://example.invalid/notes.git".to_owned();
    assert!(!h.sync_due(T0, 0));
    h.state.remote = String::new();
    write(&file, r#"{"v":2}"#);
    assert_eq!(h.flush(T0 + 10), Some(CommitResult::Committed));
    assert_eq!(h.status().commits, 2);
    assert!(!h.status().pending);
    assert_eq!(h.changes().due(), None);
}

#[test]
fn a_manual_version_stops_the_waiting_timer_and_one_that_cannot_start_leaves_the_edit_for_quit() {
    let dir = tmp();
    let file = dir.path().join("notes.json");
    write(&file, r#"{"v":1}"#);
    let mut h = history_with(dir.path(), VersionTiming { quiet_ms: 60_000, max_wait_ms: 600_000 }, Hooks::default());
    h.configure(true, "");
    h.note_changed(T0);
    assert!(h.commit(T0, Some("manual")).ok());
    assert_eq!(h.changes().due(), None);
    assert!(!h.status().pending);

    write(&file, r#"{"v":2}"#);
    h.note_changed(T0 + 10);
    h.state.available = Some(false);
    assert_eq!(h.commit(T0 + 20, None), CommitResult::Failed("git unavailable".to_owned()));
    assert!(h.status().pending);
    h.state.available = Some(true);
    assert_eq!(h.flush(T0 + 30), Some(CommitResult::Committed));
    assert_eq!(h.status().commits, 2);
}

#[test]
fn flush_with_history_off_commits_nothing() {
    let dir = tmp();
    let mut h = history(dir.path());
    assert_eq!(h.flush(T0), None);
    assert_eq!(h.status().commits, 0);
}

#[test]
fn a_history_repository_made_here_has_notes_apps_layout() {
    let dir = tmp();
    write(&dir.path().join("notes.json"), r#"{"notes":[]}"#);
    let mut h = history(dir.path());
    h.configure(true, "");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    let repo = dir.path().join("history");
    assert_eq!(git(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    assert_eq!(git(&repo, &["log", "-1", "--format=%an <%ae>|%cn <%ce>|%s"]), "Notes <notes@localhost>|Notes <notes@localhost>|notes 2023-11-14 22:13:20");
    assert_eq!(git(&repo, &["show", "HEAD:notes.json"]), r#"{"notes":[]}"#);
    assert_eq!(git(&repo, &["show", "--name-only", "--format=", "HEAD"]), "notes.json");
}

fn passes_without_the_users_git_config(test: &str) -> bool {
    const ISOLATED: &str = "NOTES_TEST_ISOLATED_GIT";
    if std::env::var_os(ISOLATED).is_some() {
        return false;
    }
    let dir = tmp();
    let config = dir.path().join("gitconfig");
    write(&config, "");
    let out = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--exact", test])
        .env(ISOLATED, "1")
        .env("GIT_CONFIG_GLOBAL", &config)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("the test runs again");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.contains("1 passed"), "{text}{}", String::from_utf8_lossy(&out.stderr));
    true
}

#[test]
fn a_failed_commit_from_a_hook_keeps_the_edit_unversioned_and_the_next_attempt_commits() {
    if passes_without_the_users_git_config("a_failed_commit_from_a_hook_keeps_the_edit_unversioned_and_the_next_attempt_commits") {
        return;
    }
    let dir = tmp();
    let file = dir.path().join("notes.json");
    write(&file, r#"{"v":1}"#);
    let mut h = history_with(dir.path(), VersionTiming { quiet_ms: 20, max_wait_ms: 500 }, Hooks::default());
    h.configure(true, "");
    let hook = h.git_dir().join("hooks").join("pre-commit");
    fs::create_dir_all(hook.parent().expect("hooks dir")).expect("mkdir");
    write(&hook, "#!/bin/sh\necho refused by the hook >&2\nexit 1\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    h.note_changed(T0);
    assert_eq!(h.tick(T0 + 20), Some(CommitResult::Failed("refused by the hook".to_owned())));
    assert_eq!(h.status().commits, 0);
    assert_eq!(h.status().last_error.as_deref(), Some("refused by the hook"));
    assert_eq!(h.changes().pending_since(), None, "the cap starts again with the next edit");
    fs::remove_file(&hook).expect("remove the hook");
    h.note_changed(T0 + 100);
    assert_eq!(h.changes().pending_since(), Some(T0 + 100));
    assert_eq!(h.tick(T0 + 120), Some(CommitResult::Committed));
    assert_eq!(h.status().commits, 1);
    assert_eq!(h.status().last_error, None);
}

#[test]
fn a_fresh_index_lock_is_left_and_the_commit_retries_later_while_a_stale_one_is_cleared() {
    let dir = tmp();
    let file = dir.path().join("notes.json");
    write(&file, r#"{"v":1}"#);
    let mut h = history(dir.path());
    h.configure(true, "");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    let lock = h.git_dir().join("index.lock");
    write(&lock, "");
    write(&file, r#"{"v":2}"#);
    let refused = h.commit(T0, None);
    assert!(matches!(&refused, CommitResult::Failed(e) if e.contains("index.lock")), "{refused:?}");
    assert!(lock.exists(), "a lock another git may hold is left alone");
    age(&lock, 11);
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert!(!lock.exists());
    assert_eq!(h.status().commits, 2);
}

fn every_tree_file(repo: &Path) -> Vec<(String, String)> {
    git(repo, &["rev-list", "--all"])
        .lines()
        .flat_map(|commit| {
            git(repo, &["-c", "core.quotePath=false", "ls-tree", "-r", "--name-only", commit])
                .lines()
                .map(|path| (path.to_owned(), git(repo, &["show", &format!("{commit}:{path}")])))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn a_note_kept_out_of_history_never_appears_in_any_commit() {
    let dir = tmp();
    let tree = tmp();
    let secret = tree.path().join("Diary.md");
    write(
        &dir.path().join("notes.json"),
        r#"{"version":2,"notes":[{"id":"keep","title":"Public","body":"shared words","tags":["a"]},{"id":"hide","title":"Diary","body":"secret words","tags":["private"],"updatedAt":5}]}"#,
    );
    write(&secret, "secret words\n");
    write(&tree.path().join("Open.md"), "shared words\n");
    let home: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
    let home_read = Arc::clone(&home);
    let secret_path = secret.clone();
    let hooks = Hooks {
        work_tree: Box::new(move || home_read.lock().expect("home").clone()),
        kept_out: Box::new(move || vec![KeptOut { id: "hide".to_owned(), file_path: Some(secret_path.clone()) }]),
        ..Hooks::default()
    };
    let mut h = history_with(dir.path(), uniform_timing(10), hooks);
    h.configure(true, "");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    let snapshot = git(h.dir(), &["show", "HEAD:notes.json"]);
    assert_eq!(
        snapshot,
        "{\n  \"version\": 2,\n  \"notes\": [\n    {\n      \"id\": \"keep\",\n      \"title\": \"Public\",\n      \"body\": \"shared words\",\n      \"tags\": [\n        \"a\"\n      ]\n    },\n    {\n      \"id\": \"hide\",\n      \"updatedAt\": 5\n    }\n  ]\n}",
        "kept-out fields leave the snapshot and the key order stays"
    );
    *home.lock().expect("home") = Some(tree.path().to_path_buf());
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    write(&secret, "more secret words\n");
    write(&tree.path().join("Open.md"), "shared words, edited\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    let all = every_tree_file(h.dir());
    assert!(all.iter().any(|(path, _)| path == "Open.md"));
    assert!(all.iter().all(|(path, text)| path != "Diary.md" && !text.contains("secret words")), "{all:?}");
}

#[test]
fn versions_list_each_commit_with_its_changed_files_and_renames() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    let lines: String = (0..8).map(|i| format!("line {i} of a note long enough for git to see the rename\n")).collect();
    write(&tree.path().join("One.md"), &lines);
    write(&tree.path().join("Two words.md"), "two\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    fs::rename(tree.path().join("One.md"), tree.path().join("Uno.md")).expect("rename");
    fs::remove_file(tree.path().join("Two words.md")).expect("remove");
    write(&tree.path().join("Three.md"), "three\n");
    assert_eq!(h.commit(T0 + 1000, None), CommitResult::Committed);
    let versions = h.versions(10, 0);
    assert_eq!(versions.len(), 2);
    let files = |i: usize| versions[i].files.iter().map(|f| (f.status, f.path.as_str())).collect::<Vec<_>>();
    assert_eq!(files(0), [('A', "Three.md"), ('D', "Two words.md"), ('R', "Uno.md")]);
    assert_eq!(files(1), [('A', "One.md"), ('A', "Two words.md")]);
    assert_eq!(h.versions(10, 1).len(), 1);
    assert_eq!(h.versions(10, 1)[0].hash, versions[1].hash);
    assert!(versions[0].at > 0 && versions[0].hash.len() == 40);

    assert_eq!(h.blob_before(&versions[0].hash, "One.md", 1 << 20), BlobBefore::Data(lines.clone().into_bytes()));
    assert_eq!(h.blob_before(&versions[0].hash, "One.md", 10), BlobBefore::TooLarge);
    assert_eq!(h.blob_before(&versions[0].hash, "Nope.md", 1 << 20), BlobBefore::Missing);
    assert_eq!(h.blob_before(&versions[1].hash, "One.md", 1 << 20), BlobBefore::Missing);
}

#[test]
fn parse_version_reads_a_name_status_chunk_like_notes_app() {
    let chunk = "abc\u{1f}1700000000\n\0M\0a.md\0R087\0old.md\0new.md\0Dx\0D\0gone.md\0";
    let v = parse_version(chunk);
    assert_eq!(v.hash, "abc");
    assert_eq!(v.at, 1_700_000_000_000);
    assert_eq!(v.files.iter().map(|f| (f.status, f.path.as_str())).collect::<Vec<_>>(), [('M', "a.md"), ('R', "new.md"), ('D', "gone.md")]);
    assert_eq!(parse_version("abc\u{1f}5\0M").files, []);
}

const NOTES_APP_TREE_EXCLUDE: &str = "*\n!*/\n!*.md\n!*.markdown\n!*.mdx\n!*.txt\n!*.text\n!*.tex\n!*.latex\n!*.bib\n!*.org\n!*.rst\n!*.html\n!*.htm\n!*.url\n!*.mdlock\n!*.[pP][nN][gG]\n!*.[jJ][pP][gG]\n!*.[jJ][pP][eE][gG]\n!*.[gG][iI][fF]\n!*.[wW][eE][bB][pP]\n!*.[bB][mM][pP]\n!*.[iI][cC][oO]\n!*.[aA][vV][iI][fF]\n.trash/\n.obsidian/\n";

#[test]
fn the_tree_exclude_file_is_notes_apps_line_for_line() {
    let ours: Vec<String> = tree_exclude().lines().map(str::to_owned).collect();
    let theirs: Vec<&str> = NOTES_APP_TREE_EXCLUDE.lines().collect();
    assert_eq!(ours, theirs);
    assert_eq!(tree_exclude(), NOTES_APP_TREE_EXCLUDE);
}

#[test]
fn history_commits_the_pictures_in_the_notes_folder_in_any_case_but_not_those_in_trash_or_obsidian() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    for rel in ["Trip/IMG_0001.JPG", "Trip/ridge.png", "Trip/sky.WebP", ".trash/old.png", ".obsidian/icon.png"] {
        let at = tree.path().join(rel);
        fs::create_dir_all(at.parent().expect("a folder")).expect("mkdir");
        fs::write(&at, [7_u8; 128]).expect("write");
    }
    write(&tree.path().join("Trip").join("Notes.md"), "the trip\n");
    fs::write(tree.path().join("Trip").join("clip.mov"), [1_u8; 16]).expect("write");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(
        tracked(&h),
        ["Trip/IMG_0001.JPG", "Trip/Notes.md", "Trip/ridge.png", "Trip/sky.WebP"],
        "pictures go in whatever their case, but not from the trash or .obsidian, and other files stay out"
    );
    assert_eq!(git(h.dir(), &["rev-parse", "HEAD:Trip/ridge.png"]), git(tree.path(), &["hash-object", "Trip/ridge.png"]), "the picture is stored byte for byte");
}

fn sized(path: &Path, bytes: u64, fill: u8) {
    let mut data = vec![fill; 4096];
    data.truncate(bytes.min(4096) as usize);
    fs::write(path, &data).expect("write");
    fs::OpenOptions::new().write(true).open(path).expect("open").set_len(bytes).expect("size");
}

#[test]
fn a_picture_over_the_cap_is_not_staged_and_one_that_grows_over_it_keeps_its_committed_version_while_notes_still_commit() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    sized(&tree.path().join("huge.png"), MAX_PICTURE_BYTES + 1, 3);
    sized(&tree.path().join("edge.png"), MAX_PICTURE_BYTES, 4);
    sized(&tree.path().join("small.jpg"), 2048, 5);
    write(&tree.path().join("Note.md"), "one\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["Note.md", "edge.png", "small.jpg"], "a picture of exactly the cap goes in, one byte more stays out");
    let committed = git(h.dir(), &["rev-parse", "HEAD:small.jpg"]);
    sized(&tree.path().join("small.jpg"), MAX_PICTURE_BYTES + 10, 6);
    write(&tree.path().join("Note.md"), "two\n");
    write(&tree.path().join("New.md"), "new\n");
    assert_eq!(h.commit(T0 + 60_000, None), CommitResult::Committed, "the note change still commits");
    assert_eq!(git(h.dir(), &["show", "HEAD:Note.md"]), "two");
    assert_eq!(git(h.dir(), &["show", "HEAD:New.md"]), "new");
    assert_eq!(git(h.dir(), &["rev-parse", "HEAD:small.jpg"]), committed, "the grown picture keeps the version it had");
    assert_eq!(tracked(&h), ["New.md", "Note.md", "edge.png", "small.jpg"]);
}

#[test]
fn a_big_picture_whose_name_looks_like_a_pattern_leaves_out_only_itself() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    sized(&tree.path().join("[ab].png"), MAX_PICTURE_BYTES + 1, 2);
    sized(&tree.path().join("a.png"), 512, 3);
    sized(&tree.path().join("b.png"), 512, 5);
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["a.png", "b.png"], "the big picture's name is taken literally, not as a pattern");
}

#[test]
fn a_committed_picture_that_is_deleted_leaves_the_next_version() {
    let dir = tmp();
    let tree = tmp();
    let mut h = history_with(dir.path(), uniform_timing(10), tree_hooks(tree.path()));
    h.configure(true, "");
    sized(&tree.path().join("gone.png"), 512, 1);
    write(&tree.path().join("Note.md"), "one\n");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    fs::remove_file(tree.path().join("gone.png")).expect("delete the picture");
    assert_eq!(h.commit(T0 + 60_000, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["Note.md"], "a picture that cannot be measured any more is not held back");
}

#[cfg(unix)]
#[test]
fn a_picture_listing_that_fails_stops_the_version_so_no_picture_over_the_cap_slips_in() {
    let dir = tmp();
    let tree = tmp();
    let flag = dir.path().join("fail");
    let options =
        HistoryOptions { timing: uniform_timing(10), git: failing_git(dir.path(), &flag, "--exclude-standard"), hooks: tree_hooks(tree.path()), ..HistoryOptions::default() };
    let mut h = History::new(dir.path(), options);
    h.configure(true, "");
    write(&tree.path().join("note.md"), "note\n");
    sized(&tree.path().join("huge.png"), MAX_PICTURE_BYTES + 1, 9);
    write(&flag, "");
    assert_eq!(h.commit(T0, None), CommitResult::Failed("boom".to_owned()));
    assert_eq!(h.status().commits, 0);
    fs::remove_file(&flag).expect("remove the flag");
    assert_eq!(h.commit(T0, None), CommitResult::Committed);
    assert_eq!(tracked(&h), ["note.md"], "once the listing works the big picture stays out");
}

#[test]
fn a_change_waits_until_its_version_is_saved_and_never_while_history_is_off() {
    let dir = tmp();
    write(&dir.path().join("notes.json"), r#"{"v":1}"#);
    let mut h = history(dir.path());
    let changes = h.changes();
    h.configure(false, "");
    h.note_changed(T0);
    assert!(!changes.waiting(), "history is off");
    h.configure(true, "");
    assert!(!changes.waiting());
    h.note_changed(T0);
    assert!(changes.waiting());
    assert_eq!(h.flush(T0), Some(CommitResult::Committed));
    assert!(!changes.waiting());
    h.note_changed(T0);
    h.configure(false, "");
    assert!(!changes.waiting(), "turning history off stops the wait");
}

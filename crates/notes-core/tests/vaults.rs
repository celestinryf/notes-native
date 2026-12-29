use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use notes_core::model::{Folder, Note, sanitize_note};
use notes_core::store::{ListOpts, NoteInput, NotePatch, ScanOpts, Store, StoreError, Tags};
use serde_json::{Value, json};
use tempfile::TempDir;

#[path = "support/library.rs"]
mod library;
use library::Bench;

#[path = "vaults/move_to_files.rs"]
mod move_to_files;
#[path = "vaults/parity.rs"]
mod parity;
#[path = "vaults/properties.rs"]
mod properties;
#[path = "vaults/respelled.rs"]
mod respelled;
#[path = "vaults/unreadable_folders.rs"]
mod unreadable_folders;

fn temp(prefix: &str) -> TempDir {
    tempfile::Builder::new().prefix(prefix).tempdir().expect("a temp dir")
}

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).expect("file text")
}

fn s(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().into_owned()
}

fn later(path: impl AsRef<Path>) {
    let file = fs::OpenOptions::new().write(true).open(path).expect("open");
    file.set_modified(SystemTime::now() + Duration::from_secs(5)).expect("set mtime");
}

fn make_vault_dir() -> TempDir {
    let dir = temp("notes-vault-");
    let p = dir.path();
    fs::create_dir_all(p.join("Projects").join("Deep")).expect("dirs");
    fs::create_dir(p.join(".obsidian")).expect("obsidian");
    fs::write(p.join("Inbox.md"), "# Inbox\n\nhello\n").expect("inbox");
    fs::write(p.join("Projects").join("Plan.md"), "plan\n").expect("plan");
    fs::write(p.join("Projects").join("Deep").join("notes.txt"), "deep\n").expect("deep");
    fs::write(p.join("Projects").join("image.png"), [0x89, 0x50]).expect("png");
    fs::write(p.join(".obsidian").join("app.json"), "{}").expect("app");
    dir
}

fn add(store: &mut Store, dir: &Path) -> String {
    store.add_vault(&json!({ "path": dir })).expect("vault").id
}

fn scan(store: &mut Store, id: &str) -> notes_core::store::VaultScan {
    store.scan_vault(id, &ScanOpts::default()).expect("scan").expect("vault")
}

fn by_title(store: &Store, title: &str) -> Arc<Note> {
    store.library.notes.iter().find(|n| n.title == title).cloned().unwrap_or_else(|| panic!("no note titled {title}"))
}

fn by_path(store: &Store, path: &Path) -> Arc<Note> {
    store.find_by_path(&s(path)).cloned().unwrap_or_else(|| panic!("no note at {}", path.display()))
}

fn folder_named(store: &Store, name: &str) -> Folder {
    store.library.folders.iter().find(|f| f.name == name).cloned().unwrap_or_else(|| panic!("no folder {name}"))
}

fn root_of(store: &Store, vault_id: &str) -> Folder {
    store.vault_root_folder(vault_id).cloned().expect("root folder")
}

fn titled(title: &str) -> NoteInput {
    NoteInput { title: Some(title.to_owned()), ..NoteInput::default() }
}

fn note(title: Option<&str>, body: &str) -> NoteInput {
    NoteInput { title: title.map(str::to_owned), body: Some(body.to_owned()), ..NoteInput::default() }
}

fn retitle(title: &str) -> NotePatch {
    NotePatch { title: Some(title.to_owned()), ..NotePatch::default() }
}

fn rebody(body: &str) -> NotePatch {
    NotePatch { body: Some(body.to_owned()), ..NotePatch::default() }
}

fn refolder(folder_id: Option<&str>) -> NotePatch {
    NotePatch { folder_id: Some(folder_id.map(str::to_owned)), ..NotePatch::default() }
}

fn retag(tags: &str) -> NotePatch {
    NotePatch { tags: Some(tags.into()), ..NotePatch::default() }
}

fn edit(store: &mut Store, id: &str, patch: NotePatch) -> Arc<Note> {
    store.update(id, patch).expect("update").expect("found")
}

fn expect_err<T: std::fmt::Debug>(r: Result<T, StoreError>, code: &str, words: &str) {
    let err = r.expect_err(code);
    assert_eq!(err.code, code, "{err}");
    assert!(err.message.contains(words), "{err}");
}

fn mutate(store: &mut Store, id: &str, change: impl FnOnce(&mut Note)) {
    let n = store.library.notes.iter_mut().find(|n| n.id == id).expect("note");
    change(Arc::make_mut(n));
}

#[test]
fn a_scan_mirrors_directories_as_folders_and_text_files_as_notes_skipping_hidden_dirs_and_other_files() {
    let dir = make_vault_dir();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = store.add_vault(&json!({ "path": dir.path(), "name": "Vault" })).expect("vault");
    assert_eq!(scan(&mut store, &v.id).added, 3);
    let root = root_of(&store, &v.id);
    assert_eq!(root.name, "Vault");
    let tree = store.folder_tree();
    let node = tree.iter().find(|f| f.id == root.id).expect("vault node");
    assert_eq!(node.children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Projects"]);
    assert_eq!(node.children[0].children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Deep"]);
    let titles: Vec<String> = store.list(&ListOpts { folder_id: Some(Some(root.id.clone())), ..ListOpts::default() }, None).iter().map(|n| n.title.clone()).collect();
    assert_eq!(titles, ["Inbox"]);
    let deep = by_title(&store, "notes");
    assert_eq!(deep.vault_id.as_deref(), Some(v.id.as_str()));
    assert_eq!(deep.file_kind.as_deref(), Some("text"));
    let again = scan(&mut store, &v.id);
    assert_eq!((again.added, again.updated, again.removed), (0, 0, 0));
    fs::write(dir.path().join("New.md"), "new\n").expect("new");
    fs::remove_file(dir.path().join("Projects").join("Plan.md")).expect("rm");
    let third = scan(&mut store, &v.id);
    assert_eq!((third.added, third.removed), (1, 1));
    assert!(store.library.notes.iter().any(|n| n.title == "New"));
    assert!(!store.library.notes.iter().any(|n| n.title == "Plan"));
}

#[test]
fn vault_notes_create_rename_move_and_trash_restore_destroy_through_dot_trash() {
    let dir = make_vault_dir();
    let p = dir.path();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, p);
    scan(&mut store, &v);
    let root = root_of(&store, &v);
    let projects = folder_named(&store, "Projects");

    let n = store.create_vault_note(&root.id, note(Some("Meeting: notes?"), "agenda\n")).expect("create");
    assert_eq!(n.title, "Meeting notes");
    assert!(p.join("Meeting notes.md").exists());
    let n2 = store.create_vault_note(&root.id, titled("Meeting notes")).expect("create 2");
    assert_eq!(n2.title, "Meeting notes 2", "a clash gets a suffix");

    edit(&mut store, &n.id, retitle("Renamed"));
    assert!(p.join("Renamed.md").exists() && !p.join("Meeting notes.md").exists());
    edit(&mut store, &n.id, rebody("agenda\nitem\n"));
    assert_eq!(text(p.join("Renamed.md")), "agenda\nitem\n");

    edit(&mut store, &n.id, refolder(Some(&projects.id)));
    assert!(p.join("Projects").join("Renamed.md").exists());
    assert_eq!(store.get(&n.id).expect("n").folder_id.as_deref(), Some(projects.id.as_str()));
    expect_err(store.update(&n.id, refolder(None)), "EVAULT", "within its vault");

    store.trash(&n.id).expect("trash");
    assert!(p.join(".trash").join("Renamed.md").exists());
    assert!(!p.join("Projects").join("Renamed.md").exists());
    store.restore(&n.id).expect("restore");
    assert!(p.join("Projects").join("Renamed.md").exists());
    store.trash(&n.id).expect("trash");
    assert!(store.destroy(&n.id).expect("destroy"));
    assert!(!p.join(".trash").join("Renamed.md").exists(), "delete forever removes the file");
    assert!(store.get(&n.id).is_none());

    let sub = store.create_folder("Ideas", Some(&root.id)).expect("sub");
    assert!(p.join("Ideas").is_dir());
    let in_sub = store.create_vault_note(&sub.id, titled("One")).expect("one");
    store.rename_folder(&sub.id, "Thoughts").expect("rename");
    assert!(p.join("Thoughts").join("One.md").exists());
    assert_eq!(store.get(&in_sub.id).expect("one").file_path.as_deref(), Some(s(p.join("Thoughts").join("One.md")).as_str()));
    assert!(store.move_folder(&sub.id, Some(&projects.id)).expect("move").is_ok());
    assert_eq!(store.get(&in_sub.id).expect("one").file_path.as_deref(), Some(s(p.join("Projects").join("Thoughts").join("One.md")).as_str()));
    store.delete_folder(&sub.id).expect("delete").expect("found").expect("deleted");
    assert!(p.join("Projects").join("One.md").exists(), "contents lifted to the parent directory");
    assert!(!p.join("Projects").join("Thoughts").exists());
    assert_eq!(store.get(&in_sub.id).expect("one").folder_id.as_deref(), Some(projects.id.as_str()));
    assert!(store.delete_folder(&root.id).expect("delete").expect("found").is_err(), "a vault root is removed with remove_vault");

    assert!(store.remove_vault(&v).expect("remove"));
    assert!(store.library.notes.iter().all(|x| x.vault_id.as_deref() != Some(v.as_str())));
    assert!(p.join("Inbox.md").exists(), "files are untouched by removing the vault");
}

#[test]
fn a_note_created_in_a_vault_folder_without_a_notes_folder_is_written_into_that_vault() {
    let dir = make_vault_dir();
    let p = dir.path();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, p);
    scan(&mut store, &v);
    assert!(store.home_vault().is_none());
    let projects = folder_named(&store, "Projects");
    let root = root_of(&store, &v);

    let n = store.create(NoteInput { folder_id: Some(projects.id.clone()), ..note(Some("Fresh"), "new text\n") }).expect("create");
    assert_eq!(n.vault_id.as_deref(), Some(v.as_str()));
    assert_eq!(n.folder_id.as_deref(), Some(projects.id.as_str()));
    assert_eq!(n.file_path.as_deref(), Some(s(p.join("Projects").join("Fresh.md")).as_str()));
    assert_eq!(text(p.join("Projects").join("Fresh.md")), "new text\n");
    let top = store.create(NoteInput { folder_id: Some(root.id.clone()), ..titled("Top") }).expect("top");
    assert_eq!(top.file_path.as_deref(), Some(s(p.join("Top.md")).as_str()));
    scan(&mut store, &v);
    assert_eq!(by_path(&store, &p.join("Projects").join("Fresh.md")).id, n.id, "the next scan finds the same note");

    let before = store.serialize();
    bench.faults.file_writes.store(true, Ordering::SeqCst);
    store.create(NoteInput { folder_id: Some(projects.id.clone()), ..titled("Refused") }).expect_err("the file cannot be written");
    bench.faults.file_writes.store(false, Ordering::SeqCst);
    assert!(!p.join("Projects").join("Refused.md").exists());
    assert_eq!(store.serialize()["notes"], before["notes"]);
}

#[test]
fn deleting_a_vault_folder_whose_directory_cannot_be_removed_keeps_the_folder_and_its_files() {
    let dir = make_vault_dir();
    let p = dir.path();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, p);
    scan(&mut store, &v);
    let projects = folder_named(&store, "Projects");
    store.set_settings(&json!({ "expandedFolders": [projects.id], "treeExpanded": [projects.id] })).expect("settings");
    let before = store.serialize();

    bench.faults.dir_removals.store(true, Ordering::SeqCst);
    let err = store.delete_folder(&projects.id).expect_err("the directory stays");
    bench.faults.dir_removals.store(false, Ordering::SeqCst);
    assert_eq!(err.code, "EPERM");
    let after = store.serialize();
    for key in ["notes", "folders", "settings"] {
        assert_eq!(after[key], before[key], "{key}");
    }
    assert!(p.join("Projects").join("Plan.md").exists() && !p.join("Plan.md").exists());
    assert!(p.join("Projects").join("image.png").exists() && !p.join("image.png").exists());
    assert!(p.join("Projects").join("Deep").join("notes.txt").exists() && !p.join("Deep").exists());

    scan(&mut store, &v);
    assert_eq!(folder_named(&store, "Projects").id, projects.id, "the next scan keeps the same folder");
}

#[test]
fn vault_trash_survives_a_restart_restores_to_its_folder_and_a_plain_note_dropped_in_becomes_a_file() {
    let dir = make_vault_dir();
    let p = dir.path();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, p);
    scan(&mut store, &v);
    let projects = folder_named(&store, "Projects");
    let plan = by_title(&store, "Plan");
    store.trash(&plan.id).expect("trash");
    assert!(p.join(".trash").join("Plan.md").exists());
    drop(store);
    let mut store = bench.open();
    assert!(store.get(&plan.id).expect("plan").trashed_from.is_some(), "the origin is saved");
    store.restore(&plan.id).expect("restore");
    assert!(p.join("Projects").join("Plan.md").exists(), "restored to its directory, not left in .trash");
    let back = store.get(&plan.id).expect("plan");
    assert_eq!((back.folder_id.as_deref(), back.trashed_from.as_deref()), (Some(projects.id.as_str()), None));

    let deep = by_title(&store, "notes");
    let deep_folder = deep.folder_id.clone().expect("deep folder");
    store.trash(&deep.id).expect("trash");
    store.delete_folder(&deep_folder).expect("delete").expect("found").expect("deleted");
    store.restore(&deep.id).expect("restore");
    assert!(p.join("Projects").join("notes.txt").exists(), "restored into the parent after its folder was deleted");

    let inbox = by_title(&store, "Inbox");
    store.trash(&inbox.id).expect("trash");
    mutate(&mut store, &inbox.id, |n| n.trashed_from = None);
    store.restore(&inbox.id).expect("restore");
    assert!(p.join("Inbox.md").exists());

    let plain = store.create(note(Some("Loose idea"), "loose\n")).expect("plain");
    let after = edit(&mut store, &plain.id, refolder(Some(&projects.id)));
    assert_eq!(after.vault_id.as_deref(), Some(v.as_str()));
    assert_eq!(after.file_path.as_deref(), Some(s(p.join("Projects").join("Loose idea.md")).as_str()));
    assert_eq!(text(p.join("Projects").join("Loose idea.md")), "loose\n");

    fs::rename(p.join("Inbox.md"), p.join("Inbox.md.tmp")).expect("away");
    let r = store.scan_vault(&v, &ScanOpts { allow_removals: false, paths: None }).expect("scan").expect("vault");
    assert_eq!(r.removed, 0);
    assert!(store.get(&inbox.id).is_some(), "kept during a short absence");
}

#[test]
fn an_unavailable_folder_removes_nothing_an_outside_rename_keeps_the_note_and_a_bad_file_does_not_stop_the_scan() {
    let dir = make_vault_dir();
    let p = dir.path().to_path_buf();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, &p);
    scan(&mut store, &v);
    let plan = by_title(&store, "Plan");
    edit(&mut store, &plan.id, NotePatch { tags: Some("keep".into()), pinned: Some(true), ..NotePatch::default() });
    fs::rename(p.join("Projects").join("Plan.md"), p.join("Projects").join("Roadmap.md")).expect("rename");
    assert_eq!(scan(&mut store, &v).removed, 0);
    let same = store.get(&plan.id).expect("same note");
    assert_eq!((same.title.as_str(), same.tags.clone(), same.pinned), ("Roadmap", vec!["keep".to_owned()], true));

    fs::write(p.join("Inbox.md"), [0xff, 0xfe, 0x41]).expect("bad");
    fs::write(p.join("New.md"), "new\n").expect("new");
    assert_eq!(scan(&mut store, &v).added, 1, "the file after the bad one is still found");

    let away = PathBuf::from(format!("{}-away", p.display()));
    fs::rename(&p, &away).expect("away");
    assert!(scan(&mut store, &v).unavailable);
    assert!(store.get(&plan.id).is_some(), "notes are kept while the folder is away");
    fs::rename(&away, &p).expect("back");

    expect_err(store.add_vault(&json!({ "path": p.join("Projects") })), "EOVERLAP", "overlaps");
    let deep = by_title(&store, "notes");
    store.trash(&deep.id).expect("trash");
    assert!(p.join(".trash").join("notes.txt").exists());
    let live = s(p.join("Projects").join("Roadmap.md"));
    mutate(&mut store, &deep.id, |n| n.file_path = Some(live.clone()));
    store.destroy(&deep.id).expect("destroy");
    assert!(p.join("Projects").join("Roadmap.md").exists(), "a live file is never deleted from the trash");
}

#[test]
fn no_vault_and_no_notes_folder_may_sit_inside_a_vault_or_hold_one() {
    let dir = make_vault_dir();
    let p = dir.path();
    let bench = Bench::new();
    let mut store = bench.open();
    let projects = store.add_vault(&json!({ "path": p.join("Projects"), "name": "Projects" })).expect("projects");
    expect_err(store.add_vault(&json!({ "path": p })), "EOVERLAP", "overlaps the vault \"Projects\"");
    expect_err(store.add_vault(&json!({ "path": p.join("Projects").join("Deep") })), "EOVERLAP", "overlaps the vault \"Projects\"");
    let home_inside = p.join("Projects").join("Deep").join("Home");
    expect_err(store.add_home_vault(&s(&home_inside)), "EOVERLAP", "overlaps the vault \"Projects\"");
    assert!(!home_inside.exists(), "a refused notes folder is not created");
    assert_eq!(store.add_vault(&json!({ "path": p.join("Projects") })).expect("same").id, projects.id, "the same folder again is the same vault");
    fs::create_dir(p.join("Projects2")).expect("sibling");
    assert_ne!(store.add_vault(&json!({ "path": p.join("Projects2") })).expect("sibling").id, projects.id, "a sibling whose name starts the same is not inside");
    assert_eq!(store.library.vaults.len(), 2);
    expect_err(store.add_vault(&json!({ "path": p.join("missing") })), "ENOENT", "Folder not found");
}

#[test]
fn a_file_changed_on_disk_is_not_overwritten_by_a_stale_save_unless_forced() {
    let dir = make_vault_dir();
    let inbox_file = dir.path().join("Inbox.md");
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, dir.path());
    scan(&mut store, &v);
    let inbox = by_title(&store, "Inbox");
    fs::write(&inbox_file, "# Inbox\nedited by git\n").expect("theirs");
    later(&inbox_file);
    expect_err(store.update(&inbox.id, rebody("my version\n")), "ECONFLICT", "changed on disk");
    assert_eq!(text(&inbox_file), "# Inbox\nedited by git\n", "their edit is kept");
    edit(&mut store, &inbox.id, NotePatch { force: true, ..rebody("my version\n") });
    assert_eq!(text(&inbox_file), "my version\n");
    fs::write(&inbox_file, "theirs 2\n").expect("theirs 2");
    later(&inbox_file);
    assert_eq!(store.refresh_file_note(&inbox.id).expect("refresh"), (true, false));
    edit(&mut store, &inbox.id, rebody("theirs 2 plus mine\n"));
    assert_eq!(text(&inbox_file), "theirs 2 plus mine\n");
}

#[test]
fn a_failed_save_during_trash_or_restore_leaves_the_note_and_its_file_as_before() {
    let dir = make_vault_dir();
    let p = dir.path();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, p);
    scan(&mut store, &v);
    let inbox = by_title(&store, "Inbox");
    bench.fail_writes(true);
    store.trash(&inbox.id).expect_err("save fails");
    let now = store.get(&inbox.id).expect("inbox");
    assert_eq!((now.trashed_at, now.file_path.as_deref()), (None, Some(s(p.join("Inbox.md")).as_str())));
    assert!(p.join("Inbox.md").exists());
    bench.fail_writes(false);
    store.trash(&inbox.id).expect("trash");
    bench.fail_writes(true);
    store.restore(&inbox.id).expect_err("save fails");
    let now = store.get(&inbox.id).expect("inbox");
    assert!(now.is_trashed(), "still trashed");
    let at = now.file_path.clone().expect("path");
    assert!(at.contains(".trash") && Path::new(&at).exists(), "the path points at the file in .trash");
    assert!(now.trashed_from.is_some(), "the origin is kept for a later restore");
    bench.fail_writes(false);
    store.restore(&inbox.id).expect("restore");
    assert!(p.join("Inbox.md").exists());
}

#[test]
fn renaming_a_vault_subfolder_by_case_only_keeps_its_name_instead_of_adding_a_number() {
    let dir = make_vault_dir();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, dir.path());
    scan(&mut store, &v);
    let projects = folder_named(&store, "Projects");
    store.rename_folder(&projects.id, "projects").expect("rename");
    assert_eq!(store.get_folder(&projects.id).expect("f").name, "projects");
    let names: Vec<String> = fs::read_dir(dir.path()).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
    assert!(names.contains(&"projects".to_owned()) && !names.contains(&"projects 2".to_owned()), "{names:?}");
}

#[test]
fn vault_folders_cannot_be_given_a_dot_name_or_a_skipped_directory_name() {
    let dir = make_vault_dir();
    let p = dir.path();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, p);
    scan(&mut store, &v);
    let root = root_of(&store, &v);
    expect_err(store.create_folder(".hidden", Some(&root.id)), "ENAME", "does not scan");
    assert!(!p.join(".hidden").exists());
    assert!(Path::new(store.create_folder("visible", Some(&root.id)).expect("ok").dir_path.as_deref().expect("dir")).is_dir());
    let projects = folder_named(&store, "Projects");
    expect_err(store.rename_folder(&projects.id, ".old"), "ENAME", "does not scan");
    expect_err(store.rename_folder(&projects.id, "node_modules"), "ENAME", "does not scan");
    expect_err(store.create_folder("Node_Modules", Some(&root.id)), "ENAME", "does not scan");
    assert_eq!(store.get_folder(&projects.id).expect("f").name, "Projects");
    assert!(p.join("Projects").is_dir());
}

#[test]
fn deleting_a_live_vault_note_forever_removes_its_file_so_the_next_scan_does_not_bring_it_back() {
    let dir = make_vault_dir();
    let p = dir.path();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, p);
    scan(&mut store, &v);
    let inbox = by_title(&store, "Inbox");
    assert!(store.destroy(&inbox.id).expect("destroy"));
    assert!(!p.join("Inbox.md").exists());
    assert!(p.join("Projects").join("Plan.md").exists(), "the rest of the vault is untouched");
    scan(&mut store, &v);
    assert!(!store.library.notes.iter().any(|n| n.title == "Inbox"));
}

struct Home {
    bench: Bench,
    store: Store,
    dir: TempDir,
    id: String,
}

impl Home {
    fn new() -> Self {
        let bench = Bench::new();
        let mut store = bench.open();
        let dir = temp("notes-home-");
        let id = store.add_home_vault(&s(dir.path())).expect("home").id;
        Self { bench, store, dir, id }
    }

    fn at(&self, parts: &[&str]) -> PathBuf {
        parts.iter().fold(self.dir.path().to_path_buf(), |p, part| p.join(part))
    }

    fn has(&self, parts: &[&str]) -> bool {
        self.at(parts).exists()
    }

    fn file_name(&self, id: &str) -> String {
        Path::new(self.store.get(id).expect("note").file_path.as_deref().expect("path")).file_name().expect("name").to_string_lossy().into_owned()
    }
}

#[test]
fn a_note_with_no_folder_becomes_a_markdown_file_at_the_top_named_by_its_first_line() {
    let mut h = Home::new();
    let n = h.store.create(NoteInput { tags: Some("food".into()), ..note(None, "# Shopping\n- eggs\n") }).expect("create");
    assert_eq!((n.vault_id.as_deref(), n.folder_id.as_deref(), n.title.as_str()), (Some(h.id.as_str()), None, ""));
    assert_eq!(h.file_name(&n.id), "Shopping.md");
    assert_eq!(text(h.at(&["Shopping.md"])), "---\ntags:\n  - food\n---\n# Shopping\n- eggs\n");
    assert_eq!(n.tags, ["food"]);
    assert!(h.store.rows(&ListOpts::default(), None)[0].outline.home);
    let body = n.body.replace("# Shopping", "# Groceries");
    edit(&mut h.store, &n.id, rebody(&body));
    assert!(h.has(&["Groceries.md"]) && !h.has(&["Shopping.md"]), "the file follows the first line");
    assert_eq!(h.store.get(&n.id).expect("n").title, "");
}

#[test]
fn an_explicit_title_names_the_file_and_a_numbered_name_does_not_keep_moving() {
    let mut h = Home::new();
    let a = h.store.create(note(Some("Plan"), "one")).expect("a");
    let b = h.store.create(note(Some("Plan"), "two")).expect("b");
    assert_eq!((a.title.as_str(), b.title.as_str()), ("Plan", "Plan"), "the title is kept; the file name is numbered");
    assert_eq!(h.file_name(&b.id), "Plan 2.md");
    edit(&mut h.store, &b.id, NotePatch { title: Some("Plan".to_owned()), ..rebody("two, edited") });
    edit(&mut h.store, &b.id, rebody("two, edited again"));
    assert_eq!(h.file_name(&b.id), "Plan 2.md");
    edit(&mut h.store, &a.id, retitle("Trip"));
    assert!(h.has(&["Trip.md"]) && !h.has(&["Plan.md"]));
    assert_eq!(h.store.get(&a.id).expect("a").title, "Trip");
    let c = h.store.create(note(None, "")).expect("c");
    let d = h.store.create(note(None, "")).expect("d");
    h.store.update(&d.id, rebody("")).expect("update");
    assert_eq!((h.file_name(&c.id), h.file_name(&d.id)), ("Untitled.md".to_owned(), "Untitled 2.md".to_owned()));
}

#[test]
fn top_level_folders_are_directories_in_the_notes_folder_and_look_like_plain_folders() {
    let mut h = Home::new();
    let work = h.store.create_folder("Work: 2026", None).expect("work");
    assert_eq!(work.parent_id, None);
    assert_eq!(work.dir_path.as_deref(), Some(s(h.at(&["Work 2026"])).as_str()));
    let sub = h.store.create_folder("Ideas", Some(&work.id)).expect("sub");
    let n = h.store.create(NoteInput { folder_id: Some(sub.id.clone()), ..note(Some("Inside"), "x") }).expect("n");
    assert!(h.has(&["Work 2026", "Ideas", "Inside.md"]));
    let tree = h.store.folder_tree();
    let node = tree.iter().find(|f| f.id == work.id).expect("node");
    assert_eq!((node.vault_id.as_deref(), node.is_vault_root), (None, false));
    h.store.rename_folder(&work.id, "Job").expect("rename");
    assert!(h.has(&["Job", "Ideas", "Inside.md"]));
    assert_eq!(h.store.get(&n.id).expect("n").file_path.as_deref(), Some(s(h.at(&["Job", "Ideas", "Inside.md"])).as_str()));
    let moved = h.store.move_folder(&sub.id, None).expect("move").expect("moved");
    assert!(h.has(&["Ideas", "Inside.md"]));
    assert_eq!(moved.parent_id, None);
    h.store.delete_folder(&sub.id).expect("delete").expect("found").expect("deleted");
    assert!(h.has(&["Inside.md"]));
    assert_eq!(h.store.get(&n.id).expect("n").folder_id, None);
    assert!(!h.store.remove_vault(&h.id).expect("remove"), "the notes folder is never removed");
}

#[test]
fn a_note_moves_between_the_top_and_folders_and_from_the_notes_folder_into_another_vault() {
    let mut h = Home::new();
    let f = h.store.create_folder("F", None).expect("f");
    let n = h.store.create(note(Some("Move me"), "b")).expect("n");
    edit(&mut h.store, &n.id, refolder(Some(&f.id)));
    assert!(h.has(&["F", "Move me.md"]));
    edit(&mut h.store, &n.id, refolder(None));
    assert!(h.has(&["Move me.md"]));
    assert_eq!(h.store.get(&n.id).expect("n").folder_id, None);
    let other = temp("notes-home-other-");
    let v = add(&mut h.store, other.path());
    scan(&mut h.store, &v);
    let root = root_of(&h.store, &v);
    edit(&mut h.store, &n.id, refolder(Some(&root.id)));
    assert!(other.path().join("Move me.md").exists() && !h.has(&["Move me.md"]));
    assert_eq!(h.store.get(&n.id).expect("n").vault_id.as_deref(), Some(v.as_str()));
    expect_err(h.store.update(&n.id, refolder(None)), "EVAULT", "only move within its vault");
}

fn lock_json() -> Value {
    json!({ "notesLock": 1, "tags": ["sealed"], "lock": { "v": 1, "kdf": "scrypt", "N": 16384, "salt": "AA==", "iv": "AA==", "tag": "AA==", "ct": "AA==" } })
}

#[test]
fn a_scan_of_the_notes_folder_maps_its_top_to_no_folder_reads_mdlock_files_and_keeps_derived_titles_empty() {
    let mut h = Home::new();
    let n = h.store.create(note(None, "# Hello\nworld")).expect("n");
    fs::create_dir(h.at(&["Sub"])).expect("sub");
    fs::write(h.at(&["Sub", "Outside.md"]), "Written elsewhere\n").expect("outside");
    fs::write(h.at(&["Named.md"]), "A different first line\n").expect("named");
    fs::write(h.at(&["Copied.mdlock"]), lock_json().to_string()).expect("lock");
    let id = h.id.clone();
    scan(&mut h.store, &id);
    let sub = folder_named(&h.store, "Sub");
    assert_eq!((sub.parent_id.as_deref(), sub.vault_id.as_deref()), (None, Some(h.id.as_str())));
    let outside = by_path(&h.store, &h.at(&["Sub", "Outside.md"]));
    assert_eq!((outside.folder_id.as_deref(), outside.title.as_str()), (Some(sub.id.as_str()), "Outside"));
    assert_eq!(by_path(&h.store, &h.at(&["Named.md"])).title, "Named");
    assert_eq!(h.store.get(&n.id).expect("n").folder_id, None);
    let copied = by_path(&h.store, &h.at(&["Copied.mdlock"]));
    assert!(copied.lock.is_some() && copied.body.is_empty());
    assert_eq!((copied.title.as_str(), copied.tags.clone()), ("Copied", vec!["sealed".to_owned()]));
    assert_eq!(h.store.library.notes.len(), 4);
}

#[test]
fn trash_and_restore_keep_a_note_at_the_top_of_the_notes_folder() {
    let mut h = Home::new();
    let n = h.store.create(note(Some("Bin me"), "x")).expect("n");
    h.store.trash(&n.id).expect("trash");
    assert!(h.has(&[".trash", "Bin me.md"]) && !h.has(&["Bin me.md"]));
    h.store.restore(&n.id).expect("restore");
    assert!(h.has(&["Bin me.md"]));
    assert_eq!(h.store.get(&n.id).expect("n").folder_id, None);
}

#[test]
fn duplicating_a_note_in_the_notes_folder_gives_a_titled_copy() {
    let mut h = Home::new();
    let n = h.store.create(note(None, "Recipe\nflour")).expect("n");
    let copy = h.store.duplicate(&n.id).expect("duplicate").expect("found");
    assert_eq!(copy.title, "Recipe (copy)");
    assert!(h.has(&["Recipe (copy).md"]));
}

#[test]
fn an_explicit_retitle_to_a_shorter_name_works_and_names_read_back_as_before() {
    let mut h = Home::new();
    let report = h.store.create(note(Some("Report 2024"), "x")).expect("report");
    edit(&mut h.store, &report.id, retitle("Report"));
    assert!(h.has(&["Report.md"]) && !h.has(&["Report 2024.md"]));
    h.store.create(note(None, "Same first line")).expect("first");
    let second = h.store.create(note(None, "Same first line")).expect("second");
    let mut again = h.bench.open();
    scan(&mut again, &h.id);
    assert_eq!(again.get(&second.id).expect("second").title, "");
    assert_eq!(Path::new(again.get(&second.id).expect("second").file_path.as_deref().expect("path")).file_name().expect("name"), "Same first line 2.md");
    let plain = temp("notes-home-plain-");
    assert!(!again.add_vault(&json!({ "path": plain.path(), "home": true })).expect("vault").home, "a second notes folder cannot be made");
    assert_eq!(again.home_vault().expect("home").id, h.id);
}

#[test]
fn an_mdlock_file_in_an_ordinary_vault_is_not_a_note() {
    let mut h = Home::new();
    let other = temp("notes-home-plainvault-");
    fs::write(other.path().join("Stray.mdlock"), lock_json().to_string()).expect("stray");
    fs::write(other.path().join("Real.md"), "real").expect("real");
    let v = add(&mut h.store, other.path());
    scan(&mut h.store, &v);
    let names: Vec<String> = h
        .store
        .library
        .notes
        .iter()
        .filter(|n| n.vault_id.as_deref() == Some(v.as_str()))
        .map(|n| notes_core::vault_files::base_name(n.file_path.as_deref().expect("path")).to_owned())
        .collect();
    assert_eq!(names, ["Real.md"]);
}

#[test]
fn re_sending_a_title_that_collides_keeps_the_numbered_name_instead_of_moving_the_file_each_save() {
    let mut h = Home::new();
    h.store.create(note(Some("Plan"), "a")).expect("a");
    let b = h.store.create(note(Some("Plan"), "b")).expect("b");
    for body in ["b1", "b2", "b3"] {
        edit(&mut h.store, &b.id, NotePatch { title: Some("Plan".to_owned()), ..rebody(body) });
    }
    assert_eq!(h.file_name(&b.id), "Plan 2.md");
    assert!(!h.has(&["Plan 3.md"]));
}

#[test]
fn deleting_live_notes_forever_removes_their_files_so_the_next_scan_does_not_bring_them_back() {
    let mut h = Home::new();
    let plain = h.store.create(note(Some("Plain"), "x")).expect("plain");
    let tagged = h.store.create(NoteInput { tags: Some(Tags::List(vec!["t".to_owned()])), ..note(Some("Tagged"), "x") }).expect("tagged");
    let kept = h.store.create(note(Some("Kept"), "x")).expect("kept");
    assert!(h.store.destroy(&plain.id).expect("plain"));
    assert!(h.store.destroy(&tagged.id).expect("tagged"));
    assert!(!h.has(&["Plain.md"]) && !h.has(&["Tagged.md"]));
    assert!(h.has(&["Kept.md"]), "other notes keep their files");
    let id = h.id.clone();
    scan(&mut h.store, &id);
    assert_eq!(h.store.library.notes.iter().map(|n| n.id.clone()).collect::<Vec<_>>(), std::slice::from_ref(&kept.id));
    assert!(h.dir.path().read_dir().expect("dir").all(|e| !e.expect("entry").file_name().to_string_lossy().contains("notes-removed")), "no removal copies are left behind");
}

#[test]
fn deleting_a_note_forever_leaves_a_linked_file_outside_the_vaults_alone() {
    let mut h = Home::new();
    let outside = temp("notes-home-linked-");
    let file = outside.path().join("Linked.md");
    fs::write(&file, "mine\n").expect("linked");
    let linked = sanitize_note(&json!({ "id": "linked", "title": "Linked", "body": "mine\n", "filePath": file, "fileKind": "text" }), 0).expect("note");
    h.store.library.notes.push(Arc::new(linked));
    assert!(h.store.destroy("linked").expect("destroy"));
    assert_eq!(text(&file), "mine\n");
}

#[test]
fn deleting_a_live_note_forever_whose_file_is_already_gone_still_drops_it() {
    let mut h = Home::new();
    let n = h.store.create(note(Some("Gone"), "x")).expect("n");
    fs::remove_file(h.at(&["Gone.md"])).expect("rm");
    assert!(h.store.destroy(&n.id).expect("destroy"));
    assert!(h.store.get(&n.id).is_none());
}

struct Tagged {
    store: Store,
    bench: Bench,
    dir: TempDir,
    vault: String,
}

impl Tagged {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = temp("notes-vtags-vault-");
        for (name, body) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            fs::write(path, body).expect("file");
        }
        let bench = Bench::new();
        let mut store = bench.open();
        let vault = add(&mut store, dir.path());
        scan(&mut store, &vault);
        Self { store, bench, dir, vault }
    }

    fn named(&self, name: &str) -> Arc<Note> {
        self.store.library.notes.iter().find(|n| n.file_path.as_deref().is_some_and(|p| notes_core::vault_files::base_name(p) == name)).cloned().expect("note")
    }

    fn read(&self, name: &str) -> String {
        text(self.dir.path().join(name))
    }
}

#[test]
fn a_vault_scan_takes_markdown_tags_from_front_matter_and_inline_tags_and_other_text_files_have_none() {
    let t = Tagged::new(&[("a.md", "---\ntags: [Work, plans]\n---\nBody #idea\n"), ("b.txt", "---\ntags: [x]\n---\n"), ("sub/c.md", "Just #one tag\n")]);
    assert_eq!(t.named("a.md").tags, ["work", "plans", "idea"]);
    assert!(t.named("b.txt").tags.is_empty());
    assert_eq!(t.named("c.md").tags, ["one"]);
}

#[test]
fn editing_tags_of_a_vault_note_writes_them_into_its_front_matter_and_the_file_is_the_truth() {
    let mut t = Tagged::new(&[("a.md", "Body\n")]);
    let id = t.named("a.md").id.clone();
    edit(&mut t.store, &id, retag("red, blue"));
    assert_eq!(t.read("a.md"), "---\ntags:\n  - red\n  - blue\n---\nBody\n");
    assert_eq!(t.store.get(&id).expect("n").tags, ["red", "blue"]);
    edit(&mut t.store, &id, retag("blue"));
    assert_eq!(t.read("a.md"), "---\ntags:\n  - blue\n---\nBody\n");
    edit(&mut t.store, &id, retag(""));
    assert_eq!(t.read("a.md"), "Body\n");
    assert!(t.store.get(&id).expect("n").tags.is_empty());
}

#[test]
fn a_body_edit_derives_tags_from_the_text_and_an_unchanged_tags_field_does_not_touch_the_file() {
    let mut t = Tagged::new(&[("a.md", "---\ntags: [keep]\n---\nBody\n")]);
    let id = t.named("a.md").id.clone();
    edit(&mut t.store, &id, NotePatch { tags: Some("keep".into()), ..rebody("---\ntags: [keep, added]\n---\nBody #inline\n") });
    assert_eq!(t.read("a.md"), "---\ntags: [keep, added]\n---\nBody #inline\n");
    assert_eq!(t.store.get(&id).expect("n").tags, ["keep", "added", "inline"]);
    let mtime = fs::metadata(t.dir.path().join("a.md")).expect("meta").modified().expect("mtime");
    edit(&mut t.store, &id, retag("keep, added, inline"));
    assert_eq!(fs::metadata(t.dir.path().join("a.md")).expect("meta").modified().expect("mtime"), mtime);
}

#[test]
fn a_body_edit_and_a_tag_change_in_one_patch_both_land_in_the_file() {
    let mut t = Tagged::new(&[("a.md", "Old\n")]);
    let id = t.named("a.md").id.clone();
    edit(&mut t.store, &id, NotePatch { tags: Some("one".into()), ..rebody("New\n") });
    assert_eq!(t.read("a.md"), "---\ntags:\n  - one\n---\nNew\n");
}

#[test]
fn tags_of_a_non_markdown_vault_note_stay_in_the_app() {
    let mut t = Tagged::new(&[("a.txt", "plain\n")]);
    let id = t.named("a.txt").id.clone();
    edit(&mut t.store, &id, retag("x"));
    assert_eq!(t.read("a.txt"), "plain\n");
    assert_eq!(t.store.get(&id).expect("n").tags, ["x"]);
}

#[test]
fn a_new_vault_note_and_an_app_note_moved_into_a_vault_carry_their_tags_in_the_file() {
    let mut t = Tagged::new(&[]);
    let root = root_of(&t.store, &t.vault);
    let created = t.store.create_vault_note(&root.id, NoteInput { tags: Some(Tags::List(vec!["t1".to_owned()])), ..note(Some("New"), "Hi\n") }).expect("create");
    assert_eq!(t.read("New.md"), "---\ntags:\n  - t1\n---\nHi\n");
    assert_eq!(created.tags, ["t1"]);
    let app = t.store.create(NoteInput { tags: Some("inline, out".into()), ..note(Some("Moved"), "Text #inline\n") }).expect("app");
    let moved = edit(&mut t.store, &app.id, refolder(Some(&root.id)));
    assert_eq!(text(moved.file_path.as_deref().expect("path")), "---\ntags:\n  - out\n---\nText #inline\n");
    assert_eq!(moved.tags, ["out", "inline"]);
}

#[test]
fn a_targeted_rescan_after_an_outside_edit_picks_up_the_new_tags() {
    let mut t = Tagged::new(&[("a.md", "Body\n")]);
    let file = t.dir.path().join("a.md");
    fs::write(&file, "---\ntags: [outside]\n---\nBody\n").expect("edit");
    later(&file);
    let vault = t.vault.clone();
    t.store.scan_vault(&vault, &ScanOpts { allow_removals: true, paths: Some(vec!["a.md".to_owned()]) }).expect("scan").expect("vault");
    assert_eq!(t.named("a.md").tags, ["outside"]);
}

#[test]
fn loading_a_version_1_library_writes_app_side_tags_of_vault_notes_into_their_files_once() {
    let mut t = Tagged::new(&[("a.md", "---\ntags: [file]\n---\nBody\n"), ("b.txt", "plain\n")]);
    let (a, b) = (t.named("a.md").id.clone(), t.named("b.txt").id.clone());
    mutate(&mut t.store, &a, |n| n.tags = vec!["file".to_owned(), "app".to_owned()]);
    mutate(&mut t.store, &b, |n| n.tags = vec!["kept".to_owned()]);
    t.store.save().expect("save");
    let mut doc: Value = serde_json::from_str(&text(&t.store.file)).expect("json");
    doc["schemaVersion"] = json!(1);
    fs::write(&t.store.file, doc.to_string()).expect("v1");
    fs::remove_file(&t.store.journal_file).expect("journal");
    let again = t.bench.open();
    assert_eq!(t.read("a.md"), "---\ntags: [file, app]\n---\nBody\n");
    assert_eq!(again.get(&a).expect("a").tags, ["file", "app"]);
    assert_eq!(again.get(&b).expect("b").tags, ["kept"]);
    let saved: Value = serde_json::from_str(&text(&again.file)).expect("json");
    assert_eq!(saved["schemaVersion"], json!(2));
}

#[test]
fn a_failed_save_undoes_every_file_step_so_disk_and_library_still_agree() {
    let mut h = Home::new();
    let n = h.store.create(note(Some("Keep"), "before\n")).expect("n");
    let f = h.store.create_folder("Folder", None).expect("f");
    let snapshot = h.store.serialize();
    h.bench.fail_writes(true);
    h.store.create(note(Some("New"), "x")).expect_err("create");
    assert!(!h.has(&["New.md"]), "the new file is removed again");
    h.store.create_folder("Other", None).expect_err("folder");
    assert!(!h.has(&["Other"]), "the new directory is removed again");
    h.store.update(&n.id, rebody("after\n")).expect_err("body");
    assert_eq!(text(h.at(&["Keep.md"])), "before\n", "the old text is written back");
    h.store.update(&n.id, retitle("Renamed")).expect_err("title");
    assert!(h.has(&["Keep.md"]) && !h.has(&["Renamed.md"]));
    h.store.update(&n.id, refolder(Some(&f.id))).expect_err("move");
    assert!(h.has(&["Keep.md"]) && !h.has(&["Folder", "Keep.md"]));
    h.store.rename_folder(&f.id, "Renamed folder").expect_err("rename folder");
    assert!(h.has(&["Folder"]) && !h.has(&["Renamed folder"]));
    h.store.destroy(&n.id).expect_err("destroy");
    assert_eq!(text(h.at(&["Keep.md"])), "before\n", "a failed delete keeps the file");
    let inside = h.store.create(NoteInput { folder_id: Some(f.id.clone()), ..note(Some("Inside"), "i") });
    assert!(inside.is_err());
    h.store.delete_folder(&f.id).expect_err("delete folder");
    assert!(h.has(&["Folder"]), "the directory comes back");
    h.bench.fail_writes(false);
    assert_eq!(h.store.serialize()["notes"], snapshot["notes"]);
    assert_eq!(h.store.serialize()["folders"], snapshot["folders"]);
    assert!(h.dir.path().read_dir().expect("dir").all(|e| !e.expect("entry").file_name().to_string_lossy().contains("notes-removed")));
}

#[test]
fn a_note_file_that_cannot_be_written_leaves_the_library_unchanged() {
    let mut h = Home::new();
    h.bench.faults.file_writes.store(true, Ordering::SeqCst);
    h.store.create(note(Some("New"), "x")).expect_err("create");
    h.bench.faults.file_writes.store(false, Ordering::SeqCst);
    assert!(h.store.library.notes.is_empty());
    assert!(!h.has(&["New.md"]));
}

#[test]
fn a_note_file_write_that_fails_halfway_puts_the_old_text_back() {
    let mut h = Home::new();
    let n = h.store.create(note(Some("Keep"), "the original text of this note\n")).expect("n");
    h.bench.faults.partial_file_writes.store(true, Ordering::SeqCst);
    h.store.update(&n.id, rebody("a completely different and much longer body\n")).expect_err("body");
    assert_eq!(text(h.at(&["Keep.md"])), "the original text of this note\n");
    assert_eq!(h.store.get(&n.id).expect("note").body, "the original text of this note\n");
}

#[test]
fn a_note_file_that_cannot_be_read_before_an_edit_is_never_deleted_by_the_undo() {
    let mut h = Home::new();
    let n = h.store.create(note(Some("Keep"), "before\n")).expect("n");
    h.bench.faults.byte_reads.store(true, Ordering::SeqCst);
    h.bench.fail_writes(true);
    h.store.update(&n.id, rebody("after\n")).expect_err("body");
    h.bench.fail_writes(false);
    h.bench.faults.byte_reads.store(false, Ordering::SeqCst);
    assert_eq!(text(h.at(&["Keep.md"])), "before\n");
}

#[test]
fn a_failed_save_after_a_case_only_rename_gives_the_file_its_old_name_back() {
    let dir = temp("notes-vault-case-undo-");
    let p = dir.path();
    fs::write(p.join("plan.md"), "lower\n").expect("lower");
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, p);
    scan(&mut store, &v);
    let n = by_path(&store, &p.join("plan.md"));
    bench.fail_writes(true);
    store.update(&n.id, retitle("Plan")).expect_err("rename");
    bench.fail_writes(false);
    let names: Vec<String> = fs::read_dir(p).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["plan.md"]);
    assert_eq!(text(p.join("plan.md")), "lower\n");
}

fn case_sensitive(dir: &Path) -> bool {
    fs::write(dir.join("probe"), "").expect("probe");
    let sensitive = !dir.join("PROBE").exists();
    fs::remove_file(dir.join("probe")).expect("probe");
    sensitive
}

#[test]
fn a_case_only_rename_never_replaces_a_different_file_or_folder_of_that_name() {
    let dir = temp("notes-vault-case-");
    let p = dir.path();
    let sensitive = case_sensitive(p);
    fs::write(p.join("plan.md"), "lower\n").expect("lower");
    fs::create_dir(p.join("drafts")).expect("drafts");
    fs::write(p.join("drafts").join("one.md"), "one\n").expect("one");
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, p);
    scan(&mut store, &v);
    if sensitive {
        fs::write(p.join("Plan.md"), "upper\n").expect("upper");
        fs::create_dir(p.join("Drafts")).expect("Drafts");
    }
    let lower = by_path(&store, &p.join("plan.md"));
    edit(&mut store, &lower.id, retitle("Plan"));
    let drafts = folder_named(&store, "drafts");
    store.rename_folder(&drafts.id, "Drafts").expect("rename folder");
    if sensitive {
        assert_eq!(text(p.join("Plan.md")), "upper\n", "the other file keeps its text");
        assert_eq!(by_path(&store, &p.join("Plan 2.md")).id, lower.id);
        assert_eq!(text(p.join("Plan 2.md")), "lower\n");
        assert!(p.join("Drafts").is_dir(), "the other folder stays");
        assert!(p.join("Drafts 2").join("one.md").is_file(), "the renamed folder gets a number");
    } else {
        assert_eq!(by_path(&store, &p.join("Plan.md")).id, lower.id);
        assert_eq!(text(p.join("Plan.md")), "lower\n");
        let names: Vec<String> = fs::read_dir(p).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
        assert!(names.contains(&"Plan.md".to_owned()) && names.contains(&"Drafts".to_owned()), "both take the new case: {names:?}");
    }
}

#[test]
fn editing_a_file_keeps_its_byte_order_mark_and_windows_line_endings() {
    let dir = temp("notes-vault-eol-");
    fs::write(dir.path().join("crlf.md"), b"\xEF\xBB\xBFone\r\ntwo\r\n").expect("crlf");
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, dir.path());
    scan(&mut store, &v);
    let n = by_title(&store, "crlf");
    assert_eq!(n.body, "one\ntwo\n", "the note reads the text without the mark or carriage returns");
    edit(&mut store, &n.id, rebody("one\ntwo\nthree\n"));
    assert_eq!(fs::read(dir.path().join("crlf.md")).expect("bytes"), b"\xEF\xBB\xBFone\r\ntwo\r\nthree\r\n");
}

#[test]
fn a_targeted_scan_never_reaches_outside_the_vault() {
    let dir = make_vault_dir();
    let outside = temp("notes-vault-outside-");
    fs::write(outside.path().join("Secret.md"), "secret\n").expect("secret");
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, dir.path());
    scan(&mut store, &v);
    let escape = format!("..{}{}{}Secret.md", std::path::MAIN_SEPARATOR, outside.path().file_name().expect("name").to_string_lossy(), std::path::MAIN_SEPARATOR);
    let r = store.scan_vault(&v, &ScanOpts { allow_removals: true, paths: Some(vec![escape, s(outside.path().join("Secret.md"))]) }).expect("scan").expect("vault");
    assert_eq!((r.added, r.removed), (0, 0));
    assert!(!store.library.notes.iter().any(|n| n.title == "Secret"));
}

#[test]
fn a_targeted_scan_picks_up_a_new_file_and_a_removed_one_without_walking_the_tree() {
    let dir = make_vault_dir();
    let p = dir.path();
    let bench = Bench::new();
    let mut store = bench.open();
    let v = add(&mut store, p);
    scan(&mut store, &v);
    fs::write(p.join("Projects").join("Fresh.md"), "fresh\n").expect("fresh");
    fs::remove_file(p.join("Inbox.md")).expect("rm");
    let paths = Some(vec![s(Path::new("Projects").join("Fresh.md")), "Inbox.md".to_owned()]);
    let r = store.scan_vault(&v, &ScanOpts { allow_removals: true, paths }).expect("scan").expect("vault");
    assert_eq!((r.added, r.removed, r.notes), (1, 1, None));
    assert_eq!(by_title(&store, "Fresh").folder_id, Some(folder_named(&store, "Projects").id));
}

#[test]
fn refreshing_a_pdf_takes_its_time_from_disk_and_reports_a_change_without_reading_text() {
    let dir = make_vault_dir();
    let pdf = dir.path().join("a.pdf");
    fs::write(&pdf, "%PDF").expect("pdf");
    let bench = Bench::new();
    let mut store = bench.open();
    store.library.notes.push(Arc::new(sanitize_note(&json!({ "id": "pdf", "filePath": pdf, "fileKind": "pdf" }), 0).expect("note")));
    assert_eq!(store.refresh_file_note("pdf").expect("refresh"), (true, false), "notes-app counts every refresh of a file that is not text as a change");
    let refreshed = store.get("pdf").expect("pdf");
    assert_eq!((refreshed.body.as_str(), refreshed.file_kind.as_deref(), refreshed.file_mtime.is_some()), ("", Some("pdf"), true));
    assert_eq!(store.refresh_file_note("pdf").expect("again"), (false, false));
}

#[test]
fn a_rename_that_only_tidies_the_file_name_is_saved_so_a_restart_still_finds_the_file() {
    let mut h = Home::new();
    fs::write(h.at(&["spaced  out.md"]), "First line\n").expect("file");
    let id = h.id.clone();
    scan(&mut h.store, &id);
    let n = by_path(&h.store, &h.at(&["spaced  out.md"]));
    edit(&mut h.store, &n.id, NotePatch::default());
    assert!(h.has(&["spaced out.md"]) && !h.has(&["spaced  out.md"]), "the name follows the home naming rule");
    let again = h.bench.open();
    let back = again.get(&n.id).expect("note");
    assert!(Path::new(back.file_path.as_deref().expect("path")).is_file(), "the new path was saved");
    assert_eq!(back.title, "spaced  out");
}

#[test]
fn a_note_file_that_cannot_move_into_the_trash_stays_live_and_in_place() {
    let mut h = Home::new();
    let n = h.store.create(note(Some("Stay"), "x")).expect("n");
    h.bench.refuse_moves_to(Some(".trash"));
    let err = h.store.trash(&n.id).expect_err("refused");
    h.bench.refuse_moves_to(None);
    assert_eq!(err.code, "EPERM");
    assert!(!h.store.get(&n.id).expect("n").is_trashed());
    assert!(h.has(&["Stay.md"]) && !h.has(&[".trash", "Stay.md"]));
}

#[test]
fn restoring_a_file_note_marks_it_as_changed_now() {
    let mut h = Home::new();
    let n = h.store.create(note(Some("Back"), "x")).expect("n");
    h.store.trash(&n.id).expect("trash");
    h.bench.clock.tick(5000);
    let back = h.store.restore(&n.id).expect("restore").expect("found");
    assert_eq!(back.updated_at, n.updated_at + 5000);
}

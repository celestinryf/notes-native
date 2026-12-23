use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use notes_core::git::Git;
use notes_core::history::views::{
    CANNOT_BRING_BACK, ChangeKind, HISTORY_OFF, LOCKED, NOT_TEXT, TOO_LARGE, VersionChange, bring_back, brings_back, is_inside, library_versions, note_versions, safe_part,
    version_change,
};
use notes_core::history::{CommitResult, History, HistoryOptions, Hooks, VersionFile};
use notes_core::store::{ScanOpts, Store};
use notes_core::vault_files::MAX_TEXT_BYTES;
use notes_core::version_timing::uniform_timing;
use serde_json::json;
use tempfile::TempDir;

#[path = "support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

const T0: i64 = 1_700_000_000_000;

struct Lib {
    _data: TempDir,
    home: TempDir,
    store: Store,
    home_id: String,
    history: History,
    faults: Arc<Faults>,
    now: i64,
}

fn temp(prefix: &str) -> TempDir {
    tempfile::Builder::new().prefix(prefix).tempdir().expect("a temp dir")
}

fn lib() -> Lib {
    let data = temp("notes-views-data-");
    let home = temp("notes-views-home-");
    let faults = Arc::new(Faults::default());
    let mut store = Store::new(data.path()).with_clock(Arc::new(|| T0)).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults)))).load();
    let home_id = store.add_home_vault(&home.path().to_string_lossy()).expect("a home vault").id;
    let tree = home.path().to_path_buf();
    let hooks = Hooks { work_tree: Box::new(move || Some(tree.clone())), ..Hooks::default() };
    let mut history = History::new(data.path(), HistoryOptions { timing: uniform_timing(10), git: Git::find(), hooks, ..HistoryOptions::default() });
    history.configure(true, "");
    Lib { _data: data, home, store, home_id, history, faults, now: T0 }
}

impl Lib {
    fn at(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.home.path().to_path_buf(), |p, part| p.join(part))
    }

    fn put(&self, rel: &str, text: &str) {
        let file = self.at(rel);
        fs::create_dir_all(file.parent().expect("a folder")).expect("mkdir");
        fs::write(file, text).expect("write");
    }

    fn rescan(&mut self) {
        self.store.scan_vault(&self.home_id, &ScanOpts { allow_removals: true, paths: None }).expect("scan");
    }

    fn commit(&mut self) {
        self.rescan();
        self.now += 60_000;
        assert_eq!(self.history.commit(self.now, None), CommitResult::Committed);
    }

    fn id_of(&self, rel: &str) -> String {
        self.store.find_by_path(&self.at(rel).to_string_lossy()).map(|n| n.id.clone()).unwrap_or_else(|| panic!("{rel} is a note"))
    }

    fn removed_hash(&self, rel: &str) -> String {
        let versions = library_versions(&self.history, &self.store, None);
        versions.versions.iter().find(|v| v.changes.iter().any(|c| c.path == rel && c.kind == ChangeKind::Removed)).map(|v| v.hash.clone()).expect("the removal")
    }
}

fn change(store: &Store, status: char, path: &str) -> Option<VersionChange> {
    version_change(store, &VersionFile { status, path: path.to_owned() })
}

#[test]
fn each_change_kind_is_named_and_a_removed_note_can_come_back_while_its_path_is_free() {
    let mut l = lib();
    l.put("Plan.md", "plan one\n");
    l.commit();
    l.put("Plan.md", "plan two\n");
    l.commit();
    fs::rename(l.at("Plan.md"), l.at("Roadmap.md")).expect("rename");
    l.commit();
    fs::remove_file(l.at("Roadmap.md")).expect("remove");
    l.commit();
    let found = library_versions(&l.history, &l.store, None);
    let kinds: Vec<(&str, &str, bool)> = found.versions.iter().flat_map(|v| v.changes.iter().map(|c| (c.kind.name(), c.path.as_str(), c.can_bring_back))).collect();
    assert_eq!(kinds, [("removed", "Roadmap.md", true), ("renamed", "Roadmap.md", false), ("changed", "Plan.md", false), ("added", "Plan.md", false)]);
    assert!(!found.more);
    assert_eq!(found.versions[0].changes[0].title, "Roadmap");
    l.put("Roadmap.md", "taken again\n");
    assert!(!change(&l.store, 'D', "Roadmap.md").expect("a change").can_bring_back, "a taken path cannot come back");
}

#[test]
fn a_change_to_a_live_note_names_it_and_a_trashed_note_has_no_id() {
    let mut l = lib();
    l.put("Garden.md", "# Garden\nbeds\n");
    l.rescan();
    let id = l.id_of("Garden.md");
    let live = change(&l.store, 'M', "Garden.md").expect("a change");
    assert_eq!((live.title.as_str(), live.note_id.as_deref()), ("Garden", Some(id.as_str())));
    let linked = change(&l.store, 'M', &format!(".linked/{}/{id}/AGENTS.md", &id[..2])).expect("a linked change");
    assert_eq!((linked.note_id.as_deref(), linked.can_bring_back), (Some(id.as_str()), false));
    let unknown = change(&l.store, 'M', ".linked/ab/abcdef12/Notes about AI.md").expect("a linked change");
    assert_eq!((unknown.title.as_str(), unknown.note_id), ("Notes about AI", None));
    l.store.trash(&id).expect("trash");
    let trashed = change(&l.store, 'M', &format!(".linked/{}/{id}/AGENTS.md", &id[..2])).expect("a linked change");
    assert_eq!(trashed.note_id, None, "a trashed note is not offered to open");
}

#[test]
fn dot_paths_the_library_snapshot_and_pictures_are_left_out() {
    let l = lib();
    for path in [".obsidian/workspace.json", ".git/config", "notes.json", "attachments/ridge.png", "Photo.JPG"] {
        assert_eq!(change(&l.store, 'M', path), None, "{path}");
    }
    assert!(change(&l.store, 'M', "folder/notes.json").is_some(), "only the top notes.json is the snapshot");
}

#[test]
fn more_is_set_when_the_scan_finds_more_than_asked_for() {
    let mut l = lib();
    for i in 0..3 {
        l.put(&format!("N{i}.md"), &format!("note {i}\n"));
        l.commit();
    }
    let two = library_versions(&l.history, &l.store, Some(2.0));
    assert_eq!((two.versions.len(), two.more), (2, true));
    let all = library_versions(&l.history, &l.store, Some(3.0));
    assert_eq!((all.versions.len(), all.more), (3, false));
    let floor = library_versions(&l.history, &l.store, Some(0.0));
    assert_eq!(floor.versions.len(), 1, "the limit is at least 1");
}

#[test]
fn bring_back_writes_the_note_under_its_name_or_the_next_free_one_and_rescans() {
    let mut l = lib();
    l.put("Ideas/Compost.md", "brown and green\n");
    l.commit();
    fs::remove_file(l.at("Ideas/Compost.md")).expect("remove");
    fs::remove_dir(l.at("Ideas")).expect("remove the folder");
    l.commit();
    let hash = l.removed_hash("Ideas/Compost.md");
    let back = bring_back(&l.history, &mut l.store, &hash, "Ideas/Compost.md").expect("brought back").expect("a note id");
    assert_eq!(fs::read_to_string(l.at("Ideas/Compost.md")).expect("the file"), "brown and green\n");
    assert_eq!(l.id_of("Ideas/Compost.md"), back);
    l.put("Ideas/Compost.md", "edited since\n");
    let again = bring_back(&l.history, &mut l.store, &hash, "Ideas/Compost.md").expect("brought back again");
    assert_eq!(fs::read_to_string(l.at("Ideas/Compost (2).md")).expect("the next free name"), "brown and green\n");
    assert_eq!(again, Some(l.id_of("Ideas/Compost (2).md")));
    assert_eq!(fs::read_to_string(l.at("Ideas/Compost.md")).expect("the first copy"), "edited since\n", "an existing file is never written over");
}

#[test]
fn bring_back_refuses_unsafe_paths_bad_hashes_and_names_that_do_not_come_back() {
    let mut l = lib();
    let hash = "a".repeat(40);
    for rel in ["../out.md", "a/../../out.md", ".hidden/a.md", ".a.md", "con.md", "a:b.md", "trail.md ", "dir./a.md", "", "photo.png"] {
        assert_eq!(bring_back(&l.history, &mut l.store, &hash, rel), Err(CANNOT_BRING_BACK.to_owned()), "{rel:?}");
    }
    for bad in ["abc", &"A".repeat(40), &"a".repeat(41)] {
        assert_eq!(bring_back(&l.history, &mut l.store, bad, "a.md"), Err(CANNOT_BRING_BACK.to_owned()), "{bad}");
    }
    assert!(safe_part("Plan.md") && !safe_part("..") && !safe_part("a\u{1}b") && !safe_part("LPT1.txt"));
    assert!(brings_back("Note.MD") && brings_back("Sealed.mdlock") && !brings_back("photo.png"));
    assert!(
        is_inside(Path::new("/home/a/b.md"), Path::new("/home/a"))
            && !is_inside(Path::new("/home/b.md"), Path::new("/home/a"))
            && !is_inside(Path::new("//server/a"), Path::new("//server"))
    );
}

#[test]
fn bring_back_refuses_a_blob_over_the_cap_and_a_binary_blob() {
    let mut l = lib();
    l.put("Big.md", &"x".repeat(MAX_TEXT_BYTES as usize + 1));
    fs::write(l.at("Bin.md"), [0x68u8, 0x69, 0x00, 0x21]).expect("binary");
    fs::write(l.at("Latin.md"), [0x63u8, 0x61, 0x66, 0xe9]).expect("not utf-8");
    l.commit();
    for rel in ["Big.md", "Bin.md", "Latin.md"] {
        fs::remove_file(l.at(rel)).expect("remove");
    }
    l.commit();
    let hash = l.removed_hash("Big.md");
    assert_eq!(bring_back(&l.history, &mut l.store, &hash, "Big.md"), Err(TOO_LARGE.to_owned()));
    assert_eq!(bring_back(&l.history, &mut l.store, &hash, "Bin.md"), Err(NOT_TEXT.to_owned()));
    assert_eq!(bring_back(&l.history, &mut l.store, &hash, "Latin.md"), Err(NOT_TEXT.to_owned()));
    assert!(!l.at("Bin.md").exists() && !l.at("Latin.md").exists() && !l.at("Big.md").exists());
}

#[test]
fn a_write_that_fails_leaves_no_file_and_says_why() {
    let mut l = lib();
    l.put("Seeds.md", "tomato\n");
    l.commit();
    fs::remove_file(l.at("Seeds.md")).expect("remove");
    l.commit();
    let hash = l.removed_hash("Seeds.md");
    l.faults.file_writes.store(true, Ordering::SeqCst);
    let failed = bring_back(&l.history, &mut l.store, &hash, "Seeds.md").expect_err("the write fails");
    assert!(failed.starts_with("Could not write the note back: "), "{failed}");
    assert!(!l.at("Seeds.md").exists());
}

#[cfg(unix)]
#[test]
fn bring_back_refuses_a_folder_that_leads_out_of_the_notes_folder_through_a_link() {
    let mut l = lib();
    l.put("Out/Plan.md", "plan\n");
    l.commit();
    fs::remove_file(l.at("Out/Plan.md")).expect("remove");
    fs::remove_dir(l.at("Out")).expect("remove the folder");
    l.commit();
    let hash = l.removed_hash("Out/Plan.md");
    let elsewhere = temp("notes-views-elsewhere-");
    std::os::unix::fs::symlink(elsewhere.path(), l.at("Out")).expect("a folder link");
    assert_eq!(bring_back(&l.history, &mut l.store, &hash, "Out/Plan.md"), Err(CANNOT_BRING_BACK.to_owned()));
    assert!(fs::read_dir(elsewhere.path()).expect("the outside folder").next().is_none(), "nothing is written outside");
}

#[test]
fn note_versions_follow_renames_until_the_body_goes_empty_and_drop_repeats() {
    let mut l = lib();
    l.put("Draft.md", "\u{feff}first\r\n");
    l.commit();
    l.put("Draft.md", "second\n");
    l.commit();
    l.put("Draft.md", "second\n");
    fs::rename(l.at("Draft.md"), l.at("Final.md")).expect("rename");
    l.commit();
    l.put("Final.md", "third\n");
    l.commit();
    let id = l.id_of("Final.md");
    let found = note_versions(&l.history, &l.store, &id, None).expect("versions");
    let bodies: Vec<&str> = found.versions.iter().map(|v| v.body.as_str()).collect();
    assert_eq!(bodies, ["third\n", "second\n", "first\n"], "the rename is followed, the repeat dropped, the BOM and CRLF gone");
    assert_eq!(found.current, "third\n");
    assert!(!found.kept_out);
    assert_eq!(note_versions(&l.history, &l.store, &id, Some(1)).expect("versions").versions.len(), 1);

    l.put("Old.md", "kept\n");
    l.commit();
    l.put("Old.md", "");
    l.commit();
    fs::rename(l.at("Old.md"), l.at("New.md")).expect("rename");
    l.commit();
    l.put("New.md", "new start\n");
    l.commit();
    let fresh = l.id_of("New.md");
    let found = note_versions(&l.history, &l.store, &fresh, None).expect("versions");
    let bodies: Vec<&str> = found.versions.iter().map(|v| v.body.as_str()).collect();
    assert_eq!(bodies, ["new start\n", ""], "the history stops at the rename into an empty body");
}

#[test]
fn note_versions_refuse_a_locked_note_and_history_that_is_off() {
    let mut l = lib();
    let plain = l.store.create(notes_core::store::NoteInput { title: Some("Plain".to_owned()), body: Some("x".to_owned()), ..Default::default() }).expect("a note");
    assert_eq!(note_versions(&l.history, &l.store, "nope", None), Err("Note not found".to_owned()));
    l.store.set_settings(&json!({ "gitEnabled": false })).expect("history off");
    assert_eq!(note_versions(&l.history, &l.store, &plain.id, None), Err(HISTORY_OFF.to_owned()));
    l.store.set_settings(&json!({ "gitEnabled": true })).expect("history on");
    assert!(note_versions(&l.history, &l.store, &plain.id, None).is_ok());
    let sealed_dir = temp("notes-views-sealed-");
    let library = json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [
        { "id": "sealed", "title": "Sealed", "body": "", "tags": [], "folderId": null, "pinned": false, "createdAt": T0, "updatedAt": T0, "lock": { "salt": "s", "iv": "i", "tag": "t", "ct": "c" } }
    ] });
    fs::write(sealed_dir.path().join("notes.json"), library.to_string()).expect("write");
    let locked = Store::new(sealed_dir.path()).with_clock(Arc::new(|| T0)).load();
    assert_eq!(note_versions(&l.history, &locked, "sealed", None), Err(LOCKED.to_owned()));
}

#[test]
fn note_versions_read_library_snapshots_and_skip_one_that_shows_the_note_locked() {
    let mut l = lib();
    let note = l.store.create(notes_core::store::NoteInput { title: Some("Loose".to_owned()), body: Some("now".to_owned()), ..Default::default() }).expect("a note");
    let library = temp("notes-views-library-");
    let mut snapshots = History::new(library.path(), HistoryOptions { timing: uniform_timing(10), git: Git::find(), ..HistoryOptions::default() });
    snapshots.configure(true, "");
    let snapshot = |body: &str, lock: serde_json::Value| json!({ "notes": [{ "id": note.id, "title": "Loose then", "body": body, "lock": lock }] }).to_string();
    fs::write(library.path().join("notes.json"), snapshot("from a snapshot", serde_json::Value::Null)).expect("write");
    assert_eq!(snapshots.commit(T0 + 60_000, None), CommitResult::Committed);
    fs::write(library.path().join("notes.json"), snapshot("sealed then", json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" }))).expect("write");
    assert_eq!(snapshots.commit(T0 + 120_000, None), CommitResult::Committed);
    let found = note_versions(&snapshots, &l.store, &note.id, None).expect("versions");
    let seen: Vec<(&str, &str)> = found.versions.iter().map(|v| (v.title.as_str(), v.body.as_str())).collect();
    assert_eq!(seen, [("Loose then", "from a snapshot")]);
}

#[cfg(windows)]
#[test]
fn a_folder_on_a_network_share_is_not_inside_the_notes_folder() {
    assert!(!is_inside(Path::new("\\\\?\\UNC\\server\\share\\Notes\\a.md"), Path::new("\\\\?\\UNC\\server\\share\\Notes")), "a folder on a network share is refused");
}

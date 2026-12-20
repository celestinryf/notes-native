use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use notes_core::model::Sticky;
use notes_core::store::{MoveReport, NoteInput, NotePatch, Renamed, RenamedKind, Store};
use notes_core::vault_files::{MOVING_MARKER, lock_file_text, read_lock_file};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::library::Bench;
use super::{expect_err, lock_json, s, temp, text};

const DAY: i64 = 24 * 60 * 60 * 1000;
const JAN_1_2026: i64 = 1_767_225_600_000;
const TODO_TEXT: &str = "---\ntags:\n  - work\n---\n- one\n- see [the plan](../The%20plan.md)\n- and [rules](note://bbbbbbbb-0000-4000-8000-000000000002)\n";

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).expect("read dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn set_mtime(path: &Path, ms: i64) {
    let at = UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).expect("a time after 1970"));
    fs::OpenOptions::new().write(true).open(path).expect("open").set_modified(at).expect("set mtime");
}

fn mtime_ms(path: &Path) -> i64 {
    let since = fs::metadata(path).expect("stat").modified().expect("mtime").duration_since(UNIX_EPOCH).expect("after 1970");
    i64::try_from(since.as_millis()).expect("ms")
}

fn write_library(bench: &Bench, doc: &Value) {
    fs::write(bench.dir.path().join("notes.json"), doc.to_string()).expect("write notes.json");
}

struct Legacy {
    bench: Bench,
    linked_file: PathBuf,
    _linked_dir: TempDir,
}

fn legacy_library() -> Legacy {
    let bench = Bench::new();
    let linked_dir = temp("notes-move-linked-");
    let linked_file = linked_dir.path().join("AGENTS.md");
    fs::write(&linked_file, "agent rules\n").expect("linked file");
    let t0 = JAN_1_2026;
    let folders = json!([
        { "id": "f-tennis", "name": "Tennis: Tennis", "parentId": null, "createdAt": t0 },
        { "id": "f-sub", "name": "Sub", "parentId": "f-tennis", "createdAt": t0, "book": true, "pageOrder": ["n-page2", "n-page1"] },
        { "id": "f-agent", "name": "Agent files", "parentId": null, "createdAt": t0 },
    ]);
    let notes = json!([
        { "id": "n-todo", "title": "TODO", "body": "- one\n- see [the plan](note://aaaaaaaa-0000-4000-8000-000000000001)\n- and [rules](note://bbbbbbbb-0000-4000-8000-000000000002)\n", "tags": ["work"], "folderId": "f-tennis", "pinned": true, "createdAt": t0, "updatedAt": t0 + DAY, "remindAt": t0 + 9 * DAY },
        { "id": "aaaaaaaa-0000-4000-8000-000000000001", "title": "", "body": "# The plan\nsteps", "tags": [], "folderId": null, "createdAt": t0, "updatedAt": t0 + 2 * DAY, "sticky": { "x": 10, "y": 20, "w": 300, "h": 200, "color": "leaf", "onTop": true } },
        { "id": "n-page1", "title": "Page one", "body": "p1", "tags": [], "folderId": "f-sub", "createdAt": t0, "updatedAt": t0 },
        { "id": "n-page2", "title": "Page two", "body": "p2", "tags": [], "folderId": "f-sub", "createdAt": t0, "updatedAt": t0 },
        { "id": "n-bin", "title": "Old idea", "body": "binned", "tags": [], "folderId": "f-tennis", "createdAt": t0, "updatedAt": t0, "trashedAt": t0 + DAY },
        { "id": "n-dup", "title": "TODO", "body": "second todo at the top", "tags": [], "folderId": null, "createdAt": t0, "updatedAt": t0 },
        { "id": "bbbbbbbb-0000-4000-8000-000000000002", "title": "AGENTS.md", "body": "agent rules\n", "tags": ["agent"], "folderId": "f-agent", "filePath": s(&linked_file), "fileKind": "text", "fileMtime": mtime_ms(&linked_file), "createdAt": t0, "updatedAt": t0 },
    ]);
    write_library(&bench, &json!({ "schemaVersion": 2, "settings": { "lastFolderId": "f-tennis" }, "folders": folders, "notes": notes, "vaults": [] }));
    Legacy { bench, linked_file, _linked_dir: linked_dir }
}

fn home_dir(prefix: &str) -> (TempDir, PathBuf) {
    let parent = temp(prefix);
    let dir = parent.path().join("Notes");
    (parent, dir)
}

fn moved(store: &mut Store, dir: &Path) -> MoveReport {
    store.move_into_home(&s(dir)).expect("move into the notes folder")
}

#[test]
fn moving_the_library_writes_every_app_note_and_folder_as_files_keeps_ids_dates_tags_and_per_device_state() {
    let legacy = legacy_library();
    let mut store = legacy.bench.open();
    let (_parent, dir) = home_dir("notes-move-home-");
    let report = moved(&mut store, &dir);
    let read = |parts: &[&str]| text(parts.iter().fold(dir.clone(), |p, part| p.join(part)));
    assert_eq!(report.notes, 6);
    assert_eq!(report.folders, 3);
    assert_eq!(report.renamed, [Renamed { kind: RenamedKind::Folder, from: "Tennis: Tennis".to_owned(), to: "Tennis Tennis".to_owned() }]);
    assert_eq!(read(&["Tennis Tennis", "TODO.md"]), TODO_TEXT);
    assert_eq!(report.links, 1);
    assert_eq!(read(&["The plan.md"]), "# The plan\nsteps");
    assert_eq!(read(&["TODO.md"]), "second todo at the top");
    assert!(dir.join("Tennis Tennis").join("Sub").join("Page one.md").exists());
    assert_eq!(read(&[".trash", "Old idea.md"]), "binned");
    assert_eq!(text(&legacy.linked_file), "agent rules\n", "linked files are not touched");
    assert!(dir.join("Agent files").exists());
    assert!(!dir.join(MOVING_MARKER).exists());

    let home_id = store.home_vault().expect("home vault").id.clone();
    let todo = store.get("n-todo").expect("todo").clone();
    assert_eq!(todo.vault_id.as_deref(), Some(home_id.as_str()));
    assert_eq!(todo.title, "TODO");
    assert_eq!(todo.tags, ["work"]);
    assert!(todo.pinned);
    assert_eq!(todo.remind_at, Some(JAN_1_2026 + 9 * DAY));
    assert_eq!(todo.updated_at, JAN_1_2026 + DAY);
    let file_ms = mtime_ms(Path::new(todo.file_path.as_deref().expect("todo file")));
    assert_eq!((file_ms as f64 / 1000.0).round(), (todo.updated_at as f64 / 1000.0).round(), "the file keeps the note's modified time");
    let plan = store.get("aaaaaaaa-0000-4000-8000-000000000001").expect("plan").clone();
    assert_eq!(plan.title, "");
    assert_eq!(plan.sticky, Some(Sticky { x: Some(10), y: Some(20), w: 300, h: 200, color: "leaf".to_owned(), on_top: true }));
    assert_eq!(store.get("n-bin").expect("bin").trashed_from.as_deref(), Some(s(dir.join("Tennis Tennis").join("Old idea.md")).as_str()));
    let linked = store.get("bbbbbbbb-0000-4000-8000-000000000002").expect("linked");
    assert_eq!(linked.file_path.as_deref(), Some(s(&legacy.linked_file).as_str()));
    assert_eq!(linked.folder_id.as_deref(), Some("f-agent"));
    let sub = store.get_folder("f-sub").expect("sub");
    assert_eq!(sub.parent_id.as_deref(), Some("f-tennis"));
    assert!(sub.book);
    assert_eq!(sub.page_order, ["n-page2", "n-page1"]);
    assert_eq!(store.settings().last_folder_id.as_deref(), Some("f-tennis"));
    assert_eq!(store.folder_tree().iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Agent files", "Tennis Tennis"]);

    let mut again = legacy.bench.open();
    assert_eq!(again.home_vault().expect("home vault").path, s(&dir));
    let ids = |st: &Store| {
        let mut ids: Vec<String> = st.library.notes.iter().map(|n| n.id.clone()).collect();
        ids.sort();
        ids
    };
    assert_eq!(ids(&again), ids(&store));
    assert!(again.library.notes.iter().all(|n| n.file_path.is_some()), "every note is a file now");
    again.restore("n-bin").expect("restore").expect("found");
    assert!(dir.join("Tennis Tennis").join("Old idea.md").exists());
}

#[test]
fn a_locked_app_note_moves_as_an_mdlock_file_with_no_plaintext() {
    let bench = Bench::new();
    write_library(
        &bench,
        &json!({ "schemaVersion": 2, "settings": {}, "folders": [], "vaults": [], "notes": [{ "id": "l", "title": "", "body": "top secret words", "tags": ["private"], "lock": lock_json()["lock"] }] }),
    );
    let mut store = bench.open();
    let (_parent, dir) = home_dir("notes-move-lockhome-");
    moved(&mut store, &dir);
    assert_eq!(names_in(&dir), ["Locked note.mdlock"]);
    let written = text(dir.join("Locked note.mdlock"));
    assert!(!written.contains("secret"));
    let note = store.get("l").expect("locked note");
    let note_lock = note.lock.clone().expect("still locked");
    assert_eq!(written, lock_file_text(&note_lock, &["private".to_owned()]));
    assert_eq!(read_lock_file(&written), Some((note_lock, vec!["private".to_owned()])));
    assert_eq!(note.body, "");
    assert_eq!(note.file_path.as_deref(), Some(s(dir.join("Locked note.mdlock")).as_str()));
    let again = bench.open();
    assert!(again.get("l").expect("locked note").lock.is_some(), "it opens locked from its file");
}

#[test]
fn a_failed_move_leaves_no_files_behind_and_the_library_as_it_was() {
    let legacy = legacy_library();
    let mut store = legacy.bench.open();
    let (_parent, dir) = home_dir("notes-move-fail-");
    let library = legacy.bench.dir.path().join("notes.json");
    let before = text(&library);
    *legacy.bench.faults.new_files_before_failure.lock().expect("faults") = Some(2);
    expect_err(store.move_into_home(&s(&dir)), "EPERM", "locked");
    assert!(store.home_vault().is_none());
    assert_eq!(store.library.notes.iter().filter(|n| n.file_path.is_none()).count(), 6, "the notes are still app notes");
    assert_eq!(names_in(&dir), Vec::<String>::new(), "every written file and folder is removed");
    assert!(!text(&library).is_empty());
    let notes_in = |t: &str| serde_json::from_str::<Value>(t).expect("json")["notes"].as_array().expect("notes").len();
    assert_eq!(notes_in(&text(&library)), notes_in(&before));
}

#[test]
fn an_unfinished_move_is_cleaned_up_and_done_again_in_the_same_folder() {
    let legacy = legacy_library();
    let mut store = legacy.bench.open();
    let (parent, dir) = home_dir("notes-move-crash-");
    fs::create_dir_all(dir.join("Tennis Tennis")).expect("dirs");
    let at = JAN_1_2026 + DAY;
    let half = dir.join("Tennis Tennis").join("TODO.md");
    fs::write(&half, "half written").expect("half");
    set_mtime(&half, at);
    fs::write(dir.join("Mine.md"), "a file the move did not write").expect("mine");
    fs::write(dir.join("Edited since.md"), "listed, but changed after the crash").expect("edited");
    let outside = parent.path().join("outside.md");
    fs::write(&outside, "outside the notes folder").expect("outside");
    set_mtime(&outside, at);
    let marker = json!({ "files": [{ "rel": "Tennis Tennis/TODO.md", "at": at }, { "rel": "Edited since.md", "at": at }, { "rel": "../outside.md", "at": at }, "The plan.md"], "dirs": ["Tennis Tennis"] });
    fs::write(dir.join(MOVING_MARKER), marker.to_string()).expect("marker");
    moved(&mut store, &dir);
    assert_eq!(text(&half), TODO_TEXT, "written again, not as TODO 2");
    assert!(!dir.join("Tennis Tennis 2").exists());
    assert_eq!(text(dir.join("Mine.md")), "a file the move did not write");
    assert_eq!(text(dir.join("Edited since.md")), "listed, but changed after the crash", "a listed file edited since is kept");
    assert_eq!(text(&outside), "outside the notes folder", "a listed file outside the notes folder is never removed");
}

#[test]
fn the_move_keeps_titles_windows_cannot_hold_as_file_names_and_leaves_links_in_code_and_images_alone() {
    let bench = Bench::new();
    let id = "cccccccc-0000-4000-8000-000000000003";
    let long = "A title that goes on for far longer than eighty characters, so the file name has to be cut short: END";
    let other_body = format!("Link [ok](note://{id}), code `[c](note://{id})`, image ![i](note://{id})\n```\n[f](note://{id})\n```\n");
    let notes = json!([
        { "id": id, "title": "Plan: v2?", "body": "target", "tags": [], "folderId": null, "createdAt": 1, "updatedAt": 1 },
        { "id": "dddddddd-0000-4000-8000-000000000004", "title": long, "body": other_body, "tags": [], "folderId": null, "createdAt": 1, "updatedAt": 1 },
    ]);
    write_library(&bench, &json!({ "schemaVersion": 2, "settings": {}, "folders": [], "notes": notes, "vaults": [] }));
    let mut store = bench.open();
    let (_parent, dir) = home_dir("notes-move-titleshome-");
    let report = moved(&mut store, &dir);
    assert_eq!(report.renamed, []);
    assert_eq!(store.get(id).expect("plan").title, "Plan: v2?");
    let file_name = |st: &Store, id: &str| Path::new(st.get(id).expect("note").file_path.as_deref().expect("file")).file_name().expect("name").to_string_lossy().into_owned();
    assert_eq!(file_name(&store, id), "Plan v2.md");
    let other = store.get("dddddddd-0000-4000-8000-000000000004").expect("other");
    assert_eq!(other.title, long);
    assert_eq!(other.body, format!("Link [ok](Plan%20v2.md), code `[c](note://{id})`, image ![i](note://{id})\n```\n[f](note://{id})\n```\n"));
    let patch = NotePatch { title: Some("Plan: v2?".to_owned()), body: Some("target, edited".to_owned()), ..NotePatch::default() };
    store.update(id, patch).expect("update").expect("found");
    assert_eq!(store.get(id).expect("plan").title, "Plan: v2?", "an edit keeps the title");
    assert_eq!(file_name(&store, id), "Plan v2.md");
}

#[test]
fn moving_twice_is_refused_and_new_notes_after_the_move_are_files() {
    let legacy = legacy_library();
    let mut store = legacy.bench.open();
    let (_parent, dir) = home_dir("notes-move-twice-");
    moved(&mut store, &dir);
    expect_err(store.move_into_home(&s(&dir)), "EEXIST", "already");
    let n = store.create(NoteInput { body: Some("After the move".to_owned()), ..NoteInput::default() }).expect("create");
    assert!(dir.join("After the move.md").exists());
    assert_eq!(n.folder_id, None);
}

#[test]
fn a_failed_save_after_the_move_leaves_every_file_where_it_started() {
    let legacy = legacy_library();
    let mut store = legacy.bench.open();
    let (_parent, dir) = home_dir("notes-move-savefail-");
    let library = legacy.bench.dir.path().join("notes.json");
    let before = text(&library);
    let rows_before = store.serialize()["notes"].clone();
    legacy.bench.fail_writes(true);
    expect_err(store.move_into_home(&s(&dir)), "EPERM", "locked");
    assert_eq!(names_in(&dir), Vec::<String>::new(), "every note file, folder and the marker are gone");
    assert!(store.home_vault().is_none());
    assert_eq!(store.serialize()["notes"], rows_before, "the notes are the app notes they were");
    assert_eq!(text(&library), before);
    assert_eq!(text(&legacy.linked_file), "agent rules\n");
    legacy.bench.fail_writes(false);
    moved(&mut store, &dir);
    assert_eq!(text(dir.join("Tennis Tennis").join("TODO.md")), TODO_TEXT, "a later move takes the same names");
    assert!(!dir.join("TODO 2.md").exists());
}

#[test]
fn the_move_is_refused_while_saving_is_paused_and_when_the_folder_overlaps_a_vault() {
    let legacy = legacy_library();
    let mut store = legacy.bench.open();
    let (parent, dir) = home_dir("notes-move-refused-");
    store.save_blocked = Some("paused for the test");
    expect_err(store.move_into_home(&s(&dir)), "ESAVEBLOCKED", "paused for the test");
    assert!(!dir.exists(), "nothing is written while saving is paused");
    store.save_blocked = None;
    let inner = dir.join("Inner");
    fs::create_dir_all(&inner).expect("inner");
    store.add_vault(&json!({ "path": inner, "name": "Inner" })).expect("vault");
    let err = store.move_into_home(&s(&dir)).expect_err("overlap");
    assert_eq!((err.code, err.message.as_str()), ("EOVERLAP", "The notes folder overlaps the vault \"Inner\"."));
    assert_eq!(names_in(&dir), ["Inner"]);
    assert_eq!(names_in(parent.path()), ["Notes"]);
}

#[test]
fn folders_with_names_the_scan_skips_are_renamed_and_two_notes_with_one_title_get_numbered_files() {
    let bench = Bench::new();
    let folders = json!([{ "id": "dot", "name": ".hidden" }, { "id": "mods", "name": "node_modules" }]);
    let notes = json!([
        { "id": "a", "title": "Same", "body": "first", "folderId": "dot" },
        { "id": "b", "title": "Same", "body": "second", "folderId": "dot" },
        { "id": "c", "title": "", "body": "", "folderId": "mods" },
    ]);
    write_library(&bench, &json!({ "schemaVersion": 2, "settings": {}, "folders": folders, "notes": notes, "vaults": [] }));
    let mut store = bench.open();
    let (_parent, dir) = home_dir("notes-move-names-");
    let report = moved(&mut store, &dir);
    let renamed = |from: &str, to: &str| Renamed { kind: RenamedKind::Folder, from: from.to_owned(), to: to.to_owned() };
    assert_eq!(report.renamed, [renamed(".hidden", "Folder hidden"), renamed("node_modules", "Folder node_modules")]);
    assert_eq!(names_in(&dir.join("Folder hidden")), ["Same 2.md", "Same.md"]);
    assert_eq!(text(dir.join("Folder hidden").join("Same 2.md")), "second");
    assert_eq!(names_in(&dir.join("Folder node_modules")), ["Untitled.md"]);
    assert_eq!(store.get_folder("dot").expect("dot").name, "Folder hidden");
}

#[test]
fn links_relink_whatever_the_case_of_the_id_or_a_trailing_slash_but_not_to_locked_or_binned_notes() {
    let bench = Bench::new();
    let live = "aaaaaaaa-0000-4000-8000-00000000000a";
    let locked = "bbbbbbbb-0000-4000-8000-00000000000b";
    let binned = "cccccccc-0000-4000-8000-00000000000c";
    let body = format!("[up](note://{}/) [locked](note://{locked}) [binned](note://{binned}) [gone](note://dddddddd-0000)", live.to_uppercase());
    let notes = json!([
        { "id": live, "title": "Live (one)", "body": "live" },
        { "id": locked, "title": "Locked", "body": "", "lock": lock_json()["lock"] },
        { "id": binned, "title": "Binned", "body": "binned", "trashedAt": 5 },
        { "id": "links", "title": "Links", "body": body, "folderId": "deep" },
    ]);
    write_library(&bench, &json!({ "schemaVersion": 2, "settings": {}, "folders": [{ "id": "deep", "name": "Deep" }], "notes": notes, "vaults": [] }));
    let mut store = bench.open();
    let (_parent, dir) = home_dir("notes-move-links-");
    let report = moved(&mut store, &dir);
    assert_eq!(report.links, 1);
    assert_eq!(text(dir.join("Deep").join("Links.md")), format!("[up](../Live%20%28one%29.md) [locked](note://{locked}) [binned](note://{binned}) [gone](note://dddddddd-0000)"));
}

#[test]
fn a_marker_that_is_not_a_record_is_written_over_and_removed_after_the_move() {
    let legacy = legacy_library();
    let mut store = legacy.bench.open();
    let (_parent, dir) = home_dir("notes-move-garbage-");
    fs::create_dir_all(&dir).expect("dir");
    fs::write(dir.join(MOVING_MARKER), "[1, 2").expect("marker");
    moved(&mut store, &dir);
    assert!(!dir.join(MOVING_MARKER).exists());
    assert_eq!(text(dir.join("TODO.md")), "second todo at the top");
}

#[test]
fn a_note_file_keeps_the_note_modified_time_to_the_millisecond() {
    let legacy = legacy_library();
    let mut store = legacy.bench.open();
    let (_parent, dir) = home_dir("notes-move-mtime-");
    moved(&mut store, &dir);
    let page = store.get("n-page1").expect("page");
    let on_disk = mtime_ms(Path::new(page.file_path.as_deref().expect("file")));
    assert_eq!(on_disk, JAN_1_2026);
    assert_eq!(page.file_mtime, Some(on_disk as f64));
}

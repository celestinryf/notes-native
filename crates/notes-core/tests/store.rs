use std::fs;
use std::sync::Arc;

use notes_core::model::{Note, Settings, TexOptions, sanitize_settings};
use notes_core::sorting::SortKey;
use notes_core::store::{Counts, DeletedFolder, ListOpts, NoteInput, NotePatch, OutlineRow, Store, TagCount, Tags};
use serde_json::{Value, json};

#[path = "support/library.rs"]
mod library;
use library::Bench;

fn note(title: &str) -> NoteInput {
    NoteInput { title: Some(title.to_owned()), ..NoteInput::default() }
}

fn written(title: &str, body: &str, tags: impl Into<Tags>) -> NoteInput {
    NoteInput { title: Some(title.to_owned()), body: Some(body.to_owned()), tags: Some(tags.into()), ..NoteInput::default() }
}

fn ids(notes: &[Arc<Note>]) -> Vec<String> {
    notes.iter().map(|n| n.id.clone()).collect()
}

fn titles(notes: &[Arc<Note>]) -> Vec<String> {
    notes.iter().map(|n| n.title.clone()).collect()
}

fn all(store: &Store) -> Vec<Arc<Note>> {
    store.list(&ListOpts::default(), None)
}

fn in_folder(folder_id: Option<&str>) -> ListOpts {
    ListOpts { folder_id: Some(folder_id.map(str::to_owned)), ..ListOpts::default() }
}

fn backups(store: &Store) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(&store.backup_dir).expect("backups").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn write_library(dir: &std::path::Path, doc: &Value) {
    fs::write(dir.join("notes.json"), doc.to_string()).expect("write notes.json");
}

#[test]
fn starts_empty_with_default_settings_and_creates_the_data_file_on_first_save() {
    let bench = Bench::new();
    let mut store = bench.open();
    assert!(all(&store).is_empty());
    assert_eq!(store.settings(), &Settings::default());
    assert!(!store.file.exists());
    store.save().expect("save");
    assert!(store.file.exists());
    assert!(!store.dir.join("notes.json.tmp").exists(), "temp file is renamed away");
}

#[test]
fn create_update_and_reload_persist_notes() {
    let bench = Bench::new();
    let mut store = bench.open();
    let n = store.create(written("Hello", "world", "A, b")).expect("create");
    assert_eq!(n.title, "Hello");
    assert_eq!(n.tags, ["a", "b"]);
    assert_eq!(n.created_at, n.updated_at);
    bench.clock.tick(1000);
    let u = store.update(&n.id, NotePatch { body: Some("changed".to_owned()), ..NotePatch::default() }).expect("update").expect("found");
    assert_eq!(u.body, "changed");
    assert_eq!(u.updated_at, n.created_at + 1000);
    let reloaded = bench.open();
    assert_eq!(reloaded.get(&n.id).expect("note").body, "changed");
    assert_eq!(all(&reloaded).len(), 1);
}

#[test]
fn update_with_no_effective_change_does_not_bump_updated_at_or_write() {
    let bench = Bench::new();
    let mut store = bench.open();
    let n = store.create(written("x", "y", ["t"])).expect("create");
    let mtime = fs::metadata(&store.file).expect("file").modified().expect("mtime");
    bench.clock.tick(5000);
    store.update(&n.id, NotePatch { title: Some("x".to_owned()), body: Some("y".to_owned()), tags: Some("T".into()), ..NotePatch::default() }).expect("update");
    assert_eq!(store.get(&n.id).expect("note").updated_at, n.created_at);
    assert_eq!(fs::metadata(&store.file).expect("file").modified().expect("mtime"), mtime);
    assert_eq!(store.update("missing", NotePatch { title: Some("z".to_owned()), ..NotePatch::default() }).expect("update"), None);
}

#[test]
fn list_filters_by_trash_pinned_tag_and_query_and_sorts_pinned_first() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create(written("Alpha", "first", ["work"])).expect("a");
    bench.clock.tick(10);
    let b = store.create(written("Beta", "second", ["home"])).expect("b");
    bench.clock.tick(10);
    let c = store.create(written("Gamma", "third", ["work"])).expect("c");
    store.toggle_pin(&a.id).expect("pin");
    assert_eq!(ids(&all(&store)), [a.id.clone(), c.id.clone(), b.id.clone()]);
    assert_eq!(ids(&store.list(&ListOpts { pinned: true, ..ListOpts::default() }, None)), std::slice::from_ref(&a.id));
    assert_eq!(ids(&store.list(&ListOpts { tag: Some("WORK".to_owned()), ..ListOpts::default() }, None)), [a.id.clone(), c.id.clone()]);
    assert_eq!(ids(&store.list(&ListOpts { query: Some("second".to_owned()), ..ListOpts::default() }, None)), std::slice::from_ref(&b.id));
    store.trash(&b.id).expect("trash");
    assert_eq!(ids(&all(&store)), [a.id.clone(), c.id.clone()]);
    assert_eq!(ids(&store.list(&ListOpts { trashed: true, ..ListOpts::default() }, None)), std::slice::from_ref(&b.id));
    assert_eq!(ids(&store.list(&ListOpts { sort: Some(notes_core::sorting::SortKey::Title), ..ListOpts::default() }, None)), [a.id.clone(), c.id.clone()]);
}

#[test]
fn trash_keeps_the_pin_restore_brings_back_destroy_removes_empty_trash_clears_only_trashed() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create(note("a")).expect("a");
    let b = store.create(note("b")).expect("b");
    store.toggle_pin(&a.id).expect("pin");
    store.trash(&a.id).expect("trash");
    assert!(store.get(&a.id).expect("a").pinned, "pin survives the trash");
    assert!(store.get(&a.id).expect("a").trashed_at.is_some());
    assert!(store.list(&ListOpts { pinned: true, ..ListOpts::default() }, None).is_empty(), "but a trashed note is not in the pinned view");
    store.restore(&a.id).expect("restore");
    assert_eq!(store.get(&a.id).expect("a").trashed_at, None);
    assert!(store.get(&a.id).expect("a").pinned, "restored note is pinned again");
    store.trash(&a.id).expect("trash");
    store.trash(&b.id).expect("trash");
    store.restore(&b.id).expect("restore");
    assert_eq!(store.empty_trash().expect("empty"), 1);
    assert!(store.get(&a.id).is_none());
    assert!(store.get(&b.id).is_some());
    assert!(store.destroy(&b.id).expect("destroy"));
    assert!(!store.destroy(&b.id).expect("destroy"));
    assert_eq!(store.counts(), Counts::default());
}

#[test]
fn duplicate_copies_content_drops_pin_and_appends_copy() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create(NoteInput { pinned: Some(true), ..written("Orig", "b", ["t"]) }).expect("a");
    let d = store.duplicate(&a.id).expect("duplicate").expect("found");
    assert_eq!(d.title, "Orig (copy)");
    assert_eq!(d.body, "b");
    assert_eq!(d.tags, ["t"]);
    assert!(!d.pinned);
    assert_ne!(d.id, a.id);
    assert_eq!(store.duplicate("nope").expect("duplicate"), None);
}

#[test]
fn tag_counts_exclude_trashed_notes_and_sort_by_count_then_name() {
    let bench = Bench::new();
    let mut store = bench.open();
    store.create(NoteInput { tags: Some(["b", "a"].into()), ..NoteInput::default() }).expect("one");
    store.create(NoteInput { tags: Some(["b"].into()), ..NoteInput::default() }).expect("two");
    let t = store.create(NoteInput { tags: Some(["z"].into()), ..NoteInput::default() }).expect("three");
    store.trash(&t.id).expect("trash");
    assert_eq!(store.tags(), [TagCount { tag: "b".to_owned(), count: 2 }, TagCount { tag: "a".to_owned(), count: 1 }]);
}

#[test]
fn settings_are_sanitized_on_load_and_on_set() {
    let defaults = Settings::default();
    assert_eq!(sanitize_settings(&json!({ "hotkey": "garbage", "theme": "neon", "fontSize": "abc", "sort": "x", "window": { "width": 10 } })), defaults);
    assert_eq!(sanitize_settings(&json!("bad")), defaults);
    assert!(defaults.hints_shown.is_empty());
    assert_eq!(sanitize_settings(&json!({ "hintsShown": ["a", 3, "b"] })).hints_shown, ["a", "b"]);
    assert!(sanitize_settings(&json!({ "hintsShown": "a" })).hints_shown.is_empty());
    assert_eq!(sanitize_settings(&json!(["x"])), defaults);
    assert_eq!(sanitize_settings(&json!({ "fontSize": 900 })).font_size, 28);
    assert_eq!(sanitize_settings(&json!({ "fontSize": 3 })).font_size, 12);
    assert_eq!(sanitize_settings(&json!({ "ttsRate": 9 })).tts_rate, 2.0);
    assert_eq!(sanitize_settings(&json!({ "ttsRate": "fast" })).tts_rate, 1.0);
    assert!(!sanitize_settings(&json!({})).list_collapsed);
    assert!(sanitize_settings(&json!({ "listCollapsed": "yes" })).list_collapsed);
    assert_eq!(sanitize_settings(&json!({})).last_folder_id, None);
    assert_eq!(sanitize_settings(&json!({ "lastFolderId": "f1" })).last_folder_id.as_deref(), Some("f1"));
    for bad in [json!(""), json!(7), json!({}), json!(["f"])] {
        assert_eq!(sanitize_settings(&json!({ "lastFolderId": bad })).last_folder_id, None);
    }
    assert_eq!(sanitize_settings(&json!({ "ttsRate": 1.26 })).tts_rate, 1.3);
    assert_eq!(sanitize_settings(&json!({ "ttsVoice": 42 })).tts_voice, "");
    assert_eq!(sanitize_settings(&json!({ "sidebarWidth": 50 })).sidebar_width, 160);
    assert_eq!(sanitize_settings(&json!({ "sidebarWidth": 9999 })).sidebar_width, 420);
    assert_eq!(sanitize_settings(&json!({ "listWidth": "wide" })).list_width, 300);
    assert_eq!(sanitize_settings(&json!({ "listWidth": 333.6 })).list_width, 334);
    assert_eq!(sanitize_settings(&json!({ "window": { "width": 1100, "height": 720 } })).window, None, "a rectangle without x/y is dropped");
    assert_eq!(sanitize_settings(&json!({ "window": { "x": "a", "y": 0, "width": 1100, "height": 720 } })).window, None);
    let window = sanitize_settings(&json!({ "window": { "x": 10.4, "y": 20.6, "width": 800, "height": 600 } })).window.expect("a window");
    assert_eq!((window.x, window.y, window.width, window.height), (10, 21, 800, 600));
    assert_eq!(sanitize_settings(&json!({ "fontSize": "18" })).font_size, 18);
    assert_eq!(sanitize_settings(&json!({ "hotkey": "ctrl+alt+k" })).hotkey, "Control+Alt+K");
    let bench = Bench::new();
    let mut store = bench.open();
    let s = store.set_settings(&json!({ "theme": "dark", "window": { "x": 1, "y": 2, "width": 800, "height": 600 } })).expect("set");
    assert_eq!(s.theme, "dark");
    let window = s.window.expect("a window");
    assert_eq!((window.x, window.y, window.width, window.height), (1, 2, 800, 600));
    assert_eq!(bench.open().settings().theme, "dark");
}

#[test]
fn a_corrupt_data_file_is_quarantined_and_the_newest_backup_is_used() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create(note("keep me")).expect("a");
    bench.clock.tick(11 * 60 * 1000);
    store.create(note("triggers backup")).expect("b");
    assert_eq!(backups(&store).len(), 2, "one backup after each of the two writes of notes.json");
    fs::write(&store.file, "{not json").expect("corrupt");
    let recovered = bench.open();
    assert!(recovered.load_error.is_some());
    assert!(recovered.get(&a.id).is_some(), "note from backup survives");
    assert!(fs::read_dir(&store.dir).expect("dir").any(|e| e.expect("entry").file_name().to_string_lossy().starts_with("notes.json.corrupt-")));
    assert!(store.file.exists(), "recovered data written back");
    let relaunched = bench.open();
    assert_eq!(relaunched.load_error, None);
    assert!(relaunched.get(&a.id).is_some(), "relaunch after recovery keeps the notes");
}

#[test]
fn a_corrupt_file_that_cannot_be_moved_aside_is_never_backed_up_and_prunes_nothing() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create(note("keep me")).expect("a");
    bench.clock.tick(11 * 60 * 1000);
    store.create(note("makes a backup")).expect("b");
    let good = backups(&store);
    assert_eq!(good.len(), 2);
    fs::write(&store.file, "{broken").expect("corrupt");
    bench.refuse_moves_to(Some(".corrupt-"));
    for launch in 0..3 {
        let s = bench.open();
        assert!(s.get(&a.id).is_some(), "recovered from the good backup on launch {launch}");
        fs::write(&store.file, "{broken").expect("corrupt");
    }
    bench.refuse_moves_to(None);
    let after = backups(&store);
    assert_eq!(after, good, "no corrupt copy added, no good backup pruned");
    for name in &after {
        serde_json::from_str::<Value>(&fs::read_to_string(store.backup_dir.join(name)).expect("backup")).expect("each backup is JSON");
    }
}

#[test]
fn backups_are_rate_limited_and_capped() {
    let bench = Bench::new();
    let mut store = bench.open();
    store.create(note("seed")).expect("seed");
    for i in 0..15 {
        bench.clock.tick(11 * 60 * 1000);
        store.create(note(&format!("n{i}"))).expect("n");
        store.create(note(&format!("m{i}"))).expect("m");
    }
    assert_eq!(backups(&store).len(), 10);
}

#[test]
fn malformed_notes_in_the_file_are_repaired_rather_than_crashing() {
    let bench = Bench::new();
    write_library(bench.dir.path(), &json!({ "notes": [null, 5, { "title": 42, "body": null, "tags": "a b", "pinned": "yes", "createdAt": "x" }], "settings": "bad" }));
    let store = bench.open();
    assert_eq!(store.library.notes.len(), 1);
    let n = &store.library.notes[0];
    assert_eq!(n.title, "");
    assert_eq!(n.body, "");
    assert_eq!(n.tags, ["a", "b"]);
    assert!(n.pinned);
    assert_eq!(n.created_at, 1_000_000);
    assert!(!n.id.is_empty());
    assert_eq!(store.settings(), &Settings::default());
}

#[test]
fn folders_create_nest_tree_with_recursive_counts_and_path() {
    let bench = Bench::new();
    let mut store = bench.open();
    let work = store.create_folder("  Work  ", None).expect("work");
    let clients = store.create_folder("Clients", Some(&work.id)).expect("clients");
    let acme = store.create_folder("Acme", Some(&clients.id)).expect("acme");
    store.create_folder("Home", None).expect("home");
    assert_eq!(work.name, "Work");
    store.create(NoteInput { folder_id: Some(work.id.clone()), ..note("a") }).expect("a");
    store.create(NoteInput { folder_id: Some(acme.id.clone()), ..note("b") }).expect("b");
    let t = store.create(NoteInput { folder_id: Some(acme.id.clone()), ..note("c") }).expect("c");
    store.trash(&t.id).expect("trash");
    store.create(note("loose")).expect("loose");
    let tree = store.folder_tree();
    assert_eq!(tree.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Home", "Work"]);
    let w = &tree[1];
    assert_eq!(w.count, 1, "direct count: what the folder view lists");
    assert_eq!(w.total, 2, "total includes subfolders and excludes trashed");
    assert_eq!(w.children[0].name, "Clients");
    assert_eq!(w.children[0].children[0].name, "Acme");
    assert_eq!(w.children[0].children[0].depth, 2);
    assert_eq!(store.folder_path(&acme.id).iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Work", "Clients", "Acme"]);
    assert!(store.folder_path("nope").is_empty());
    assert_eq!(titles(&store.list(&in_folder(Some(&work.id)), None)), ["a"]);
    let mut recursive = titles(&store.list(&ListOpts { recursive: true, ..in_folder(Some(&work.id)) }, None));
    recursive.sort();
    assert_eq!(recursive, ["a", "b"]);
    assert_eq!(titles(&store.list(&in_folder(None), None)), ["loose"]);
}

#[test]
fn placing_a_folder_before_a_sibling_gives_that_level_a_manual_order_and_a_move_into_another_folder_drops_it() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create_folder("A", None).expect("a");
    let b = store.create_folder("B", None).expect("b");
    let c = store.create_folder("C", None).expect("c");
    let names = |s: &Store| s.folder_tree().iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    let orders = |s: &Store| {
        let mut o: Vec<(String, Option<f64>)> = s.library.folders.iter().map(|f| (f.name.clone(), f.order)).collect();
        o.sort_by(|x, y| x.0.cmp(&y.0));
        o
    };
    let order = |pairs: &[(&str, Option<f64>)]| pairs.iter().map(|(n, o)| ((*n).to_owned(), *o)).collect::<Vec<_>>();
    assert_eq!(names(&store), ["A", "B", "C"], "by name until a level is arranged");
    assert_eq!(orders(&store), order(&[("A", None), ("B", None), ("C", None)]));

    assert_eq!(store.place_folder(&c.id, None, Some(&a.id)).expect("place").expect("placed").id, c.id);
    assert_eq!(names(&store), ["C", "A", "B"]);
    assert_eq!(orders(&store), order(&[("A", Some(1.0)), ("B", Some(2.0)), ("C", Some(0.0))]));
    store.place_folder(&a.id, None, None).expect("place").expect("placed");
    assert_eq!(names(&store), ["C", "B", "A"], "no folder to place before means the end");
    let d = store.create_folder("D", None).expect("d");
    assert_eq!(names(&store), ["C", "B", "A", "D"], "a new folder joins at the end of an arranged level");
    store.place_folder(&d.id, None, Some(&b.id)).expect("place").expect("placed");
    assert_eq!(names(&store), ["C", "D", "B", "A"]);

    assert!(store.place_folder(&a.id, None, Some(&a.id)).expect("place").is_err(), "not before itself");
    assert!(store.place_folder(&a.id, None, Some("nope")).expect("place").is_err());
    assert!(store.place_folder(&a.id, Some(&c.id), Some(&b.id)).expect("place").is_err(), "the folder to place before must be in the target folder");
    assert!(store.place_folder(&a.id, Some("nope"), None).expect("place").is_err());
    assert_eq!(names(&store), ["C", "D", "B", "A"], "a refused placement changes nothing");

    store.place_folder(&b.id, Some(&c.id), None).expect("place").expect("placed");
    let shape = |s: &Store| s.folder_tree().iter().map(|f| (f.name.clone(), f.children.iter().map(|x| x.name.clone()).collect::<Vec<_>>())).collect::<Vec<_>>();
    let expect = |rows: &[(&str, &[&str])]| rows.iter().map(|(n, c)| ((*n).to_owned(), c.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>())).collect::<Vec<_>>();
    assert_eq!(shape(&store), expect(&[("C", &["B"]), ("D", &[]), ("A", &[])]));
    assert_eq!(store.get_folder(&b.id).expect("b").order, Some(0.0));
    store.place_folder(&a.id, Some(&c.id), Some(&b.id)).expect("place").expect("placed");
    assert_eq!(store.folder_tree()[0].children.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    assert_eq!(store.move_folder(&a.id, None).expect("move").expect("moved").order, None, "a plain move into another level has no manual place");
    assert_eq!(names(&store), ["C", "D", "A"], "an unplaced folder sorts after the placed ones");
    assert_eq!(store.place_folder(&a.id, Some(&c.id), Some(&b.id)).expect("place").expect("placed").parent_id.as_deref(), Some(c.id.as_str()));
    assert_eq!(store.folder_tree()[0].children.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);

    let again = bench.open();
    assert_eq!(shape(&again), expect(&[("C", &["A", "B"]), ("D", &[])]), "the order is saved");

    assert_eq!(store.delete_folder(&c.id).expect("delete"), Some(Ok(DeletedFolder { moved_notes: 0, moved_folders: 2, parent_id: None })));
    assert_eq!(orders(&store), order(&[("A", None), ("B", None), ("D", Some(1.0))]), "folders lifted out of a deleted folder lose its order and join the end");
    assert_eq!(names(&store), ["D", "A", "B"]);
}

#[test]
fn list_rows_for_the_cards_carry_a_snippet_and_the_rows_every_note_loads_for_the_palette_do_not() {
    let bench = Bench::new();
    let mut store = bench.open();
    let n = store.create(NoteInput { body: Some("# Plan\n\nShip it before the freeze.".to_owned()), ..note("Plan") }).expect("n");
    assert_eq!(store.rows_for(std::slice::from_ref(&n.id), None)[0].snippet.as_deref(), Some("Ship it before the freeze."));
    assert_eq!(store.page(&ListOpts::default(), None, &[], 10).rows[0].snippet.as_deref(), Some("Ship it before the freeze."));
    assert_eq!(store.rows(&ListOpts::default(), None)[0].snippet, None);
    assert!(store.rows_for(std::slice::from_ref(&n.id), Some("freeze"))[0].excerpt.as_deref().expect("an excerpt").contains("freeze"));
    assert_eq!(store.rows_for(&[], Some("freeze")), Vec::new(), "no ids, no rows");
    assert_eq!(store.rows_for(&["missing".to_owned()], None), Vec::new(), "an unknown id gives no row");
}

#[test]
fn a_list_row_serializes_every_field_in_the_order_notes_app_writes_it() {
    let bench = Bench::new();
    write_library(
        bench.dir.path(),
        &json!({ "schemaVersion": 2, "settings": {}, "folders": [{ "id": "f", "name": "F" }], "notes": [{ "id": "n", "title": "Plan", "body": "# Plan\n\nShip it.", "tags": ["work"], "folderId": "f", "pinned": true, "remindAt": 5, "createdAt": 1, "updatedAt": 2 }] }),
    );
    let store = bench.open();
    let row = &store.rows_for(&["n".to_owned()], Some("ship"))[0];
    assert_eq!(
        serde_json::to_string(row).expect("serializes"),
        r#"{"home":false,"id":"n","title":"Plan","folderId":"f","pinned":true,"locked":false,"unlocked":false,"sticky":false,"fileKind":null,"filePath":null,"remindAt":5,"live":null,"createdAt":1,"updatedAt":2,"tags":["work"],"trashedAt":null,"snippet":"Ship it.","excerpt":"Plan. Ship it."}"#
    );
}

fn outline_library(bench: &Bench) -> Store {
    write_library(
        bench.dir.path(),
        &json!({ "schemaVersion": 2, "settings": {}, "folders": [{ "id": "f", "name": "F" }, { "id": "b", "name": "B", "book": true, "pageOrder": ["b2", "b1"] }, { "id": "e", "name": "E" }], "notes": [
            { "id": "r1", "title": "Zed", "createdAt": 1, "updatedAt": 10 },
            { "id": "r2", "title": "Alpha", "createdAt": 2, "updatedAt": 20 },
            { "id": "t", "title": "Gone", "createdAt": 3, "updatedAt": 40, "trashedAt": 50 },
            { "id": "tp", "title": "Gone too", "folderId": "f", "pinned": true, "createdAt": 3, "updatedAt": 40, "trashedAt": 50 },
            { "id": "f1", "title": "Mango", "folderId": "f", "pinned": true, "createdAt": 5, "updatedAt": 5 },
            { "id": "f2", "title": "Kiwi", "folderId": "f", "createdAt": 3, "updatedAt": 30 },
            { "id": "b1", "title": "One", "folderId": "b", "createdAt": 1, "updatedAt": 1 },
            { "id": "b2", "title": "Two", "folderId": "b", "createdAt": 2, "updatedAt": 2 },
            { "id": "b3", "title": "Three", "folderId": "b", "pinned": true, "createdAt": 3, "updatedAt": 3 },
            { "id": "p", "title": "Banana", "pinned": true, "createdAt": 9, "updatedAt": 1 }
        ] }),
    );
    bench.open()
}

fn outline_ids(rows: &[OutlineRow]) -> Vec<&str> {
    rows.iter().map(|r| r.id.as_str()).collect()
}

#[test]
fn the_outline_skips_trashed_notes_keeps_book_page_order_and_sorts_pins_by_the_given_sort() {
    let bench = Bench::new();
    let store = outline_library(&bench);
    let by_title = store.outline(Some(SortKey::Title), None);
    assert_eq!(by_title.notes.keys().map(String::as_str).collect::<Vec<_>>(), ["", "b", "f"], "a folder with no notes has no group unless asked for");
    assert_eq!(outline_ids(&by_title.notes[""]), ["p", "r2", "r1"]);
    assert_eq!(outline_ids(&by_title.notes["f"]), ["f1", "f2"]);
    assert_eq!(outline_ids(&by_title.notes["b"]), ["b2", "b1", "b3"], "a book keeps its page order, pinned or not");
    assert_eq!(outline_ids(&by_title.pinned), ["p", "f1", "b3"]);
    let by_update = store.outline(Some(SortKey::Updated), None);
    assert_eq!(outline_ids(&by_update.pinned), ["f1", "b3", "p"]);
    assert_eq!(outline_ids(&by_update.notes[""]), ["p", "r2", "r1"]);
    assert_eq!(outline_ids(&by_update.notes["b"]), ["b2", "b1", "b3"]);
    assert_eq!(store.outline(None, None), by_update, "with no sort the saved setting decides");
    assert_eq!(by_title.notes["f"][0], store.rows_for(&["f1".to_owned()], None)[0].outline, "an outline row is a list row without its tags, snippet or excerpt");
}

#[test]
fn the_outline_builds_only_the_folders_asked_for_with_an_empty_group_for_each() {
    let bench = Bench::new();
    let store = outline_library(&bench);
    let some = store.outline(None, Some(&["e".to_owned(), "f".to_owned(), "missing".to_owned()]));
    assert_eq!(some.notes.keys().map(String::as_str).collect::<Vec<_>>(), ["e", "f", "missing"]);
    assert!(some.notes["e"].is_empty() && some.notes["missing"].is_empty());
    assert_eq!(outline_ids(&some.notes["f"]), ["f1", "f2"]);
    assert_eq!(outline_ids(&some.pinned), ["f1", "b3", "p"], "the pinned list covers every folder");
    let top = store.outline(None, Some(&[String::new()]));
    assert_eq!(outline_ids(&top.notes[""]), ["p", "r2", "r1"]);
    assert_eq!(top.notes.len(), 1);
    assert!(store.outline(None, Some(&[])).notes.is_empty());
}

#[test]
fn a_saved_folder_order_that_is_not_a_number_reads_as_none() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create_folder("A", None).expect("a");
    let mut raw: Value = serde_json::from_str(&fs::read_to_string(&store.file).expect("file")).expect("json");
    for f in raw["folders"].as_array_mut().expect("folders") {
        if f["id"] == json!(a.id) {
            f["order"] = json!("first");
        }
    }
    fs::write(&store.file, raw.to_string()).expect("write");
    assert_eq!(bench.open().get_folder(&a.id).expect("a").order, None);
}

#[test]
fn folders_rename_move_with_cycle_protection_and_delete_lifts_contents_to_the_parent() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create_folder("A", None).expect("a");
    let b = store.create_folder("B", Some(&a.id)).expect("b");
    let c = store.create_folder("C", Some(&b.id)).expect("c");
    let n = store.create(NoteInput { folder_id: Some(b.id.clone()), ..note("in b") }).expect("n");
    assert_eq!(store.rename_folder(&b.id, "  Bee ").expect("rename").expect("found").name, "Bee");
    assert_eq!(store.rename_folder(&b.id, "").expect("rename").expect("found").name, "Untitled folder");
    assert_eq!(store.rename_folder("nope", "x").expect("rename"), None);
    assert!(store.move_folder(&a.id, Some(&c.id)).expect("move").is_err(), "cannot move into own descendant");
    assert!(store.move_folder(&a.id, Some(&a.id)).expect("move").is_err(), "cannot move into itself");
    assert!(store.move_folder(&a.id, Some("missing")).expect("move").is_err());
    assert_eq!(store.move_folder(&c.id, None).expect("move").expect("moved").parent_id, None);
    assert_eq!(store.move_folder(&c.id, Some(&a.id)).expect("move").expect("moved").parent_id.as_deref(), Some(a.id.as_str()));
    assert_eq!(store.delete_folder(&b.id).expect("delete"), Some(Ok(DeletedFolder { moved_notes: 1, moved_folders: 0, parent_id: Some(a.id.clone()) })));
    assert_eq!(store.get(&n.id).expect("n").folder_id.as_deref(), Some(a.id.as_str()));
    assert!(store.get_folder(&b.id).is_none());
    assert_eq!(store.delete_folder("nope").expect("delete"), None);
    store.delete_folder(&a.id).expect("delete");
    assert_eq!(store.get(&n.id).expect("n").folder_id, None);
    assert_eq!(store.get_folder(&c.id).expect("c").parent_id, None);
}

#[test]
fn note_updates_validate_the_folder_restore_drops_a_deleted_folder_and_duplicate_keeps_the_folder() {
    let bench = Bench::new();
    let mut store = bench.open();
    let f = store.create_folder("F", None).expect("f");
    let n = store.create(note("n")).expect("n");
    let to = |fid: &str| NotePatch { folder_id: Some(Some(fid.to_owned())), ..NotePatch::default() };
    store.update(&n.id, to(&f.id)).expect("update");
    assert_eq!(store.get(&n.id).expect("n").folder_id.as_deref(), Some(f.id.as_str()));
    assert_eq!(store.duplicate(&n.id).expect("duplicate").expect("found").folder_id.as_deref(), Some(f.id.as_str()));
    store.update(&n.id, to("missing")).expect("update");
    assert_eq!(store.get(&n.id).expect("n").folder_id, None);
    store.update(&n.id, to(&f.id)).expect("update");
    store.trash(&n.id).expect("trash");
    store.library.folders.retain(|x| x.id != f.id);
    store.restore(&n.id).expect("restore");
    assert_eq!(store.get(&n.id).expect("n").folder_id, None);
    assert_eq!(store.create(NoteInput { folder_id: Some("ghost".to_owned()), ..note("x") }).expect("x").folder_id, None);
}

#[test]
fn load_repairs_cycles_dangling_parents_duplicates_and_orphaned_notes() {
    let bench = Bench::new();
    write_library(
        bench.dir.path(),
        &json!({
            "folders": [
                { "id": "a", "name": "A", "parentId": "b" },
                { "id": "b", "name": "B", "parentId": "a" },
                { "id": "c", "name": "C", "parentId": "zzz" },
                { "id": "c", "name": "C dup" },
                { "id": "d", "name": "D", "parentId": "d" },
                { "id": "e", "name": "", "parentId": "a" },
                "junk",
            ],
            "notes": [{ "id": "n1", "title": "n1", "folderId": "gone" }, { "id": "n2", "title": "n2", "folderId": "a" }],
            "settings": { "expandedFolders": ["a", "gone", 7] },
        }),
    );
    let store = bench.open();
    let get = |id: &str| store.get_folder(id).expect("folder");
    let mut found: Vec<&str> = store.library.folders.iter().map(|f| f.id.as_str()).collect();
    found.sort_unstable();
    assert_eq!(found, ["a", "b", "c", "d", "e"]);
    assert!(get("a").parent_id.is_none() || get("b").parent_id.is_none(), "cycle broken");
    assert_eq!(get("c").parent_id, None);
    assert_eq!(get("d").parent_id, None);
    assert_eq!(get("e").name, "Untitled folder");
    assert_eq!(store.get("n1").expect("n1").folder_id, None);
    assert_eq!(store.get("n2").expect("n2").folder_id.as_deref(), Some("a"));
    assert_eq!(store.settings().expanded_folders, ["a"]);
    assert!(!store.folder_tree().is_empty(), "tree renders after repair");
}

#[test]
fn an_unreadable_not_corrupt_notes_file_pauses_saving_instead_of_loading_a_stale_backup_over_it() {
    let bench = Bench::new();
    fs::create_dir(bench.dir.path().join("notes.json")).expect("a folder in the way");
    let mut store = bench.open();
    assert!(store.save_blocked.is_some());
    assert!(store.load_error.is_some());
    assert!(store.library.notes.is_empty());
    let refused = store.create(note("x")).expect_err("saving is paused");
    assert!(refused.message.contains("Saving is paused"), "{refused}");
    assert!(store.library.notes.is_empty(), "the refused create did not linger");
    assert!(
        !fs::read_dir(bench.dir.path()).expect("dir").any(|e| e.expect("entry").file_name().to_string_lossy().starts_with("notes.json.corrupt-")),
        "not quarantined as corrupt"
    );
}

#[test]
fn trash_restore_destroy_empty_trash_folder_ops_and_settings_roll_back_when_the_save_fails() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create(note("a")).expect("a");
    let b = store.create(note("b")).expect("b");
    let f = store.create_folder("F", None).expect("f");
    let g = store.create_folder("G", Some(&f.id)).expect("g");
    store.update(&a.id, NotePatch { folder_id: Some(Some(g.id.clone())), ..NotePatch::default() }).expect("update");
    store.trash(&b.id).expect("trash");
    let snapshot = store.serialize();
    bench.fail_writes(true);
    let eperm = |err: notes_core::store::StoreError| assert_eq!(err.code, "EPERM", "{err}");
    eperm(store.trash(&a.id).expect_err("trash"));
    eperm(store.restore(&b.id).expect_err("restore"));
    eperm(store.destroy(&b.id).expect_err("destroy"));
    eperm(store.empty_trash().expect_err("empty"));
    eperm(store.rename_folder(&g.id, "H").expect_err("rename"));
    eperm(store.move_folder(&g.id, None).expect_err("move"));
    eperm(store.delete_folder(&g.id).expect_err("delete"));
    eperm(store.set_settings(&json!({ "theme": "dark" })).expect_err("settings"));
    assert_eq!(store.serialize(), snapshot, "memory identical after every failed mutation");
}

#[test]
fn a_failed_save_during_create_leaves_nothing_behind_in_memory() {
    let bench = Bench::new();
    let mut store = bench.open();
    store.create(note("existing")).expect("existing");
    bench.fail_writes(true);
    store.create(note("ghost")).expect_err("create");
    store.create_folder("ghost folder", None).expect_err("create folder");
    bench.fail_writes(false);
    store.set_settings(&json!({ "theme": "dark" })).expect("settings");
    let reloaded = bench.open();
    assert_eq!(titles(&reloaded.library.notes), ["existing"]);
    assert!(reloaded.library.folders.is_empty());
}

#[test]
fn a_failed_save_rolls_the_note_back_so_the_retry_really_writes() {
    let bench = Bench::new();
    let mut store = bench.open();
    let n = store.create(written("orig", "one", "")).expect("n");
    let two = || NotePatch { body: Some("two".to_owned()), ..NotePatch::default() };
    bench.fail_writes(true);
    assert_eq!(store.update(&n.id, two()).expect_err("update").code, "EPERM");
    assert_eq!(store.get(&n.id).expect("n").body, "one", "memory rolled back");
    bench.fail_writes(false);
    assert_eq!(store.update(&n.id, two()).expect("update").expect("found").body, "two");
    assert_eq!(bench.open().get(&n.id).expect("n").body, "two", "retry reached disk");
}

#[test]
fn export_and_import_markdown() {
    let bench = Bench::new();
    let mut store = bench.open();
    let a = store.create(written("Re: plan?", "body", ["x"])).expect("a");
    let out = store.export_note(&a.id).expect("export").expect("found");
    assert_eq!(out.filename, "Re plan.md");
    assert_eq!(out.content, "# Re: plan?\n\nbody\n\nTags: #x\n");
    let imported = store.import_markdown("other.md", "# Imported\n\ntext\n").expect("import");
    assert_eq!(imported.title, "Imported");
    assert_eq!(all(&store).len(), 2);
    let everything: Value = serde_json::from_str(&store.export_all()).expect("json");
    assert_eq!(everything["notes"].as_array().expect("notes").len(), 2);
    assert_eq!(store.export_note("nope").expect("export"), None);
}

#[test]
fn a_note_keeps_its_compile_options_across_a_reload_and_bad_values_fall_back_to_the_defaults() {
    let bench = Bench::new();
    let mut store = bench.open();
    let n = store.create(written("paper.tex", "x", "")).expect("n");
    assert_eq!(n.tex_options, None);
    assert_eq!(store.set_tex_options("nope", &json!({ "engine": "xelatex" })).expect("set"), None);
    store.set_tex_options(&n.id, &json!({ "engine": "xelatex" })).expect("set");
    store.set_tex_options(&n.id, &json!({ "haltOnError": true, "engine": "context", "compileOnSave": "yes" })).expect("set");
    let options = |engine: &str| Some(TexOptions { engine: engine.to_owned(), halt_on_error: true, compile_on_save: false });
    assert_eq!(store.get(&n.id).expect("n").tex_options, options("xelatex"), "an unknown engine and a non-boolean are ignored");
    store.set_tex_options(&n.id, &json!({ "engine": "lualatex" })).expect("set");
    store.save().expect("save");
    assert_eq!(bench.open().get(&n.id).expect("n").tex_options, options("lualatex"));
    let before = store.get(&n.id).expect("n").updated_at;
    store.set_tex_options(&n.id, &json!({ "engine": "lualatex" })).expect("set");
    assert_eq!(store.get(&n.id).expect("n").updated_at, before, "no change, no write");
}

#[test]
fn search_ids_list_live_notes_that_match_within_the_candidates() {
    let bench = Bench::new();
    let mut store = bench.open();
    let plan = store.create(written("Q4", "the plan for spring", ["work"])).expect("create").id.clone();
    let tagged = store.create(written("Groceries", "milk", ["plan"])).expect("create").id.clone();
    let gone = store.create(written("Old plan", "", "")).expect("create").id.clone();
    store.create(written("Ideas", "nothing here", "")).expect("create");
    store.trash(&gone).expect("trash");
    let mut found = store.search_ids("plan", None);
    found.sort();
    let mut want = vec![plan.clone(), tagged.clone()];
    want.sort();
    assert_eq!(found, want, "title, body and tags match; trashed notes never do");
    let only: std::collections::HashSet<String> = [tagged.clone(), gone].into_iter().collect();
    assert_eq!(store.search_ids("plan", Some(&only)), vec![tagged]);
    assert_eq!(store.search_ids("PLAN SPRING", None), vec![plan]);
}

#[test]
fn keeping_a_note_out_of_history_is_saved_and_leaves_its_edit_time_alone() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut store = Store::new(dir.path()).load();
    let id = store.create(written("Diary", "private", [])).expect("created").id.clone();
    let edited = store.get(&id).expect("the note").updated_at;
    let kept = store.set_keep_out_of_history(&id, true).expect("saved").expect("the note");
    assert!(kept.keep_out_of_history);
    assert_eq!(kept.updated_at, edited, "keeping out is not an edit");
    assert!(Store::new(dir.path()).load().get(&id).expect("the note").keep_out_of_history, "it lasts after a reload");
    let again = store.set_keep_out_of_history(&id, true).expect("saved").expect("the note");
    assert!(Arc::ptr_eq(&again, &kept), "the same setting changes nothing");
    assert!(!store.set_keep_out_of_history(&id, false).expect("saved").expect("the note").keep_out_of_history);
    assert_eq!(store.set_keep_out_of_history("missing", true).expect("no error"), None);
}

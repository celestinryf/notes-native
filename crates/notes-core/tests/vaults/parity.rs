use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use notes_core::model::{Folder, Note};
use notes_core::store::{NoteInput, NotePatch, ScanOpts, Store, StoreError};
use serde_json::{Value, json};

use super::library::Bench;

fn by_units(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn rel(root: &Path, p: Option<&str>) -> Value {
    p.map_or(Value::Null, |p| {
        let stripped =
            Path::new(p).strip_prefix(root).map_or_else(|_| p.to_owned(), |r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"));
        Value::String(stripped)
    })
}

fn disk_files(root: &Path, dir: &Path, out: &mut Vec<(String, Value)>) {
    for e in fs::read_dir(dir).expect("dir") {
        let e = e.expect("entry");
        let full = e.path();
        let name = rel(root, Some(&full.to_string_lossy())).as_str().expect("rel").to_owned();
        if e.file_type().expect("type").is_dir() {
            out.push((format!("{name}/"), Value::Null));
            disk_files(root, &full, out);
        } else {
            out.push((name, Value::String(String::from_utf8_lossy(&fs::read(&full).expect("read")).into_owned())));
        }
    }
}

fn live_notes(store: &Store) -> Vec<Arc<Note>> {
    let mut notes: Vec<Arc<Note>> = store.library.notes.iter().filter(|n| n.file_path.is_some()).cloned().collect();
    notes.sort_by(|a, b| by_units(a.file_path.as_deref().unwrap_or(""), b.file_path.as_deref().unwrap_or("")));
    notes
}

fn disk_folders(store: &Store) -> Vec<Folder> {
    let mut folders: Vec<Folder> = store.library.folders.iter().filter(|f| f.dir_path.is_some()).cloned().collect();
    folders.sort_by(|a, b| by_units(a.dir_path.as_deref().unwrap_or(""), b.dir_path.as_deref().unwrap_or("")));
    folders
}

fn snapshot(store: &Store, root: &Path) -> Value {
    let dir_of = |id: Option<&str>| rel(root, id.and_then(|id| store.get_folder(id)).and_then(|f| f.dir_path.as_deref()));
    let mut files = Vec::new();
    disk_files(root, root, &mut files);
    files.sort_by(|a, b| by_units(&a.0, &b.0));
    json!({
        "files": files.into_iter().map(|(name, text)| json!([name, text])).collect::<Vec<_>>(),
        "notes": live_notes(store).iter().map(|n| json!({
            "file": rel(root, n.file_path.as_deref()), "title": n.title, "body": n.body, "tags": n.tags,
            "folder": dir_of(n.folder_id.as_deref()), "trashed": n.is_trashed(), "from": rel(root, n.trashed_from.as_deref()),
        })).collect::<Vec<_>>(),
        "folders": disk_folders(store).iter().map(|f| json!({ "dir": rel(root, f.dir_path.as_deref()), "name": f.name, "parent": dir_of(f.parent_id.as_deref()) })).collect::<Vec<_>>(),
    })
}

fn text(step: &Value, key: &str) -> Option<String> {
    step[key].as_str().map(str::to_owned)
}

fn index(step: &Value, key: &str) -> Option<usize> {
    step[key].as_u64().map(|i| i as usize)
}

fn code<T>(r: Result<T, StoreError>) -> Option<String> {
    r.err().map(|e| e.code.to_owned())
}

fn all_paths(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).expect("dir") {
        let path = e.expect("entry").path();
        if path.is_dir() {
            all_paths(&path, out);
        }
        out.push(path);
    }
}

fn leave_off_disk_as_notes_app_does(store: &mut Store, root: &Path, before: &[PathBuf], created: &Note) {
    assert!(created.file_path.is_some(), "the port writes a note made in a vault folder to disk");
    let mut now = Vec::new();
    all_paths(root, &mut now);
    for path in now.iter().filter(|p| !before.contains(p)) {
        if path.is_dir() { fs::remove_dir(path) } else { fs::remove_file(path) }.expect("remove what notes-app never writes");
    }
    let note = store.library.notes.iter_mut().find(|n| n.id == created.id).expect("the created note");
    let note = Arc::make_mut(note);
    note.file_path = None;
    note.file_kind = None;
    note.file_mtime = None;
    note.vault_id = None;
}

fn apply(store: &mut Store, root: &Path, vault: &str, step: &Value) -> Option<String> {
    let notes = live_notes(store);
    let folders = disk_folders(store);
    let note = index(step, "note").map(|i| notes[i].id.clone()).unwrap_or_default();
    let folder_at = |key: &str| index(step, key).map(|i| folders[i].id.clone());
    match step["op"].as_str().expect("op") {
        "create" => {
            let folder_id = folder_at("folder");
            let differs = folder_id.is_some() && !store.is_home(Some(vault));
            let mut before = Vec::new();
            if differs {
                all_paths(root, &mut before);
            }
            let created = store.create(NoteInput {
                title: text(step, "title"),
                body: text(step, "body"),
                tags: text(step, "tags").map(|t| t.as_str().into()),
                folder_id: folder_id.clone(),
                ..NoteInput::default()
            });
            if let Ok(note) = &created
                && differs
            {
                leave_off_disk_as_notes_app_does(store, root, &before, note);
            }
            code(created)
        }
        "title" => code(store.update(&note, NotePatch { title: text(step, "title"), ..NotePatch::default() })),
        "body" => code(store.update(&note, NotePatch { body: text(step, "body"), ..NotePatch::default() })),
        "tags" => code(store.update(&note, NotePatch { tags: text(step, "tags").map(|t| t.as_str().into()), ..NotePatch::default() })),
        "move" => code(store.update(&note, NotePatch { folder_id: Some(folder_at("folder")), ..NotePatch::default() })),
        "trash" => code(store.trash(&note)),
        "restore" => code(store.restore(&note)),
        "destroy" => code(store.destroy(&note)),
        "folder" => code(store.create_folder(&text(step, "name").expect("name"), folder_at("parent").as_deref())),
        "renameFolder" => code(store.rename_folder(&folder_at("folder").expect("folder"), &text(step, "name").expect("name"))),
        "moveFolder" => match store.move_folder(&folder_at("folder").expect("folder"), folder_at("parent").as_deref()) {
            Ok(Ok(_)) => None,
            Ok(Err(_)) => Some("EMOVE".to_owned()),
            Err(e) => Some(e.code.to_owned()),
        },
        "deleteFolder" => match store.delete_folder(&folder_at("folder").expect("folder")) {
            Ok(Some(Err(_))) => Some("EDELETE".to_owned()),
            Ok(_) => None,
            Err(e) => Some(e.code.to_owned()),
        },
        "outside" => {
            fs::write(root.join(text(step, "file").expect("file")), text(step, "text").expect("text")).expect("outside");
            code(store.scan_vault(vault, &ScanOpts::default()))
        }
        "rescan" => code(store.scan_vault(vault, &ScanOpts::default())),
        other => panic!("unknown op {other}"),
    }
}

fn plant(root: &Path, tree: &Value) {
    for d in tree["dirs"].as_array().expect("dirs") {
        fs::create_dir_all(root.join(d.as_str().expect("dir"))).expect("mkdir");
    }
    for (name, body) in tree["files"].as_object().expect("files") {
        let file = root.join(name);
        fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
        fs::write(file, body.as_str().expect("text")).expect("write");
    }
}

fn fixture() -> Value {
    serde_json::from_str(&fs::read_to_string("tests/fixtures/vault-answers.json").expect("fixture")).expect("json")
}

#[test]
fn file_extensions_split_off_exactly_as_node_does() {
    let fixture = fixture();
    let answers = fixture["extnames"].as_array().expect("extnames");
    assert!(answers.len() > 400);
    for pair in answers {
        let name = pair[0].as_str().expect("name");
        assert_eq!(notes_core::vault_files::extname(name), pair[1].as_str().expect("ext"), "{name:?}");
    }
}

#[test]
#[cfg_attr(target_os = "linux", ignore = "the fixture was recorded on a case-insensitive Windows disk; Linux disks tell Plan.md from plan.md")]
fn notes_folders_and_vaults_change_on_disk_exactly_as_in_notes_app() {
    let fixture = fixture();
    let cases = fixture["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 80);
    let mut steps = 0;
    for (c, case) in cases.iter().enumerate() {
        let bench = Bench::new();
        let root = bench.dir.path().join("vault");
        fs::create_dir_all(&root).expect("root");
        plant(&root, &case["tree"]);
        let root = fs::canonicalize(&root).map_or(root, |r| Path::new(&r.to_string_lossy().trim_start_matches(r"\\?\").to_owned()).to_path_buf());
        let mut store = bench.open();
        let vault = if case["home"].as_bool().expect("home") {
            store.add_home_vault(&root.to_string_lossy()).expect("home").id
        } else {
            store.add_vault(&json!({ "path": root, "name": "Vault" })).expect("vault").id
        };
        store.scan_vault(&vault, &ScanOpts::default()).expect("scan");
        for (i, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            let error = if i == 0 { None } else { apply(&mut store, &root, &vault, step) };
            let want_error = step["error"].as_str().map(str::to_owned);
            let after = snapshot(&store, &root);
            assert_eq!((error, &after), (want_error, &step["after"]), "case {c} step {i}: {}", step);
            steps += 1;
        }
    }
    assert!(steps > 1000, "{steps} steps compared");
}

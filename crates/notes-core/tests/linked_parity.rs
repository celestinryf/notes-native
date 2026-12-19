use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use notes_core::disk::{Disk, RealDisk};
use notes_core::files::{FileKind, ext_of, kind_of};
use notes_core::store::{FileText, LinkOpts, Store, StoreError, Tags};
use serde_json::{Value, json};
use tempfile::TempDir;

fn fixture() -> Value {
    serde_json::from_str(&fs::read_to_string("tests/fixtures/linked.json").expect("fixture")).expect("json")
}

fn bytes(v: &Value) -> Option<Vec<u8>> {
    v.as_array().map(|list| list.iter().map(|b| u8::try_from(b.as_u64().expect("byte")).expect("byte")).collect())
}

fn table(v: &Value) -> HashMap<String, Option<Vec<u8>>> {
    v.as_object().expect("table").iter().map(|(label, content)| (label.clone(), bytes(content))).collect()
}

struct RecordedText {
    contents: HashMap<String, Option<Vec<u8>>>,
    answers: HashMap<(String, String), Option<String>>,
}

impl RecordedText {
    fn from(fixture: &Value) -> Self {
        let answers = fixture["texts"]
            .as_array()
            .expect("texts")
            .iter()
            .map(|t| ((t[0].as_str().expect("ext").to_owned(), t[1].as_str().expect("label").to_owned()), t[2].as_str().map(str::to_owned)))
            .collect();
        Self { contents: table(&fixture["contents"]), answers }
    }
}

impl FileText for RecordedText {
    fn read(&self, kind: FileKind, file: &Path) -> io::Result<Option<String>> {
        assert!(matches!(kind, FileKind::Docx | FileKind::Sheet), "only documents and sheets go to the text reader, not {kind:?}");
        let on_disk = fs::read(file)?;
        let label = self.contents.iter().find(|(_, c)| c.as_deref() == Some(on_disk.as_slice())).map(|(l, _)| l.clone()).expect("a planted content");
        let ext = ext_of(&file.to_string_lossy());
        Ok(self.answers.get(&(ext.clone(), label.clone())).cloned().unwrap_or_else(|| panic!("no recorded text for {ext} {label}")))
    }
}

fn stamped(file: &Path, content: &[u8], secs: u64) {
    fs::write(file, content).expect("write");
    let f = fs::OpenOptions::new().write(true).open(file).expect("open");
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)).expect("set mtime");
}

fn rel(root: &Path, p: Option<&str>) -> Value {
    p.map_or(Value::Null, |p| {
        let stripped =
            Path::new(p).strip_prefix(root).map_or_else(|_| p.to_owned(), |r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"));
        Value::String(stripped)
    })
}

fn position(store: &Store, id: &str) -> usize {
    store.library.notes.iter().position(|n| n.id == id).expect("a note in the library")
}

fn snapshot(store: &Store, root: &Path) -> Value {
    json!({
        "notes": store.library.notes.iter().map(|n| json!({
            "file": rel(root, n.file_path.as_deref()), "title": n.title, "body": n.body, "tags": n.tags, "kind": n.file_kind, "trashed": n.is_trashed(),
            "noMtime": n.file_mtime.is_none(), "fresh": n.file_mtime == n.file_path.as_deref().and_then(|p| RealDisk.stamp(Path::new(p))).map(|s| s.mtime_ms),
        })).collect::<Vec<_>>(),
        "fileNotes": store.file_notes().iter().map(|n| position(store, &n.id)).collect::<Vec<_>>(),
        "outside": store.text_files_outside_home().iter().map(|r| rel(root, Some(&r.file_path))).collect::<Vec<_>>(),
    })
}

fn code<T>(r: Result<T, StoreError>) -> (Value, Option<String>) {
    match r {
        Ok(_) => (Value::Null, None),
        Err(e) => (Value::Null, Some(e.code.to_owned())),
    }
}

fn outcome<T>(r: Result<T, StoreError>, result: impl FnOnce(T) -> Value) -> (Value, Option<String>) {
    match r {
        Ok(v) => (result(v), None),
        Err(e) => (Value::Null, Some(e.code.to_owned())),
    }
}

struct Replay<'a> {
    data: &'a Path,
    text: Arc<RecordedText>,
    contents: &'a HashMap<String, Option<Vec<u8>>>,
    root: PathBuf,
    store: Store,
}

impl Replay<'_> {
    fn open(data: &Path, text: &Arc<RecordedText>) -> Store {
        Store::new(data).with_file_text(Arc::clone(text) as Arc<dyn FileText>).load()
    }

    fn at(&self, name: &str) -> String {
        self.root.join(name).to_string_lossy().into_owned()
    }

    fn apply(&mut self, step: &Value) -> (Value, Option<String>) {
        let name = step["name"].as_str().unwrap_or_default();
        let note = step["note"].as_u64().map(|i| self.store.library.notes[usize::try_from(i).expect("index")].clone());
        let id = note.as_ref().map(|n| n.id.clone()).unwrap_or_default();
        match step["op"].as_str().expect("op") {
            "link" => {
                let target = if step["dotted"].as_bool().expect("dotted") { format!("{}/sub/../{name}", self.root.display()) } else { self.at(name) };
                let tags = match &step["tags"] {
                    Value::String(t) => Some(Tags::from(t.as_str())),
                    Value::Array(list) => Some(Tags::List(list.iter().map(|t| t.as_str().expect("tag").to_owned()).collect())),
                    _ => None,
                };
                let opts = LinkOpts { title: step["title"].as_str().map(str::to_owned), tags, folder_id: None };
                let linked = self.store.link_file(&target, opts).map(|n| n.id.clone());
                outcome(linked, |id| json!(position(&self.store, &id)))
            }
            "linkAgain" => {
                let path = note.and_then(|n| n.file_path.clone()).expect("a linked path");
                let linked = self.store.link_file(&path, LinkOpts::default()).map(|n| n.id.clone());
                outcome(linked, |id| json!(position(&self.store, &id)))
            }
            "relink" => code(self.store.relink_file_note(&id, &self.at(name), step["body"].as_str())),
            "refresh" => outcome(self.store.refresh_file_note(&id), |(changed, missing)| json!({ "changed": changed, "missing": missing })),
            "trash" => code(self.store.trash(&id)),
            "restore" => code(self.store.restore(&id)),
            "write" => {
                let content = self.contents[step["content"].as_str().expect("content")].clone().expect("bytes");
                stamped(&self.root.join(name), &content, step["time"].as_u64().expect("time"));
                (Value::Null, None)
            }
            "remove" => {
                let _ = fs::remove_file(self.root.join(name));
                (Value::Null, None)
            }
            "marked" => outcome(self.store.mark_file_written(&id), |mtime| json!(mtime.is_none())),
            "fill" => code(self.store.fill_file_text(&id)),
            "reopen" => {
                self.store = Self::open(self.data, &self.text);
                (Value::Null, None)
            }
            other => panic!("unknown op {other}"),
        }
    }
}

#[test]
fn kind_of_matches_notes_app_for_every_extension_it_knows_and_sniffs_the_rest_the_same_way() {
    let fixture = fixture();
    let starts = table(&fixture["starts"]);
    let answers = fixture["kinds"].as_array().expect("kinds");
    assert!(answers.len() > 1000, "{} kinds compared", answers.len());
    let dir = tempfile::tempdir().expect("dir");
    for (n, answer) in answers.iter().enumerate() {
        let (name, label, kind) = (answer[0].as_str().expect("name"), answer[1].as_str().expect("label"), answer[2].as_str().expect("kind"));
        let file = dir.path().join(n.to_string()).join(name);
        fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
        match (label, &starts[label]) {
            ("dir", _) => fs::create_dir(&file).expect("dir"),
            (_, Some(content)) => fs::write(&file, content).expect("write"),
            (_, None) => {}
        }
        assert_eq!(kind_of(&RealDisk, &file.to_string_lossy()).name(), kind, "{name} holding {label}");
    }
}

#[test]
fn linked_files_are_linked_relinked_refreshed_trashed_and_restored_exactly_as_in_notes_app() {
    let fixture = fixture();
    let contents = table(&fixture["contents"]);
    let text = Arc::new(RecordedText::from(&fixture));
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(cases.len() >= 40, "{} cases", cases.len());
    let mut steps = 0;
    for (c, case) in cases.iter().enumerate() {
        let dir = TempDir::new().expect("dir");
        let root = dir.path().join("files");
        let data = dir.path().join("data");
        fs::create_dir_all(&root).expect("root");
        for planted in case["planted"].as_array().expect("planted") {
            let content = contents[planted[1].as_str().expect("label")].clone().expect("bytes");
            stamped(&root.join(planted[0].as_str().expect("name")), &content, planted[2].as_u64().expect("time"));
        }
        let store = Replay::open(&data, &text);
        let mut replay = Replay { data: &data, text: Arc::clone(&text), contents: &contents, root: root.clone(), store };
        for (i, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            let (result, error) = replay.apply(step);
            let want_error = step["error"].as_str().map(str::to_owned);
            let after = snapshot(&replay.store, &root);
            assert_eq!((error, &result, &after), (want_error, &step["result"], &step["after"]), "case {c} step {i}: {step}");
            steps += 1;
        }
    }
    assert!(steps > 1000, "{steps} steps compared");
}

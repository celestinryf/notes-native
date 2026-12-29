use std::fs;

use notes_core::store::Store;
use serde_json::Value;

#[path = "support/dashboard_library.rs"]
mod dashboard_library;

const FILES: [&str; 3] = ["notes.json", "dashboards.json", "recent.json"];

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/dashboards.json")).expect("fixture parses")
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).expect("json")
}

fn library_file(side: &Value) -> Value {
    parsed(side["notes.json"].as_str().expect("notes.json"))
}

fn temp_dir() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("dashboards-parity-").tempdir().expect("a temp dir")
}

fn boards(store: &Store) -> Vec<Option<notes_core::dashboard::Dashboard>> {
    store.library.folders.iter().map(|f| store.dashboard(&f.id)).collect()
}

#[test]
fn the_library_notes_app_was_given_is_the_one_the_port_saves_today() {
    let dir = temp_dir();
    dashboard_library::save(dir.path());
    let fixture = fixture();
    for name in FILES {
        let mut now = parsed(&fs::read_to_string(dir.path().join(name)).expect("saved"));
        let mut then = parsed(fixture["saved"][name].as_str().expect("recorded"));
        for doc in [&mut now, &mut then] {
            if let Some(fields) = doc.as_object_mut() {
                fields.remove("journalId");
                fields.remove("settings");
            }
        }
        assert_eq!(now, then, "{name} changed: run tools/parity/make-dashboard-fixtures.cjs again");
    }
}

#[test]
fn notes_app_keeps_every_note_and_folder_of_a_library_with_dashboards() {
    let fixture = fixture();
    let (saved, after) = (library_file(&fixture["saved"]), library_file(&fixture["after"]));
    assert_ne!(saved["savedAt"], after["savedAt"], "notes-app wrote the file itself");
    assert_eq!((saved["notes"].as_array().map(Vec::len), saved["folders"].as_array().map(Vec::len)), (Some(7), Some(4)));
    assert_eq!(saved["notes"], after["notes"]);
    assert_eq!(saved["folders"], after["folders"]);
}

#[test]
fn notes_app_leaves_the_dashboard_files_alone_and_the_port_reads_them_back() {
    let fixture = fixture();
    for name in ["dashboards.json", "recent.json"] {
        assert_eq!(fixture["saved"][name], fixture["after"][name], "{name}");
    }
    let (ours, theirs) = (temp_dir(), temp_dir());
    let store = dashboard_library::save(ours.path());
    for name in FILES {
        fs::write(theirs.path().join(name), fixture["after"][name].as_str().expect("recorded")).expect("write");
    }
    let reopened = dashboard_library::open(theirs.path());
    assert_eq!(reopened.settings().theme, "dark");
    assert_eq!(reopened.home(), store.home());
    assert_eq!(boards(&reopened), boards(&store));
}

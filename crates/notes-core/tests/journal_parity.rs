use std::fs;
use std::sync::Arc;

use notes_core::store::Store;
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/journal.json")).expect("fixture parses")
}

fn load(case: &Value) -> (tempfile::TempDir, Store) {
    let dir = tempfile::Builder::new().prefix("journal-parity-").tempdir().expect("a temp dir");
    for (key, name) in [("notesJson", "notes.json"), ("journal", "notes.journal")] {
        if let Some(text) = case[key].as_str() {
            fs::write(dir.path().join(name), text).expect("write");
        }
    }
    let now = case["now"].as_i64().expect("now");
    let store = Store::new(dir.path()).with_clock(Arc::new(move || now)).with_locale(&"en-US".parse().expect("locale")).load();
    (dir, store)
}

#[test]
fn libraries_notes_app_journalled_load_here_exactly_as_notes_app_loads_them() {
    let fixture = fixture();
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(cases.len() >= 40, "only {} cases", cases.len());
    let records: usize = cases.iter().filter_map(|c| c["journal"].as_str()).map(|j| j.matches("\n{\"change\"").count()).sum();
    assert!(records >= 100, "only {records} journal records; the fixture must exercise the replay");
    let mut misses = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        let (_dir, store) = load(case);
        assert_eq!(store.load_error, None, "case {i}");
        let lib = &store.library;
        let got = json!({ "notes": lib.notes, "folders": lib.folders, "vaults": lib.vaults, "settings": lib.settings });
        if got != case["library"] {
            misses.push(format!("case {i}\n  js   {}\n  rust {got}", case["library"]));
        }
    }
    assert!(misses.is_empty(), "{} of {} libraries differ, first:\n{}", misses.len(), cases.len(), misses.first().cloned().unwrap_or_default());
}

#[test]
fn a_library_notes_app_journalled_keeps_saving_here_and_reads_back_whole() {
    let fixture = fixture();
    for case in fixture["cases"].as_array().expect("cases").iter().filter(|c| c["journal"].as_str().is_some_and(|j| j.contains("\n{\"change\""))).take(5) {
        let (dir, mut store) = load(case);
        let kept = store.library.clone();
        store.set_settings(&json!({ "theme": "dark" })).expect("a save on top of notes-app's journal");
        let now = case["now"].as_i64().expect("now");
        let reopened = Store::new(dir.path()).with_clock(Arc::new(move || now)).with_locale(&"en-US".parse().expect("locale")).load();
        assert_eq!(reopened.library.notes, kept.notes);
        assert_eq!(reopened.settings().theme, "dark");
    }
}

use std::collections::HashSet;

use notes_core::note_index::{IndexChange, IndexNote, NoteIndex};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/index.json")).expect("fixture parses")
}

fn text(v: &Value) -> String {
    v.as_str().expect("a string").to_owned()
}

fn texts(v: &Value) -> Vec<String> {
    v.as_array().expect("a list").iter().map(text).collect()
}

fn notes(v: &Value) -> Vec<IndexNote> {
    v.as_array().expect("notes").iter().map(|n| IndexNote { id: text(&n["id"]), title: text(&n["title"]), body: text(&n["body"]), tags: texts(&n["tags"]) }).collect()
}

fn answer(list: Option<Vec<String>>) -> Value {
    list.map_or(Value::Null, |mut ids| {
        ids.sort();
        json!(ids)
    })
}

fn run(index: &mut NoteIndex, file: &std::path::Path, step: &Value) -> Value {
    match step["op"].as_str().expect("op") {
        "sync" => {
            let mut seen = HashSet::new();
            let changed: Vec<usize> = step["parts"].as_array().expect("parts").iter().map(|part| index.sync_part(&notes(part), &mut seen).expect("sync part")).collect();
            let removed = index.remove_unseen(&seen).expect("remove unseen");
            json!({ "changed": changed, "removed": removed })
        }
        "apply" => {
            let change = IndexChange { notes: notes(&step["change"]["notes"]), dropped: texts(&step["change"]["dropped"]) };
            index.apply(&change, step["purge"].as_bool().expect("purge")).expect("apply");
            Value::Null
        }
        "purge" => json!(index.purge_if_pending().expect("purge")),
        "reopen" => {
            *index = NoteIndex::open(file).expect("reopen");
            Value::Null
        }
        op => panic!("unknown step {op}"),
    }
}

#[test]
fn the_index_answers_every_query_and_link_question_as_notes_app_does_after_every_step() {
    let fixture = fixture();
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(cases.len() >= 8, "only {} cases", cases.len());
    let mut misses = Vec::new();
    let mut narrowed = 0;
    let mut linked = 0;
    for (c, case) in cases.iter().enumerate() {
        let dir = tempfile::Builder::new().prefix("index-parity-").tempdir().expect("a temp dir");
        let file = dir.path().join("search-index.sqlite");
        let mut index = NoteIndex::open(&file).expect("open");
        let queries = texts(&case["queries"]);
        for (s, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            let result = run(&mut index, &file, step);
            let mut check = |what: String, got: Value, want: &Value| {
                if &got != want {
                    misses.push(format!("case {c} step {s} {what}\n  js   {want}\n  rust {got}"));
                }
            };
            check("result".to_owned(), result, &step["result"]);
            let answers = &step["answers"];
            check("size".to_owned(), json!(index.size()), &answers["size"]);
            for (q, query) in queries.iter().enumerate() {
                let got = answer(index.candidates(query).expect("candidates"));
                narrowed += usize::from(got.as_array().is_some_and(|ids| !ids.is_empty()));
                check(format!("candidates for {query:?}"), got, &answers["candidates"][q]);
            }
            for (p, probe) in step["probes"].as_array().expect("probes").iter().enumerate() {
                let id = text(&probe[0]);
                let got = answer(index.incoming(&id, &texts(&probe[1])).expect("incoming"));
                linked += usize::from(got.as_array().is_some_and(|ids| !ids.is_empty()));
                check(format!("incoming for {probe}"), got, &answers["incoming"][p]);
            }
        }
    }
    assert!(narrowed >= 1000, "only {narrowed} narrowed answers; the fixture must exercise the index");
    assert!(linked >= 300, "only {linked} link answers; the fixture must exercise incoming links");
    assert!(misses.is_empty(), "{} answers differ, first:\n{}", misses.len(), misses.iter().take(5).cloned().collect::<Vec<_>>().join("\n"));
}

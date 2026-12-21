use std::collections::HashSet;
use std::fs;
use std::sync::Arc;

use notes_core::store::Store;
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/related.json")).expect("fixture parses")
}

fn load(case: &Value, placeholder: &str) -> (tempfile::TempDir, Store) {
    let dir = tempfile::Builder::new().prefix("related-parity-").tempdir().expect("a temp dir");
    let root = serde_json::to_string(&dir.path().to_string_lossy()).expect("root");
    let library = case["library"].to_string().replace(placeholder, &root[1..root.len() - 1]);
    fs::write(dir.path().join("notes.json"), library).expect("write the library");
    let store = Store::new(dir.path()).with_clock(Arc::new(|| 1_765_700_000_000)).with_locale(&"en-US".parse().expect("locale")).load();
    (dir, store)
}

fn texts(v: &Value) -> Vec<String> {
    v.as_array().expect("a list").iter().map(|t| t.as_str().expect("a string").to_owned()).collect()
}

#[test]
fn related_notes_and_vault_links_answer_as_notes_app_does_for_every_note() {
    let fixture = fixture();
    let placeholder = fixture["root"].as_str().expect("root");
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(cases.len() >= 40, "only {} cases", cases.len());
    let mut misses = Vec::new();
    let mut found = [0_usize; 3];
    for (c, case) in cases.iter().enumerate() {
        let (_dir, store) = load(case, placeholder);
        assert_eq!(store.load_error, None, "case {c}");
        assert_eq!(store.library.notes.len(), case["library"]["notes"].as_array().map_or(0, Vec::len), "case {c} keeps every note");
        let mut check = |what: String, got: Value, want: &Value| {
            if &got != want {
                misses.push(format!("case {c} {what}\n  js   {want}\n  rust {got}"));
            }
        };
        for r in case["answers"]["related"].as_array().expect("related") {
            let id = r["id"].as_str().expect("id");
            let limit = r["limit"].as_u64().and_then(|l| usize::try_from(l).ok());
            let plain = store.related(id, limit, None);
            if let Some(p) = &plain {
                found[0] += p.outgoing.len() + p.incoming.len() + p.by_tags.len();
            }
            check(format!("related {id}"), json!(plain), &r["plain"]);
            let linking: HashSet<String> = texts(&r["linking"]).into_iter().collect();
            check(format!("related {id} narrowed"), json!(store.related(id, limit, Some(&linking))), &r["narrowed"]);
        }
        for w in case["answers"]["wiki"].as_array().expect("wiki") {
            let id = w["id"].as_str().expect("id");
            let got = store.resolve_wiki_links(id, &texts(&w["names"]));
            found[1] += got.iter().flatten().count();
            check(format!("resolveWikiLinks {id}"), json!(got), &w["answer"]);
        }
        for l in case["answers"]["linkFor"].as_array().expect("linkFor") {
            let (source, target) = (l["source"].as_str().expect("source"), l["target"].as_str().expect("target"));
            let got = store.wiki_link_for(source, target);
            found[2] += usize::from(got.is_some());
            check(format!("wikiLinkFor {source} {target}"), json!(got), &l["answer"]);
        }
    }
    assert!(found[0] >= 1000 && found[1] >= 500 && found[2] >= 150, "the fixture must exercise every rule, found {found:?}");
    assert!(misses.is_empty(), "{} answers differ, first:\n{}", misses.len(), misses.iter().take(5).cloned().collect::<Vec<_>>().join("\n"));
}

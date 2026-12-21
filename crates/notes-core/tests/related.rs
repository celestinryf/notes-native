use std::collections::HashSet;
use std::fs;
use std::sync::Arc;

use notes_core::store::{Related, RelatedItem, Store};
use notes_core::vault_links::{link_names_of, name_hints};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};
use tempfile::TempDir;

struct Library {
    dir: TempDir,
}

impl Library {
    fn new() -> Self {
        Self { dir: tempfile::Builder::new().prefix("related-").tempdir().expect("a temp dir") }
    }

    fn path(&self, rel: &str) -> String {
        self.dir.path().join(rel).to_string_lossy().into_owned()
    }

    fn vault(&self, id: &str) -> Value {
        json!({ "id": id, "name": id, "path": self.path(id), "remote": "", "autoSync": false, "syncMinutes": 0, "createdAt": 1 })
    }

    fn file(&self, id: &str, vault: &str, rel: &str, body: &str) -> Value {
        json!({ "id": id, "title": "", "body": body, "vaultId": vault, "filePath": self.path(&format!("{vault}/{rel}")), "fileKind": "text", "createdAt": 1, "updatedAt": 1 })
    }

    fn open(&self, notes: &[Value]) -> Store {
        let doc = json!({ "schemaVersion": 2, "notes": notes, "folders": [], "vaults": [self.vault("v1"), self.vault("v2")], "settings": {} });
        fs::write(self.dir.path().join("notes.json"), doc.to_string()).expect("write the library");
        Store::new(self.dir.path()).with_clock(Arc::new(|| 1_000_000)).with_locale(&"en-US".parse().expect("locale")).load()
    }
}

fn app(id: &str, body: &str) -> Value {
    json!({ "id": id, "title": "", "body": body, "createdAt": 1, "updatedAt": 1 })
}

fn ids(items: &[RelatedItem]) -> Vec<&str> {
    items.iter().map(|i| i.id.as_str()).collect()
}

fn related(store: &Store, id: &str) -> Related {
    store.related(id, None, None).expect("the note exists")
}

const A: &str = "aaaaaaaa-0001";
const B: &str = "bbbbbbbb-0002";
const C: &str = "cccccccc-0003";
const D: &str = "dddddddd-0004";

#[test]
fn a_note_link_in_any_case_counts_both_ways() {
    let lib = Library::new();
    let store = lib.open(&[app(A, "see NOTE://BBBBBBBB-0002 here"), app(B, "plain"), app(C, "and note://bbbbbbbb-0002")]);
    assert_eq!(ids(&related(&store, A).outgoing), vec![B]);
    assert_eq!(ids(&related(&store, B).incoming), vec![A, C]);
    assert_eq!(ids(&related(&store, C).incoming), Vec::<&str>::new());
}

#[test]
fn a_link_to_a_note_that_is_gone_is_shown_as_a_deleted_note() {
    let lib = Library::new();
    let store = lib.open(&[app(A, "see note://eeeeeeee-0009")]);
    let out = related(&store, A).outgoing;
    assert_eq!(out, vec![RelatedItem { id: "eeeeeeee-0009".to_owned(), title: "Deleted note".to_owned(), trashed: None, locked: None, missing: Some(true), shared_tags: None }]);
    assert_eq!(json!(out[0]), json!({ "id": "eeeeeeee-0009", "title": "Deleted note", "missing": true }));
}

#[test]
fn a_trashed_note_that_links_here_is_left_out() {
    let lib = Library::new();
    let mut trashed = app(C, "note://bbbbbbbb-0002");
    trashed["trashedAt"] = json!(5);
    let store = lib.open(&[app(A, "note://bbbbbbbb-0002"), app(B, "target"), trashed]);
    assert_eq!(ids(&related(&store, B).incoming), vec![A]);
}

#[test]
fn a_wikilink_from_another_vault_is_ignored() {
    let lib = Library::new();
    let store = lib.open(&[lib.file(A, "v1", "Plan.md", "# Plan"), lib.file(B, "v1", "Other.md", "[[Plan]]"), lib.file(C, "v2", "Far.md", "[[Plan]] and [p](../v1/Plan.md)")]);
    assert_eq!(ids(&related(&store, A).incoming), vec![B]);
    assert_eq!(ids(&related(&store, C).outgoing), Vec::<&str>::new());
    assert_eq!(store.resolve_wiki_links(C, &["plan".to_owned()]), vec![None]);
}

#[test]
fn an_ambiguous_wikilink_prefers_the_same_folder_then_the_shortest_path_then_the_first_by_name() {
    let lib = Library::new();
    let store = lib.open(&[
        lib.file(A, "v1", "deep/er/Plan.md", ""),
        lib.file(B, "v1", "sub/Plan.md", ""),
        lib.file(C, "v1", "zzz/Plan.md", ""),
        lib.file(D, "v1", "deep/er/Source.md", "[[Plan]]"),
        lib.file("eeeeeeee-0005", "v1", "Top.md", "[[Plan]] [[deep/er/plan]]"),
    ]);
    assert_eq!(store.resolve_wiki_links(D, &["plan".to_owned()]), vec![Some(A.to_owned())], "the same folder wins");
    assert_eq!(
        store.resolve_wiki_links("eeeeeeee-0005", &["plan".to_owned(), "deep/er/plan".to_owned()]),
        vec![Some(B.to_owned()), Some(A.to_owned())],
        "shortest path, then first by name, unless the path says"
    );
    assert_eq!(store.wiki_link_for("eeeeeeee-0005", B).as_deref(), Some("Plan"));
    assert_eq!(store.wiki_link_for("eeeeeeee-0005", A).as_deref(), Some("deep/er/Plan"), "the bare name would pick another note");
}

#[test]
fn a_percent_encoded_markdown_link_counts() {
    let lib = Library::new();
    let store = lib.open(&[lib.file(A, "v1", "Meeting (draft) #2.md", ""), lib.file(B, "v1", "Index.md", "[m](Meeting%20%28draft%29%20%232.md)")]);
    assert_eq!(ids(&related(&store, B).outgoing), vec![A]);
    assert_eq!(ids(&related(&store, A).incoming), vec![B]);
    assert_eq!(name_hints(store.get(A).expect("a")), Some(vec!["meeting".to_owned()]));
    assert_eq!(link_names_of(store.get(A).expect("a")), vec!["meeting (draft) #2.md".to_owned(), "meeting (draft) #2".to_owned()]);
}

#[test]
fn notes_sharing_tags_sort_by_how_many_they_share_then_newest_and_stop_at_the_limit() {
    let lib = Library::new();
    let tagged = |id: &str, tags: &[&str], updated: i64| json!({ "id": id, "title": id, "body": "", "tags": tags, "createdAt": 1, "updatedAt": updated });
    let mut notes = vec![tagged(A, &["work", "home"], 1), tagged(B, &["work"], 50), tagged(C, &["work", "home"], 10), tagged(D, &["home"], 90)];
    notes.extend((0..6).map(|i| tagged(&format!("ffffffff-{i:04}"), &["work"], 20 + i)));
    let store = lib.open(&notes);
    let by_tags = related(&store, A).by_tags;
    assert_eq!(ids(&by_tags), vec![C, D, B, "ffffffff-0005", "ffffffff-0004"]);
    assert_eq!(by_tags[0].shared_tags.as_deref(), Some(&["work".to_owned(), "home".to_owned()][..]));
    assert_eq!(store.related(A, Some(2), None).expect("a").by_tags.len(), 2);
    assert_eq!(store.related(A, Some(0), None).expect("a").by_tags.len(), 5, "no limit means five");
    assert_eq!(store.related(A, Some(20), None).expect("a").by_tags.len(), 9);
    assert_eq!(store.related("missing", None, None), None);
}

#[test]
fn narrowing_by_the_notes_that_really_link_here_changes_nothing() {
    let lib = Library::new();
    let store = lib.open(&[
        lib.file(A, "v1", "Plan.md", "[[Other]]"),
        lib.file(B, "v1", "Other.md", "[[Plan]] note://dddddddd-0004"),
        lib.file(C, "v1", "sub/Third.md", "[up](../Plan.md)"),
        app(D, "note://aaaaaaaa-0001"),
    ]);
    for id in [A, B, C, D] {
        let plain = related(&store, id);
        let linking: HashSet<String> = plain.incoming.iter().map(|i| i.id.clone()).collect();
        assert_eq!(store.related(id, None, Some(&linking)), Some(plain), "for {id}");
    }
}

#[test]
fn a_locked_note_counts_as_having_no_text() {
    let lib = Library::new();
    let mut locked = app(A, "note://bbbbbbbb-0002");
    locked["lock"] = json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" });
    let store = lib.open(&[locked, app(B, "target")]);
    assert_eq!(ids(&related(&store, B).incoming), Vec::<&str>::new());
    assert_eq!(related(&store, A).outgoing, Vec::new());
}

fn library_notes(lib: &Library, picks: &[(u8, u8, u8, u8)]) -> Vec<Value> {
    let ids: Vec<String> = (0..picks.len()).map(|i| format!("{i:08x}-0000")).collect();
    let files = ["Plan.md", "sub/Plan.md", "Report.md", "a b/Notes.md", "x.y"];
    picks
        .iter()
        .enumerate()
        .map(|(i, &(kind, link, target, tag))| {
            let other = &ids[usize::from(target) % ids.len()];
            let file = files[usize::from(link) % files.len()];
            let stem = file.rsplit('/').next().unwrap_or(file).trim_end_matches(".md");
            let body = match link % 4 {
                0 => format!("note://{other}"),
                1 => format!("[[{stem}]]"),
                2 => format!("[l]({})", file.replace(' ', "%20")),
                _ => "plain".to_owned(),
            };
            let mut note = if kind % 3 == 0 {
                app(&ids[i], &body)
            } else {
                lib.file(&ids[i], if kind % 3 == 1 { "v1" } else { "v2" }, &format!("{i}/{}", files[usize::from(kind) % files.len()]), &body)
            };
            let tag = ["work", "home", "ideas"][usize::from(tag) % 3];
            note["tags"] = json!([tag]);
            if kind % 7 == 6 {
                note["trashedAt"] = json!(5);
            }
            note
        })
        .collect()
}

proptest! {
    #![proptest_config(Config { cases: 64, rng_seed: RngSeed::Fixed(0x2026_1222), failure_persistence: None, ..Config::default() })]

    #[test]
    fn related_never_lists_the_note_itself_and_by_tags_never_repeats_a_link(picks in prop::collection::vec(any::<(u8, u8, u8, u8)>(), 1..16)) {
        let lib = Library::new();
        let store = lib.open(&library_notes(&lib, &picks));
        for n in &store.library.notes {
            let r = related(&store, &n.id);
            let linked: HashSet<&str> = ids(&r.outgoing).into_iter().chain(ids(&r.incoming)).collect();
            for list in [&r.outgoing, &r.incoming, &r.by_tags] {
                prop_assert!(!ids(list).contains(&n.id.as_str()));
            }
            prop_assert!(ids(&r.by_tags).iter().all(|id| !linked.contains(id)));
            for both in ids(&r.incoming).into_iter().filter(|id| ids(&r.outgoing).contains(id)) {
                prop_assert!(ids(&related(&store, both).outgoing).contains(&n.id.as_str()), "{} is in both lists only when the links go both ways", both);
            }
            let linking: HashSet<String> = r.incoming.iter().map(|i| i.id.clone()).collect();
            prop_assert_eq!(store.related(&n.id, None, Some(&linking)), Some(r));
        }
    }
}

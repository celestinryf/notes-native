use std::collections::HashSet;
use std::fs;
use std::sync::Arc;

use notes_core::sorting::SortKey;
use notes_core::store::{FolderNode, OutlineRow, Store, TreeOutline};
use notes_core::tree_items::{Heading, TreeInput, TreeItem, tree_items};
use serde_json::{Map, Value, json};
use tempfile::TempDir;

fn fixture() -> Value {
    serde_json::from_str(&fs::read_to_string("tests/fixtures/tree.json").expect("fixture")).expect("json")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().expect("a list").iter().map(|s| s.as_str().expect("a string").to_owned()).collect()
}

fn by_ids(outline: &TreeOutline) -> Value {
    let mut rows = Map::new();
    let mut ids = |list: &[OutlineRow]| -> Value {
        list.iter()
            .map(|row| {
                rows.insert(row.id.clone(), serde_json::to_value(row).expect("serializes"));
                Value::String(row.id.clone())
            })
            .collect()
    };
    let notes: Map<String, Value> = outline.notes.iter().map(|(key, list)| (key.clone(), ids(list))).collect();
    let pinned = ids(&outline.pinned);
    json!({ "notes": notes, "pinned": pinned, "rows": rows })
}

fn find<'a>(tree: &'a [FolderNode], id: &str) -> Option<&'a FolderNode> {
    tree.iter().find_map(|n| if n.id == id { Some(n) } else { find(&n.children, id) })
}

fn compact(item: &TreeItem<'_>) -> Value {
    let mut v = serde_json::to_value(item).expect("serializes");
    match item {
        TreeItem::Folder { node, .. } => v["node"] = json!(node.id),
        TreeItem::Note { note, .. } => v["note"] = json!(note.id),
        TreeItem::Heading { .. } | TreeItem::More { .. } => {}
    }
    v
}

fn replay(case: &Value) -> Value {
    let dir = TempDir::new().expect("a temp dir");
    fs::write(dir.path().join("notes.json"), case["library"].to_string()).expect("write notes.json");
    let store = Store::new(dir.path()).with_clock(Arc::new(|| 1_000_000)).with_locale(&"en-US".parse().expect("locale")).load();
    let sort = case["sort"].as_str().map(SortKey::from_name);
    let folders = case["folders"].as_array().map(|_| strings(&case["folders"]));
    let outline = store.outline(sort, folders.as_deref());
    let tree = store.folder_tree();
    let input = &case["input"];
    let set = |key: &str| -> HashSet<String> { strings(&input[key]).into_iter().collect() };
    let (open, show_all, here) = (set("open"), set("showAll"), set("here"));
    let headings: Vec<Heading> = input["headings"]
        .as_array()
        .expect("headings")
        .iter()
        .map(|h| Heading { level: usize::try_from(h["level"].as_u64().expect("a level")).expect("a small level"), text: h["text"].as_str().expect("text").to_owned() })
        .collect();
    let result = tree_items(TreeInput {
        outline: &outline,
        tree: &tree,
        scope: input["scope"].as_str().map(|id| find(&tree, id).expect("the scope folder")),
        open: &open,
        show_all: &show_all,
        here: &here,
        revealing: input["revealing"].as_bool().expect("revealing"),
        current_id: input["currentId"].as_str(),
        active_key: input["activeKey"].as_str(),
        headings: &headings,
    });
    json!({
        "outline": by_ids(&outline),
        "tree": tree,
        "items": result.items.iter().map(compact).collect::<Vec<_>>(),
        "active": result.active.map_or(-1, |at| i64::try_from(at).expect("an index")),
        "revealed": result.revealed,
    })
}

#[test]
fn the_outline_and_the_tree_rows_match_notes_app_for_every_seeded_library() {
    let fixture = fixture();
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(cases.len() >= 300, "only {} cases", cases.len());
    let mut misses = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        let got = replay(case);
        for part in ["outline", "tree", "items", "active", "revealed"] {
            if got[part] != case[part] {
                misses.push(format!("case {i} {part}\n  js   {}\n  rust {}", case[part], got[part]));
            }
        }
    }
    assert!(misses.is_empty(), "{} of {} cases differ, first:\n{}", misses.len(), cases.len(), misses.iter().take(3).cloned().collect::<Vec<_>>().join("\n"));
}

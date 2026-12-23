use notes_app::folder_tree::{FolderTree, TreeKey};
use notes_core::store::FolderNode;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn node(id: &str, parent: Option<&str>, depth: usize, children: Vec<FolderNode>) -> FolderNode {
    FolderNode {
        id: id.to_owned(),
        name: id.to_owned(),
        parent_id: parent.map(str::to_owned),
        depth,
        count: 0,
        total: 0,
        children,
        vault_id: None,
        is_vault_root: false,
        book: false,
    }
}

fn sample() -> FolderTree {
    FolderTree::new(vec![
        node("a", None, 0, vec![node("a1", Some("a"), 1, vec![node("a1x", Some("a1"), 2, vec![])]), node("a2", Some("a"), 1, vec![])]),
        node("b", None, 0, vec![node("b1", Some("b"), 1, vec![node("b1x", Some("b1"), 2, vec![])])]),
        node("c", None, 0, vec![]),
    ])
}

fn visible(tree: &FolderTree) -> Vec<&str> {
    tree.visible().into_iter().map(|n| n.id.as_str()).collect()
}

#[test]
fn a_new_tree_shows_only_its_roots_closed() {
    let tree = sample();
    assert_eq!(visible(&tree), ["a", "b", "c"]);
    assert!(tree.open_path().is_empty());
}

#[test]
fn opening_a_folder_keeps_its_parents_open() {
    let mut tree = sample();
    tree.open("a1");
    assert_eq!(tree.open_path(), ["a", "a1"]);
    assert!(tree.is_open("a") && tree.is_open("a1"));
    assert_eq!(visible(&tree), ["a", "a1", "a1x", "a2", "b", "c"]);
}

#[test]
fn opening_a_folder_closes_its_cousins() {
    let mut tree = sample();
    tree.open("a1");
    tree.open("b1");
    assert_eq!(tree.open_path(), ["b", "b1"]);
    assert!(!tree.is_open("a") && !tree.is_open("a1"));
    assert_eq!(visible(&tree), ["a", "b", "b1", "b1x", "c"]);
    tree.open("a");
    assert_eq!(tree.open_path(), ["a"], "opening a sibling's parent closes the other branch too");
}

#[test]
fn closing_a_folder_closes_everything_under_it_and_keeps_its_parents() {
    let mut tree = sample();
    tree.open("a1");
    tree.close("a1");
    assert_eq!(tree.open_path(), ["a"]);
    tree.open("a1");
    tree.close("a");
    assert!(tree.open_path().is_empty());
    assert_eq!(visible(&tree), ["a", "b", "c"]);
}

#[test]
fn closing_or_opening_a_folder_that_is_not_there_changes_nothing() {
    let mut tree = sample();
    tree.open("a1");
    tree.open("missing");
    tree.close("b");
    tree.close("missing");
    assert_eq!(tree.open_path(), ["a", "a1"]);
}

#[test]
fn a_folder_with_no_children_is_never_open() {
    let mut tree = sample();
    tree.open("c");
    assert!(!tree.is_open("c"));
    assert!(!tree.has_children("c"));
    assert_eq!(visible(&tree), ["a", "b", "c"]);
}

#[test]
fn path_to_and_parent_follow_the_tree() {
    let tree = sample();
    assert_eq!(tree.path_to("b1x"), ["b", "b1", "b1x"]);
    assert!(tree.path_to("missing").is_empty());
    assert_eq!(tree.parent("a1x"), Some("a1"));
    assert_eq!(tree.parent("a"), None);
}

#[test]
fn left_on_an_open_folder_closes_it_and_keeps_the_row() {
    let mut tree = sample();
    tree.open("a1");
    assert_eq!(tree.key("a1", TreeKey::Left).as_deref(), Some("a1"));
    assert_eq!(tree.open_path(), ["a"]);
}

#[test]
fn left_on_a_closed_folder_moves_to_its_parent_and_on_a_root_stays() {
    let mut tree = sample();
    tree.open("a1");
    assert_eq!(tree.key("a1x", TreeKey::Left).as_deref(), Some("a1"));
    assert_eq!(tree.key("a2", TreeKey::Left).as_deref(), Some("a"));
    assert_eq!(tree.open_path(), ["a", "a1"], "moving out closes nothing");
    assert_eq!(tree.key("c", TreeKey::Left).as_deref(), Some("c"));
}

#[test]
fn right_on_a_closed_folder_opens_it_and_keeps_the_row() {
    let mut tree = sample();
    assert_eq!(tree.key("b", TreeKey::Right).as_deref(), Some("b"));
    assert_eq!(tree.open_path(), ["b"]);
}

#[test]
fn right_on_an_open_folder_moves_to_its_first_child() {
    let mut tree = sample();
    tree.open("a");
    assert_eq!(tree.key("a", TreeKey::Right).as_deref(), Some("a1"));
    assert_eq!(tree.open_path(), ["a"]);
}

#[test]
fn right_on_a_folder_with_no_children_stays() {
    let mut tree = sample();
    assert_eq!(tree.key("c", TreeKey::Right).as_deref(), Some("c"));
    assert!(tree.open_path().is_empty());
}

#[test]
fn up_and_down_walk_every_visible_row_and_stop_at_the_ends() {
    let mut tree = sample();
    tree.open("a1");
    let rows: Vec<String> = visible(&tree).into_iter().map(str::to_owned).collect();
    let mut at = rows[0].clone();
    let mut walked = vec![at.clone()];
    for _ in 0..rows.len() + 2 {
        at = tree.key(&at, TreeKey::Down).expect("a visible row");
        if walked.last() != Some(&at) {
            walked.push(at.clone());
        }
    }
    assert_eq!(walked, rows, "down visits every row once in order");
    assert_eq!(tree.key(&at, TreeKey::Down).as_deref(), Some("c"), "down stops at the last row");
    let mut back = vec![at.clone()];
    for _ in 0..rows.len() + 2 {
        at = tree.key(&at, TreeKey::Up).expect("a visible row");
        if back.last() != Some(&at) {
            back.push(at.clone());
        }
    }
    back.reverse();
    assert_eq!(back, rows, "up visits every row once in reverse");
    assert_eq!(tree.key(&at, TreeKey::Up).as_deref(), Some("a"), "up stops at the first row");
}

#[test]
fn home_and_end_jump_to_the_first_and_last_rows() {
    let mut tree = sample();
    tree.open("b1");
    assert_eq!(tree.key("b1", TreeKey::Home).as_deref(), Some("a"));
    assert_eq!(tree.key("a", TreeKey::End).as_deref(), Some("c"));
}

#[test]
fn a_key_on_a_row_that_is_not_shown_does_nothing() {
    let mut tree = sample();
    assert_eq!(tree.key("a1", TreeKey::Down), None);
    assert_eq!(tree.key("missing", TreeKey::Right), None);
    assert!(tree.open_path().is_empty());
}

#[test]
fn the_tree_keys_are_named_as_gpui_names_them() {
    let named = [("up", TreeKey::Up), ("down", TreeKey::Down), ("left", TreeKey::Left), ("right", TreeKey::Right), ("home", TreeKey::Home), ("end", TreeKey::End)];
    for (name, key) in named {
        assert_eq!(TreeKey::named(name), Some(key));
    }
    assert_eq!(TreeKey::named("enter"), None);
    assert_eq!(TreeKey::named("a"), None);
}

#[derive(Debug, Clone)]
enum Action {
    Open(usize),
    Close(usize),
}

fn forest(parents: &[Option<usize>]) -> FolderTree {
    fn build(parents: &[Option<usize>], parent: Option<usize>, depth: usize) -> Vec<FolderNode> {
        parents
            .iter()
            .enumerate()
            .filter(|(_, p)| **p == parent)
            .map(|(i, _)| node(&format!("f{i}"), parent.map(|p| format!("f{p}")).as_deref(), depth, build(parents, Some(i), depth + 1)))
            .collect()
    }
    FolderTree::new(build(parents, None, 0))
}

fn parents() -> impl Strategy<Value = Vec<Option<usize>>> {
    (1usize..24).prop_flat_map(|n| (0..n).map(|i| if i == 0 { Just(None).boxed() } else { prop::option::of(0..i).boxed() }).collect::<Vec<_>>())
}

fn actions(n: usize) -> impl Strategy<Value = Vec<Action>> {
    prop::collection::vec(prop_oneof![(0..n).prop_map(Action::Open), (0..n).prop_map(Action::Close)], 0..60)
}

proptest! {
    #![proptest_config(Config { cases: 512, rng_seed: RngSeed::Fixed(0x2026_1230), failure_persistence: None, ..Config::default() })]

    #[test]
    fn after_any_opens_and_closes_one_path_is_open_and_it_holds_the_last_opened_folder((parents, actions) in parents().prop_flat_map(|p| { let n = p.len(); (Just(p), actions(n)) })) {
        let mut tree = forest(&parents);
        let mut last: Option<String> = None;
        for action in actions {
            match action {
                Action::Open(i) => {
                    let id = format!("f{i}");
                    tree.open(&id);
                    last = Some(id);
                }
                Action::Close(i) => {
                    let id = format!("f{i}");
                    let was_open = tree.open_path().contains(&id);
                    tree.close(&id);
                    if was_open && last.as_ref().is_some_and(|l| tree.path_to(l).contains(&id)) {
                        last = None;
                    }
                }
            }
            let path = tree.open_path();
            if let Some(first) = path.first() {
                prop_assert_eq!(tree.parent(first), None, "the path starts at a root");
            }
            for pair in path.windows(2) {
                prop_assert_eq!(tree.parent(&pair[1]), Some(pair[0].as_str()), "each folder on the path is a child of the one before");
            }
            if let Some(last) = &last {
                prop_assert_eq!(path.last(), Some(last), "the last opened folder ends the open path");
            }
            let open: Vec<&str> = tree.visible().into_iter().filter(|n| tree.is_open(&n.id)).map(|n| n.id.as_str()).collect();
            prop_assert!(open.iter().all(|id| path.iter().any(|p| p == id)), "every open row is on the one path");
        }
    }
}

#[test]
fn replacing_the_roots_keeps_the_open_path_that_still_exists() {
    let mut tree = sample();
    tree.open("a1");
    assert_eq!(tree.open_path(), ["a", "a1"]);
    tree.replace(sample().roots().to_vec());
    assert_eq!(tree.open_path(), ["a", "a1"]);
    tree.replace(vec![node("a", None, 0, vec![node("a2", Some("a"), 1, vec![])]), node("c", None, 0, vec![])]);
    assert_eq!(tree.open_path(), ["a"], "the open path stops where the folders end");
    tree.replace(vec![node("c", None, 0, vec![])]);
    assert!(tree.open_path().is_empty());
    assert_eq!(visible(&tree), ["c"]);
}

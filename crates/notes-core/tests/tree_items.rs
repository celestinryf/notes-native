use std::collections::{BTreeMap, HashSet};

use notes_core::store::{FolderNode, OutlineRow, TreeOutline};
use notes_core::tree_items::{AWAY_KEY, Heading, TREE_NOTE_LIMIT, TreeInput, TreeItem, TreeItems, choose_active, level_key, tree_items};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn note(id: &str, folder_id: Option<&str>, pinned: bool) -> OutlineRow {
    OutlineRow {
        home: true,
        id: id.to_owned(),
        title: id.to_owned(),
        folder_id: folder_id.map(str::to_owned),
        pinned,
        locked: false,
        unlocked: false,
        sticky: false,
        file_kind: None,
        file_path: None,
        remind_at: None,
        live: None,
        created_at: 1,
        updated_at: 1,
    }
}

fn folder(id: &str, count: usize) -> FolderNode {
    FolderNode { id: id.to_owned(), name: id.to_owned(), parent_id: None, depth: 0, count, total: count, children: Vec::new(), vault_id: None, is_vault_root: false, book: false }
}

fn notes(n: usize, folder_id: Option<&str>, from: usize) -> Vec<OutlineRow> {
    (0..n).map(|i| note(&format!("n{}", i + from), folder_id, false)).collect()
}

fn set(keys: &[&str]) -> HashSet<String> {
    keys.iter().map(|k| (*k).to_owned()).collect()
}

fn outline(groups: &[(&str, Vec<OutlineRow>)], pinned: Vec<OutlineRow>) -> TreeOutline {
    TreeOutline { notes: groups.iter().map(|(k, rows)| ((*k).to_owned(), rows.clone())).collect::<BTreeMap<_, _>>(), pinned }
}

#[derive(Default)]
struct Case {
    outline: TreeOutline,
    tree: Vec<FolderNode>,
    scope: Option<FolderNode>,
    open: HashSet<String>,
    show_all: HashSet<String>,
    here: HashSet<String>,
    revealing: bool,
    current_id: Option<String>,
    active_key: Option<String>,
    headings: Vec<Heading>,
}

impl Case {
    fn run(&self) -> TreeItems<'_> {
        tree_items(TreeInput {
            outline: &self.outline,
            tree: &self.tree,
            scope: self.scope.as_ref(),
            open: &self.open,
            show_all: &self.show_all,
            here: &self.here,
            revealing: self.revealing,
            current_id: self.current_id.as_deref(),
            active_key: self.active_key.as_deref(),
            headings: &self.headings,
        })
    }
}

fn kinds(items: &[TreeItem<'_>]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            TreeItem::More { hidden, .. } => format!("more:{hidden}"),
            TreeItem::Note { .. } => "note".to_owned(),
            TreeItem::Folder { .. } => "folder".to_owned(),
            TreeItem::Heading { .. } => "heading".to_owned(),
        })
        .collect()
}

fn expect(parts: &[(&str, usize)]) -> Vec<String> {
    parts.iter().flat_map(|(kind, n)| std::iter::repeat_n((*kind).to_owned(), *n)).collect()
}

fn note_of<'a>(item: &'a TreeItem<'_>) -> &'a OutlineRow {
    match item {
        TreeItem::Note { note, .. } => note,
        other => panic!("not a note: {other:?}"),
    }
}

fn one_folder(id: &str, count: usize, rows: Vec<OutlineRow>) -> Case {
    Case { tree: vec![folder(id, count)], open: set(&[id]), outline: outline(&[(id, rows)], Vec::new()), ..Case::default() }
}

#[test]
fn an_open_folder_shows_ten_notes_then_one_more_row_counting_the_rest() {
    let case = one_folder("f", 25, notes(25, Some("f"), 1));
    let items = case.run().items;
    assert_eq!(TREE_NOTE_LIMIT, 10);
    assert_eq!(kinds(&items), expect(&[("folder", 1), ("note", 10), ("more:15", 1)]));
    let more = items.last().expect("a more row");
    assert_eq!(more.key(), "m:f");
    let TreeItem::More { folder_id, .. } = more else { panic!("not a more row") };
    assert_eq!(*folder_id, Some("f"));
    assert_eq!(more.placed().depth, 1, "the row sits with the notes it stands for");
    assert_eq!(more.placed().pos_in_set, 0, "the row is not counted among the notes");
    assert_eq!(items[1].placed().set_size, 10, "the set counts the notes shown, not the row");
}

#[test]
fn ten_notes_or_fewer_need_no_more_row_a_folder_marked_show_all_lists_every_note() {
    assert_eq!(kinds(&one_folder("f", 10, notes(10, Some("f"), 1)).run().items), expect(&[("folder", 1), ("note", 10)]));
    let all = Case { show_all: set(&["f"]), ..one_folder("f", 25, notes(25, Some("f"), 1)) };
    assert_eq!(kinds(&all.run().items), expect(&[("folder", 1), ("note", 25)]));
}

#[test]
fn the_open_note_is_never_hidden_behind_the_more_row() {
    let case = Case { current_id: Some("n20".to_owned()), ..one_folder("f", 25, notes(25, Some("f"), 1)) };
    let TreeItems { items, active, revealed } = case.run();
    assert_eq!(kinds(&items), expect(&[("folder", 1), ("note", 25)]));
    assert_eq!(note_of(&items[active.expect("an active row")]).id, "n20");
    assert_eq!(revealed, ["f"], "the level is reported so the app keeps it open");
    let kept = Case { current_id: Some("n20".to_owned()), show_all: set(&["f"]), ..one_folder("f", 25, notes(25, Some("f"), 1)) };
    assert!(kept.run().revealed.is_empty(), "not reported again once kept");
    let early = Case { current_id: Some("n3".to_owned()), ..one_folder("f", 25, notes(25, Some("f"), 1)) };
    assert!(early.run().revealed.is_empty(), "an open note among the first ten reveals nothing");
}

#[test]
fn pinned_notes_come_first_and_do_not_count_towards_the_ten() {
    let pinned: Vec<OutlineRow> = notes(3, Some("f"), 100).into_iter().map(|n| OutlineRow { pinned: true, ..n }).collect();
    let rows: Vec<OutlineRow> = pinned.iter().cloned().chain(notes(12, Some("f"), 1)).collect();
    let case = Case { tree: vec![folder("f", 15)], open: set(&["f"]), outline: outline(&[("f", rows)], pinned), ..Case::default() };
    assert_eq!(kinds(&case.run().items), expect(&[("note", 3), ("folder", 1), ("note", 13), ("more:2", 1)]), "the pinned notes also sit at the top of All notes");
}

#[test]
fn the_top_level_of_all_notes_is_capped_the_same_way_with_its_own_key() {
    let case = Case { outline: outline(&[("", notes(12, None, 1))], Vec::new()), ..Case::default() };
    let items = case.run().items;
    assert_eq!(kinds(&items), expect(&[("note", 10), ("more:2", 1)]));
    assert_eq!(items[10].key(), "m:");
    let TreeItem::More { folder_id, .. } = &items[10] else { panic!("not a more row") };
    assert_eq!(*folder_id, None);
    let all = Case { show_all: set(&[""]), outline: outline(&[("", notes(12, None, 1))], Vec::new()), ..Case::default() };
    assert_eq!(kinds(&all.run().items), expect(&[("note", 12)]));
}

#[test]
fn a_book_is_never_capped_its_pages_are_an_ordered_whole() {
    let book = FolderNode { book: true, ..folder("b", 12) };
    let case = Case { tree: vec![book], open: set(&["b"]), outline: outline(&[("b", notes(12, Some("b"), 1))], Vec::new()), ..Case::default() };
    assert_eq!(kinds(&case.run().items), expect(&[("folder", 1), ("note", 12)]));
    assert_eq!(level_key(None), "");
    assert_eq!(level_key(Some("b")), "b");
}

#[test]
fn a_folder_viewed_on_its_own_is_capped_too() {
    let case = Case { tree: vec![folder("f", 30)], scope: Some(folder("f", 30)), outline: outline(&[("f", notes(30, Some("f"), 1))], Vec::new()), ..Case::default() };
    let items = case.run().items;
    assert_eq!(kinds(&items), expect(&[("note", 10), ("more:20", 1)]));
    assert_eq!(items[10].placed().depth, 0);
}

#[test]
fn ten_unpinned_notes_fill_the_cap_and_an_eleventh_goes_behind_the_more_row() {
    assert_eq!(kinds(&one_folder("f", 10, notes(10, Some("f"), 1)).run().items), expect(&[("folder", 1), ("note", 10)]));
    let case = one_folder("f", 11, notes(11, Some("f"), 1));
    let eleven = case.run().items;
    assert_eq!(kinds(&eleven), expect(&[("folder", 1), ("note", 10), ("more:1", 1)]));
    assert_eq!(note_of(&eleven[10]).id, "n10");
}

#[test]
fn the_open_note_in_eleventh_place_shows_the_whole_folder_and_reveals_it() {
    let case = Case { current_id: Some("n11".to_owned()), ..one_folder("f", 11, notes(11, Some("f"), 1)) };
    let TreeItems { items, active, revealed } = case.run();
    assert_eq!(kinds(&items), expect(&[("folder", 1), ("note", 11)]), "no more row");
    assert_eq!(active, Some(11));
    assert_eq!(revealed, ["f"]);
    let tenth = Case { current_id: Some("n10".to_owned()), ..one_folder("f", 11, notes(11, Some("f"), 1)) };
    let TreeItems { items, revealed, .. } = tenth.run();
    assert_eq!(kinds(&items), expect(&[("folder", 1), ("note", 10), ("more:1", 1)]), "the tenth note is already shown");
    assert!(revealed.is_empty());
}

#[test]
fn a_pinned_note_from_a_folder_shows_away_at_the_top_and_again_in_its_folder() {
    let pinned = note("p", Some("f"), true);
    let rows = vec![pinned.clone(), note("a", Some("f"), false)];
    let mut case = Case { tree: vec![folder("f", 2)], open: set(&["f"]), outline: outline(&[("f", rows)], vec![pinned]), current_id: Some("p".to_owned()), ..Case::default() };
    let items = case.run().items;
    let copies: Vec<(&str, bool)> = items
        .iter()
        .filter_map(|item| match item {
            TreeItem::Note { placed, note, away } if note.id == "p" => Some((placed.key.as_str(), *away)),
            _ => None,
        })
        .collect();
    assert_eq!(copies, [(format!("{AWAY_KEY}p").as_str(), true), ("n:p", false)]);
    assert_eq!(case.run().active, Some(0), "with no clicked copy the first one is chosen");
    assert_eq!(choose_active(&items, Some("p"), Some("n:p")), Some(2), "the clicked copy in the folder");
    assert_eq!(choose_active(&items, Some("p"), Some("p:p")), Some(0));
    assert_eq!(choose_active(&items, Some("p"), Some("n:other")), Some(0));
    assert_eq!(choose_active(&items, None, Some("n:p")), None);
    assert_eq!(choose_active(&items, Some("missing"), None), None);
    case.active_key = Some("n:p".to_owned());
    assert_eq!(case.run().active, Some(2));
}

#[test]
fn headings_hang_under_the_chosen_note_only_when_there_are_two_or_more() {
    let one = Case {
        outline: outline(&[("", notes(3, None, 1))], Vec::new()),
        current_id: Some("n2".to_owned()),
        headings: vec![Heading { level: 2, text: "Only".to_owned() }],
        ..Case::default()
    };
    assert_eq!(kinds(&one.run().items), expect(&[("note", 3)]), "a single heading adds nothing");
    let headings = vec![
        Heading { level: 2, text: "Intro".to_owned() },
        Heading { level: 3, text: "Detail".to_owned() },
        Heading { level: 4, text: "Deeper".to_owned() },
        Heading { level: 2, text: "End".to_owned() },
    ];
    let case = Case { headings, ..one };
    let TreeItems { items, active, .. } = case.run();
    assert_eq!(active, Some(1));
    assert_eq!(kinds(&items), ["note", "note", "heading", "heading", "heading", "heading", "note"]);
    let placed: Vec<(&str, usize, usize, usize)> = items[2..6].iter().map(|i| (i.key(), i.placed().depth, i.placed().pos_in_set, i.placed().set_size)).collect();
    assert_eq!(placed, [("h:n2:0", 1, 1, 4), ("h:n2:1", 2, 2, 4), ("h:n2:2", 3, 3, 4), ("h:n2:3", 1, 4, 4)], "depth counts from the smallest level");
    let group = items[2].placed().groups.last().expect("a group");
    assert_eq!((group.key.as_str(), group.owner.as_str(), group.depth, group.here, group.outline), ("g:n:n2", "n:n2", 0, true, true));
    assert_eq!(items[6].placed().pos_in_set, 3, "the headings do not count among the notes");
    let TreeItem::Heading { note_id, index, text, .. } = &items[3] else { panic!("not a heading") };
    assert_eq!((*note_id, *index, *text), ("n2", 1, "Detail"));
}

#[derive(Debug, Clone)]
struct Library {
    folders: Vec<(usize, bool, Vec<bool>, bool)>,
    root: Vec<bool>,
    open: Vec<bool>,
    show_all: Vec<bool>,
    here: Vec<bool>,
    revealing: bool,
    scope: Option<usize>,
    current: Option<usize>,
    clicked_away: bool,
    headings: Vec<usize>,
}

fn library() -> impl Strategy<Value = Library> {
    let rows = || prop::collection::vec(prop::bool::weighted(0.2), 0..31);
    (
        prop::collection::vec((0..8usize, prop::bool::weighted(0.2), rows(), prop::bool::weighted(0.8)), 0..8),
        rows(),
        prop::collection::vec(any::<bool>(), 8),
        prop::collection::vec(prop::bool::weighted(0.2), 9),
        prop::collection::vec(prop::bool::weighted(0.3), 8),
        any::<bool>(),
        prop::option::of(0..8usize),
        prop::option::of(0..400usize),
        any::<bool>(),
        prop::collection::vec(1..7usize, 0..5),
    )
        .prop_map(|(folders, root, open, show_all, here, revealing, scope, current, clicked_away, headings)| Library {
            folders,
            root,
            open,
            show_all,
            here,
            revealing,
            scope,
            current,
            clicked_away,
            headings,
        })
}

fn parents(lib: &Library) -> Vec<Option<usize>> {
    let mut parents: Vec<Option<usize>> = Vec::new();
    let mut depths: Vec<usize> = Vec::new();
    for (i, (choice, ..)) in lib.folders.iter().enumerate() {
        let parent = Some(choice % (i + 1)).filter(|p| *p < i && depths[*p] < 3);
        depths.push(parent.map_or(0, |p| depths[p] + 1));
        parents.push(parent);
    }
    parents
}

fn nodes(lib: &Library, parents: &[Option<usize>], parent: Option<usize>, depth: usize) -> Vec<FolderNode> {
    (0..lib.folders.len())
        .filter(|i| parents[*i] == parent)
        .map(|i| FolderNode { depth, book: lib.folders[i].1, children: nodes(lib, parents, Some(i), depth + 1), ..folder(&format!("f{i}"), lib.folders[i].2.len()) })
        .collect()
}

fn find<'a>(tree: &'a [FolderNode], id: &str) -> Option<&'a FolderNode> {
    tree.iter().find_map(|n| if n.id == id { Some(n) } else { find(&n.children, id) })
}

fn case_of(lib: &Library) -> Case {
    let tree = nodes(lib, &parents(lib), None, 0);
    let mut groups = BTreeMap::new();
    let mut pinned = Vec::new();
    let mut ids = Vec::new();
    let mut place = |key: &str, folder_id: Option<&str>, pins: &[bool], loaded: bool| {
        let rows: Vec<OutlineRow> = pins.iter().enumerate().map(|(i, pin)| note(&format!("{key}-{i}"), folder_id, *pin)).collect();
        ids.extend(rows.iter().map(|n| n.id.clone()));
        pinned.extend(rows.iter().filter(|n| n.pinned).cloned());
        if loaded {
            groups.insert(folder_id.unwrap_or("").to_owned(), rows);
        }
    };
    place("root", None, &lib.root, true);
    for (i, (_, _, pins, loaded)) in lib.folders.iter().enumerate() {
        let id = format!("f{i}");
        place(&id, Some(&id), pins, *loaded);
    }
    let folder_ids: Vec<String> = (0..lib.folders.len()).map(|i| format!("f{i}")).collect();
    let chosen = |flags: &[bool]| -> HashSet<String> { folder_ids.iter().zip(flags).filter(|(_, on)| **on).map(|(id, _)| id.clone()).collect() };
    let current_id = lib.current.filter(|_| !ids.is_empty()).map(|c| ids[c % ids.len()].clone());
    Case {
        scope: lib.scope.and_then(|s| find(&tree, &format!("f{s}"))).cloned(),
        open: chosen(&lib.open),
        show_all: chosen(&lib.show_all[1..]).into_iter().chain(lib.show_all[0].then(String::new)).collect(),
        here: chosen(&lib.here),
        revealing: lib.revealing,
        active_key: current_id.as_ref().map(|id| format!("{}{id}", if lib.clicked_away { AWAY_KEY } else { "n:" })),
        current_id,
        headings: lib.headings.iter().enumerate().map(|(i, level)| Heading { level: *level, text: format!("h{i}") }).collect(),
        outline: TreeOutline { notes: groups, pinned },
        tree,
    }
}

proptest! {
    #![proptest_config(Config { cases: 400, rng_seed: RngSeed::Fixed(0x2026_1220), failure_persistence: None, ..Config::default() })]

    #[test]
    fn every_row_has_its_own_key_a_place_in_its_set_and_more_rows_count_what_they_hide(lib in library()) {
        let case = case_of(&lib);
        let TreeItems { items, active, .. } = case.run();
        let keys: HashSet<&str> = items.iter().map(TreeItem::key).collect();
        prop_assert_eq!(keys.len(), items.len(), "no two rows share a key");
        if let Some(at) = active {
            prop_assert_eq!(Some(note_of(&items[at]).id.as_str()), case.current_id.as_deref());
        }
        for item in &items {
            let placed = item.placed();
            let parent = placed.groups.last().map_or("", |g| g.key.as_str());
            match item {
                TreeItem::More { folder_id, hidden, .. } => {
                    let rest = case.outline.notes.get(level_key(*folder_id)).map_or(0, |rows| rows.iter().filter(|n| !n.pinned).count());
                    let shown = items.iter().filter(|other| matches!(other, TreeItem::Note { note, .. } if !note.pinned) && other.placed().groups.last().map_or("", |g| g.key.as_str()) == parent).count();
                    prop_assert_eq!(*hidden, rest - shown, "{}", placed.key);
                    prop_assert_eq!((placed.pos_in_set, placed.set_size), (0, 0));
                }
                _ => prop_assert!(1 <= placed.pos_in_set && placed.pos_in_set <= placed.set_size, "{} at {} of {}", placed.key, placed.pos_in_set, placed.set_size),
            }
        }
    }
}

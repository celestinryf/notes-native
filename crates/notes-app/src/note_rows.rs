use std::collections::HashSet;

use notes_core::store::{FolderNode, OutlineRow, TreeOutline};
use notes_core::tree_items::{TreeInput, TreeItem, level_key, tree_items};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Away {
    pub name: String,
    pub path: String,
    pub book: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    Folder { id: String, name: String, count: usize, book: bool, open: bool, kids: bool },
    Note { note: Box<OutlineRow>, away: Option<Away> },
    More { level: String, hidden: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guide {
    pub depth: usize,
    pub here: bool,
    pub first: bool,
    pub last: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TreeRow {
    pub key: String,
    pub depth: usize,
    pub kind: RowKind,
    pub owner: Option<String>,
    pub guides: Vec<Guide>,
}

impl TreeRow {
    pub fn note_id(&self) -> Option<&str> {
        match &self.kind {
            RowKind::Note { note, .. } => Some(&note.id),
            RowKind::Folder { .. } | RowKind::More { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TreeRows {
    pub rows: Vec<TreeRow>,
    pub active: Option<usize>,
    pub revealed: Vec<String>,
}

struct Group {
    key: String,
    depth: usize,
    here: bool,
}

pub struct TreeState<'a> {
    pub outline: &'a TreeOutline,
    pub tree: &'a [FolderNode],
    pub scope: Option<&'a str>,
    pub open: &'a HashSet<String>,
    pub show_all: &'a HashSet<String>,
    pub selected: Option<&'a str>,
    pub active_key: Option<&'a str>,
}

fn find<'a>(nodes: &'a [FolderNode], id: &str) -> Option<&'a FolderNode> {
    nodes.iter().find_map(|n| if n.id == id { Some(n) } else { find(&n.children, id) })
}

pub fn folder_path(nodes: &[FolderNode], id: &str) -> Vec<String> {
    fn walk(nodes: &[FolderNode], id: &str, path: &mut Vec<String>) -> bool {
        for n in nodes {
            path.push(n.id.clone());
            if n.id == id || walk(&n.children, id, path) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = Vec::new();
    if walk(nodes, id, &mut path) { path } else { Vec::new() }
}

pub fn away_mark(nodes: &[FolderNode], folder_id: Option<&str>) -> Option<Away> {
    let folder = find(nodes, folder_id?)?;
    let names: Vec<&str> = folder_path(nodes, &folder.id).iter().filter_map(|id| find(nodes, id)).map(|f| f.name.as_str()).collect();
    Some(Away { name: folder.name.clone(), path: names.join(" / "), book: folder.book })
}

fn owned(item: &TreeItem<'_>, tree: &[FolderNode]) -> Option<TreeRow> {
    let placed = item.placed();
    let kind = match item {
        TreeItem::Folder { node, open, kids, .. } => RowKind::Folder { id: node.id.clone(), name: node.name.clone(), count: node.count, book: node.book, open: *open, kids: *kids },
        TreeItem::Note { note, away, .. } => RowKind::Note { note: Box::new((*note).clone()), away: if *away { away_mark(tree, note.folder_id.as_deref()) } else { None } },
        TreeItem::More { folder_id, hidden, .. } => RowKind::More { level: level_key(*folder_id).to_owned(), hidden: *hidden },
        TreeItem::Heading { .. } => return None,
    };
    Some(TreeRow { key: placed.key.clone(), depth: placed.depth, kind, owner: placed.groups.last().map(|g| g.owner.clone()), guides: Vec::new() })
}

pub fn build(state: &TreeState<'_>) -> TreeRows {
    let here: HashSet<String> = state
        .selected
        .and_then(|id| state.outline.notes.values().flatten().chain(&state.outline.pinned).find(|n| n.id == id))
        .and_then(|n| n.folder_id.as_deref())
        .map(|fid| folder_path(state.tree, fid).into_iter().collect())
        .unwrap_or_default();
    let input = TreeInput {
        outline: state.outline,
        tree: state.tree,
        scope: state.scope.and_then(|id| find(state.tree, id)),
        open: state.open,
        show_all: state.show_all,
        here: &here,
        revealing: false,
        current_id: state.selected,
        active_key: state.active_key,
        headings: &[],
    };
    let items = tree_items(input);
    let (mut rows, groups): (Vec<TreeRow>, Vec<Vec<Group>>) = items
        .items
        .iter()
        .filter_map(|item| owned(item, state.tree).map(|row| (row, item.placed().groups.iter().map(|g| Group { key: g.key.clone(), depth: g.depth, here: g.here }).collect())))
        .unzip();
    let active = items.active.and_then(|at| items.items.get(at)).and_then(|item| rows.iter().position(|r| r.key == item.key()));
    for (i, row) in rows.iter_mut().enumerate() {
        let same = |j: Option<usize>, level: usize, key: &str| j.and_then(|j| groups.get(j)).and_then(|g| g.get(level)).is_some_and(|g| g.key == key);
        row.guides = groups[i]
            .iter()
            .enumerate()
            .map(|(level, g)| Guide { depth: g.depth, here: g.here, first: !same(i.checked_sub(1), level, &g.key), last: !same(Some(i + 1), level, &g.key) })
            .collect();
    }
    TreeRows { rows, active, revealed: items.revealed }
}

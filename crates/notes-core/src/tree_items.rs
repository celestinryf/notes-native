use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::store::{FolderNode, OutlineRow, TreeOutline};

pub const AWAY_KEY: &str = "p:";
pub const TREE_NOTE_LIMIT: usize = 10;

pub fn level_key(folder_id: Option<&str>) -> &str {
    folder_id.unwrap_or("")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TreeGroup {
    pub key: String,
    pub owner: String,
    pub depth: usize,
    pub here: bool,
    pub outline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Placed {
    pub key: String,
    pub depth: usize,
    pub groups: Vec<TreeGroup>,
    pub set_size: usize,
    pub pos_in_set: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum TreeItem<'a> {
    Folder {
        #[serde(flatten)]
        placed: Placed,
        node: &'a FolderNode,
        open: bool,
        kids: bool,
        here: bool,
    },
    Note {
        #[serde(flatten)]
        placed: Placed,
        note: &'a OutlineRow,
        away: bool,
    },
    Heading {
        #[serde(flatten)]
        placed: Placed,
        note_id: &'a str,
        index: usize,
        text: &'a str,
    },
    More {
        #[serde(flatten)]
        placed: Placed,
        folder_id: Option<&'a str>,
        hidden: usize,
    },
}

impl TreeItem<'_> {
    pub fn placed(&self) -> &Placed {
        match self {
            Self::Folder { placed, .. } | Self::Note { placed, .. } | Self::Heading { placed, .. } | Self::More { placed, .. } => placed,
        }
    }

    fn placed_mut(&mut self) -> &mut Placed {
        match self {
            Self::Folder { placed, .. } | Self::Note { placed, .. } | Self::Heading { placed, .. } | Self::More { placed, .. } => placed,
        }
    }

    pub fn key(&self) -> &str {
        &self.placed().key
    }

    fn parent_key(&self) -> &str {
        self.placed().groups.last().map_or("", |g| g.key.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: usize,
    pub text: String,
}

#[derive(Debug, Clone, Copy)]
pub struct TreeInput<'a> {
    pub outline: &'a TreeOutline,
    pub tree: &'a [FolderNode],
    pub scope: Option<&'a FolderNode>,
    pub open: &'a HashSet<String>,
    pub show_all: &'a HashSet<String>,
    pub here: &'a HashSet<String>,
    pub revealing: bool,
    pub current_id: Option<&'a str>,
    pub active_key: Option<&'a str>,
    pub headings: &'a [Heading],
}

#[derive(Debug, Clone, PartialEq)]
pub struct TreeItems<'a> {
    pub items: Vec<TreeItem<'a>>,
    pub active: Option<usize>,
    pub revealed: Vec<String>,
}

pub fn choose_active(items: &[TreeItem<'_>], id: Option<&str>, active_key: Option<&str>) -> Option<usize> {
    let id = id.filter(|id| !id.is_empty())?;
    let mut first = None;
    for (i, item) in items.iter().enumerate() {
        let TreeItem::Note { placed, note, .. } = item else { continue };
        if note.id != id {
            continue;
        }
        if Some(placed.key.as_str()) == active_key {
            return Some(i);
        }
        first = first.or(Some(i));
    }
    first
}

fn number_siblings(items: &mut [TreeItem<'_>]) {
    let mut sizes: HashMap<String, usize> = HashMap::new();
    for item in items.iter_mut() {
        if matches!(item, TreeItem::More { .. }) {
            continue;
        }
        let size = sizes.entry(item.parent_key().to_owned()).or_default();
        *size += 1;
        item.placed_mut().pos_in_set = *size;
    }
    for item in items.iter_mut() {
        if !matches!(item, TreeItem::More { .. }) {
            let size = sizes.get(item.parent_key()).copied().unwrap_or(0);
            item.placed_mut().set_size = size;
        }
    }
}

fn placed(key: String, depth: usize, groups: &[TreeGroup]) -> Placed {
    Placed { key, depth, groups: groups.to_vec(), set_size: 0, pos_in_set: 0 }
}

struct Level<'a> {
    folder_id: Option<&'a str>,
    pins: Vec<&'a OutlineRow>,
    folders: &'a [FolderNode],
    rest: Vec<&'a OutlineRow>,
    capped: bool,
}

struct Builder<'a> {
    input: TreeInput<'a>,
    items: Vec<TreeItem<'a>>,
    revealed: Vec<String>,
}

impl<'a> Builder<'a> {
    fn note_item(&mut self, note: &'a OutlineRow, depth: usize, groups: &[TreeGroup], away: bool) {
        let key = format!("{}{}", if away { AWAY_KEY } else { "n:" }, note.id);
        self.items.push(TreeItem::Note { placed: placed(key, depth, groups), note, away });
    }

    fn folder_item(&mut self, node: &'a FolderNode, depth: usize, groups: &[TreeGroup]) {
        let loaded = self.input.outline.notes.get(&node.id).map_or(node.count, Vec::len);
        let kids = node.children.len() + loaded > 0;
        let here = self.input.here.contains(&node.id);
        let open = kids && (self.input.open.contains(&node.id) || (here && self.input.revealing));
        let key = format!("f:{}", node.id);
        self.items.push(TreeItem::Folder { placed: placed(key.clone(), depth, groups), node, open, kids, here });
        if open {
            let mut inner = groups.to_vec();
            inner.push(TreeGroup { key: format!("g:{key}"), owner: key, depth, here, outline: false });
            self.folder_contents(node, depth + 1, &inner);
        }
    }

    fn fill_level(&mut self, level: Level<'a>, depth: usize, groups: &[TreeGroup]) {
        let Level { folder_id, pins, folders, rest, capped } = level;
        for n in pins {
            self.note_item(n, depth, groups, n.folder_id.as_deref() != folder_id);
        }
        for child in folders {
            self.folder_item(child, depth, groups);
        }
        let key = level_key(folder_id);
        let holds_open_note = rest.iter().position(|n| Some(n.id.as_str()) == self.input.current_id).is_some_and(|i| i >= TREE_NOTE_LIMIT);
        let show_all = self.input.show_all.contains(key);
        if holds_open_note && !show_all {
            self.revealed.push(key.to_owned());
        }
        let keep_all = !capped || holds_open_note || show_all || rest.len() <= TREE_NOTE_LIMIT;
        let shown = if keep_all { &rest[..] } else { &rest[..TREE_NOTE_LIMIT] };
        for &n in shown {
            self.note_item(n, depth, groups, false);
        }
        if !keep_all {
            let hidden = rest.len() - shown.len();
            self.items.push(TreeItem::More { placed: placed(format!("m:{key}"), depth, groups), folder_id, hidden });
        }
    }

    fn folder_contents(&mut self, node: &'a FolderNode, depth: usize, groups: &[TreeGroup]) {
        let notes: Vec<&'a OutlineRow> = self.input.outline.notes.get(&node.id).map(|list| list.iter().collect()).unwrap_or_default();
        let (pins, rest) = if node.book { (Vec::new(), notes) } else { notes.into_iter().partition(|n| n.pinned) };
        self.fill_level(Level { folder_id: Some(&node.id), pins, folders: &node.children, rest, capped: !node.book }, depth, groups);
    }
}

pub fn tree_items(input: TreeInput<'_>) -> TreeItems<'_> {
    let mut builder = Builder { input, items: Vec::new(), revealed: Vec::new() };
    match input.scope {
        Some(scope) => builder.folder_contents(scope, 0, &[]),
        None => {
            let pins = input.outline.pinned.iter().filter(|n| n.pinned).collect();
            let rest = input.outline.notes.get("").map(|list| list.iter().filter(|n| !n.pinned).collect()).unwrap_or_default();
            builder.fill_level(Level { folder_id: None, pins, folders: input.tree, rest, capped: true }, 0, &[]);
        }
    }
    let Builder { mut items, revealed, .. } = builder;
    let active = choose_active(&items, input.current_id, input.active_key);
    if let Some(at) = active
        && let TreeItem::Note { placed: chosen, note, .. } = &items[at]
        && input.headings.len() >= 2
        && let Some(min_level) = input.headings.iter().map(|h| h.level).min()
    {
        let mut groups = chosen.groups.clone();
        groups.push(TreeGroup { key: format!("g:{}", chosen.key), owner: chosen.key.clone(), depth: chosen.depth, here: true, outline: true });
        let depth = chosen.depth;
        let note = *note;
        let note_id = note.id.as_str();
        let headings: Vec<TreeItem<'_>> = input
            .headings
            .iter()
            .enumerate()
            .map(|(index, h)| TreeItem::Heading { placed: placed(format!("h:{note_id}:{index}"), depth + 1 + (h.level - min_level), &groups), note_id, index, text: &h.text })
            .collect();
        items.splice(at + 1..at + 1, headings);
    }
    number_siblings(&mut items);
    TreeItems { items, active, revealed }
}

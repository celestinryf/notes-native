use notes_core::store::FolderNode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}

impl TreeKey {
    pub fn named(key: &str) -> Option<Self> {
        match key {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "home" => Some(Self::Home),
            "end" => Some(Self::End),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderTree {
    roots: Vec<FolderNode>,
    open: Vec<String>,
}

fn find_in<'a>(nodes: &'a [FolderNode], id: &str) -> Option<&'a FolderNode> {
    nodes.iter().find_map(|n| if n.id == id { Some(n) } else { find_in(&n.children, id) })
}

fn path_in(nodes: &[FolderNode], id: &str, path: &mut Vec<String>) -> bool {
    for n in nodes {
        path.push(n.id.clone());
        if n.id == id || path_in(&n.children, id, path) {
            return true;
        }
        path.pop();
    }
    false
}

impl FolderTree {
    pub fn new(roots: Vec<FolderNode>) -> Self {
        Self { roots, open: Vec::new() }
    }

    pub fn roots(&self) -> &[FolderNode] {
        &self.roots
    }

    pub fn replace(&mut self, roots: Vec<FolderNode>) {
        self.roots = roots;
        let kept = self.open.iter().take_while(|id| find_in(&self.roots, id).is_some()).count();
        self.open.truncate(kept);
    }

    pub fn open_path(&self) -> &[String] {
        &self.open
    }

    pub fn find(&self, id: &str) -> Option<&FolderNode> {
        find_in(&self.roots, id)
    }

    pub fn path_to(&self, id: &str) -> Vec<String> {
        let mut path = Vec::new();
        if path_in(&self.roots, id, &mut path) { path } else { Vec::new() }
    }

    pub fn parent(&self, id: &str) -> Option<&str> {
        self.find(id).and_then(|n| n.parent_id.as_deref()).filter(|p| self.find(p).is_some())
    }

    pub fn has_children(&self, id: &str) -> bool {
        self.find(id).is_some_and(|n| !n.children.is_empty())
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.has_children(id) && self.open.iter().any(|o| o == id)
    }

    pub fn open(&mut self, id: &str) {
        let path = self.path_to(id);
        if !path.is_empty() {
            self.open = path;
        }
    }

    pub fn close(&mut self, id: &str) {
        if let Some(at) = self.open.iter().position(|o| o == id) {
            self.open.truncate(at);
        }
    }

    pub fn visible(&self) -> Vec<&FolderNode> {
        let mut rows = Vec::new();
        self.collect_visible(&self.roots, &mut rows);
        rows
    }

    fn collect_visible<'a>(&'a self, nodes: &'a [FolderNode], rows: &mut Vec<&'a FolderNode>) {
        for n in nodes {
            rows.push(n);
            if self.is_open(&n.id) {
                self.collect_visible(&n.children, rows);
            }
        }
    }

    pub fn key(&mut self, at: &str, key: TreeKey) -> Option<String> {
        let rows: Vec<String> = self.visible().into_iter().map(|n| n.id.clone()).collect();
        let i = rows.iter().position(|r| r == at)?;
        let row = |j: usize| rows.get(j).cloned();
        match key {
            TreeKey::Up => row(i.saturating_sub(1)),
            TreeKey::Down => row(i + 1).or_else(|| row(i)),
            TreeKey::Home => row(0),
            TreeKey::End => row(rows.len() - 1),
            TreeKey::Right if self.is_open(at) => row(i + 1),
            TreeKey::Right => {
                if self.has_children(at) {
                    self.open(at);
                }
                row(i)
            }
            TreeKey::Left if self.is_open(at) => {
                self.close(at);
                row(i)
            }
            TreeKey::Left => Some(self.parent(at).unwrap_or(at).to_owned()),
        }
    }
}

use super::word::{Drawn, Notes, ParagraphLook, Piece};
use super::word_lists::Lists;
use crate::js;

const WIDEST_ROW: usize = 63;
const MOST_CELLS: usize = 1_000_000;
const PARAGRAPHS_WITH_LISTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Any,
    Bullet,
    Ordered { start: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tag {
    Paragraph,
    Heading(u8),
    List(ListKind),
    Item { is_new: bool },
    Strong,
    Emphasis,
    Strike,
    Link(String),
}

impl Tag {
    pub fn is_block(&self) -> bool {
        matches!(self, Self::Paragraph | Self::Heading(_) | Self::List(_) | Self::Item { .. })
    }
}

#[derive(Debug)]
pub enum Node {
    Text(String),
    Break,
    Checkbox(bool),
    Picture { at: usize, alt: String },
    Element { tag: Tag, children: Vec<Node> },
    Table(Vec<Vec<Vec<Node>>>),
}

fn continues(open: &Tag, items: usize, next: &Tag) -> bool {
    match (open, next) {
        (Tag::List(_), Tag::List(ListKind::Any)) | (Tag::List(ListKind::Bullet), Tag::List(ListKind::Bullet)) => true,
        (Tag::List(ListKind::Ordered { start }), Tag::List(ListKind::Ordered { start: next })) => u32::try_from(items).is_ok_and(|items| start.checked_add(items) == Some(*next)),
        (Tag::Item { .. }, Tag::Item { is_new }) => !is_new,
        (Tag::Strong, Tag::Strong) | (Tag::Emphasis, Tag::Emphasis) | (Tag::Strike, Tag::Strike) => true,
        (Tag::Link(open), Tag::Link(next)) => open == next,
        _ => false,
    }
}

fn opened(node: Node) -> Node {
    match node {
        Node::Element { tag: tag @ (Tag::List(_) | Tag::Item { .. }), children } => {
            let tag = if tag == Tag::List(ListKind::Any) { Tag::List(ListKind::Bullet) } else { tag };
            Node::Element { tag, children: children.into_iter().map(opened).collect() }
        }
        node => node,
    }
}

fn append(nodes: &mut Vec<Node>, node: Node) {
    match (nodes.last_mut(), node) {
        (_, Node::Text(text)) if text.is_empty() => {}
        (Some(Node::Text(so_far)), Node::Text(text)) => so_far.push_str(&text),
        (Some(Node::Element { tag: open, children: so_far }), Node::Element { tag, children }) if continues(open, so_far.len(), &tag) => append_all(so_far, children),
        (_, node) => nodes.push(opened(node)),
    }
}

fn append_all(nodes: &mut Vec<Node>, more: Vec<Node>) {
    for node in more {
        append(nodes, node);
    }
}

pub fn shows_nothing(nodes: &[Node]) -> bool {
    nodes.iter().all(|node| match node {
        Node::Text(text) => js::trim(text).is_empty(),
        Node::Element { children, .. } => shows_nothing(children),
        Node::Break => true,
        Node::Checkbox(_) | Node::Picture { .. } | Node::Table(_) => false,
    })
}

fn wrap(tag: Tag, children: Vec<Node>) -> Vec<Node> {
    match children.as_slice() {
        [] => children,
        [Node::Element { tag: inside, .. }] if *inside == tag && !tag.is_block() => children,
        _ => vec![Node::Element { tag, children }],
    }
}

pub struct Page<'a> {
    pub lists: Lists,
    pub notes: &'a Notes,
    pub picture: &'a mut dyn FnMut(&str) -> Option<usize>,
    cells: usize,
    inside: usize,
}

impl<'a> Page<'a> {
    pub fn new(lists: Lists, notes: &'a Notes, picture: &'a mut dyn FnMut(&str) -> Option<usize>) -> Self {
        Self { lists, notes, picture, cells: 0, inside: 0 }
    }

    pub fn has_too_many_cells(&self) -> bool {
        self.cells > MOST_CELLS
    }

    pub fn read(&mut self, body: &[Piece]) -> Vec<Node> {
        let mut nodes = self.nodes_of(body);
        for (at, note) in self.notes.bodies().enumerate() {
            let mark = format!("[{}] ", at + 1);
            let mut read = self.nodes_of(note);
            match read.first_mut() {
                Some(Node::Element { tag: Tag::Paragraph, children }) => {
                    let text = std::mem::take(children);
                    append(children, Node::Text(mark));
                    append_all(children, text);
                }
                _ => read.insert(0, Node::Element { tag: Tag::Paragraph, children: vec![Node::Text(mark)] }),
            }
            nodes.extend(read);
        }
        nodes
    }

    fn nodes_of(&mut self, pieces: &[Piece]) -> Vec<Node> {
        let mut nodes = Vec::new();
        for piece in pieces {
            let more = self.nodes_for(piece);
            append_all(&mut nodes, more);
        }
        nodes
    }

    fn nodes_for(&mut self, piece: &Piece) -> Vec<Node> {
        match piece {
            Piece::Text(text) => vec![Node::Text(text.clone())],
            Piece::Tab => vec![Node::Text("\t".to_owned())],
            Piece::Break => vec![Node::Break],
            Piece::Checkbox(checked) => vec![Node::Checkbox(*checked)],
            Piece::Picture(drawn) => self.drawn(drawn),
            Piece::Reference(note) => self.notes.number(note).map(|n| Node::Text(format!("[{n}]"))).into_iter().collect(),
            Piece::Run { look, style, pieces } => {
                let nodes = self.nodes_of(pieces);
                let nodes = if look.struck { wrap(Tag::Strike, nodes) } else { nodes };
                let nodes = if look.italic { wrap(Tag::Emphasis, nodes) } else { nodes };
                if look.bold || self.lists.is_strong(style.as_deref()) { wrap(Tag::Strong, nodes) } else { nodes }
            }
            Piece::Link { href, pieces } => {
                let nodes = self.nodes_of(pieces);
                match href {
                    Some(href) => wrap(Tag::Link(href.clone()), nodes),
                    None => nodes,
                }
            }
            Piece::Paragraph { look, pieces } => self.paragraph(look, pieces),
            Piece::Table(rows) => vec![self.table(rows)],
            Piece::Row(pieces) | Piece::Cell { pieces, .. } | Piece::OutsideTheText(pieces) => self.nodes_of(pieces),
            Piece::Mark => Vec::new(),
        }
    }

    fn drawn(&mut self, drawn: &Drawn) -> Vec<Node> {
        let Some(at) = (self.picture)(&drawn.part) else { return Vec::new() };
        let picture = vec![Node::Picture { at, alt: drawn.alt.clone() }];
        match &drawn.href {
            Some(href) => wrap(Tag::Link(href.clone()), picture),
            None => picture,
        }
    }

    fn paragraph(&mut self, look: &ParagraphLook, pieces: &[Piece]) -> Vec<Node> {
        self.inside += 1;
        let nodes = self.nodes_of(pieces);
        self.inside -= 1;
        if let Some(level) = self.lists.heading(look) {
            return wrap(Tag::Heading(level), nodes);
        }
        let place = if self.inside < PARAGRAPHS_WITH_LISTS { self.lists.place(look) } else { None };
        let is_blank = shows_nothing(&nodes);
        let Some(place) = place.filter(|place| !is_blank || place.number.is_some()) else { return wrap(Tag::Paragraph, nodes) };
        let kind = place.number.map_or(ListKind::Bullet, |start| ListKind::Ordered { start });
        let item = Node::Element { tag: Tag::Item { is_new: true }, children: if is_blank { Vec::new() } else { nodes } };
        let item = vec![Node::Element { tag: Tag::List(kind), children: vec![item] }];
        (0..place.depth).fold(item, |inside, _| wrap(Tag::List(ListKind::Any), wrap(Tag::Item { is_new: false }, inside)))
    }

    fn table(&mut self, rows: &[Piece]) -> Node {
        let row = |page: &mut Self, cells: &[Piece]| {
            let mut read = Vec::new();
            for cell in cells {
                if page.has_too_many_cells() {
                    break;
                }
                let Piece::Cell { pieces, span, covered, .. } = cell else { continue };
                read.push(if *covered { Vec::new() } else { page.nodes_of(pieces) });
                let blank = usize::try_from(span.unwrap_or(1).saturating_sub(1)).unwrap_or(0).min(WIDEST_ROW.saturating_sub(read.len()));
                read.extend((0..blank).map(|_| Vec::new()));
                page.cells += 1 + blank;
            }
            read
        };
        let rows = rows.iter().filter_map(|r| if let Piece::Row(cells) = r { Some(row(self, cells)) } else { None });
        Node::Table(rows.collect())
    }
}

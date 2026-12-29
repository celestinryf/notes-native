use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use html5ever::interface::{ElementFlags, ExpandedName, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink as _};
use html5ever::{Attribute, LocalName, ParseOpts, QualName, parse_document};

pub const MAX_DEPTH: u32 = 10_000;
pub const MAX_NODES: usize = 5_000_000;
const CHUNK: usize = 256;

pub const ROOT: usize = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Start,
    End,
}

#[derive(Debug)]
pub enum NodeKind {
    Document,
    Element { name: LocalName, attrs: Vec<(LocalName, String)> },
    Text(String),
    Fragment(Marker),
    Other,
}

#[derive(Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub children: Vec<usize>,
    pub parent: Option<usize>,
    depth: u32,
}

#[derive(Debug, Default)]
pub struct Dom {
    pub nodes: Vec<Node>,
}

impl Dom {
    pub fn tag(&self, id: usize) -> &str {
        match &self.nodes[id].kind {
            NodeKind::Element { name, .. } => name,
            _ => "",
        }
    }

    pub fn attr(&self, id: usize, wanted: &str) -> Option<&str> {
        match &self.nodes[id].kind {
            NodeKind::Element { attrs, .. } => attrs.iter().find(|(name, _)| &**name == wanted).map(|(_, value)| value.as_str()),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct Handle {
    id: usize,
    name: Rc<QualName>,
}

struct Sink {
    nodes: RefCell<Vec<Node>>,
    unnamed: Rc<QualName>,
    refused: Cell<bool>,
}

impl Sink {
    fn new() -> Self {
        let sink = Self { nodes: RefCell::default(), unnamed: Rc::new(QualName::new(None, "".into(), "".into())), refused: Cell::new(false) };
        sink.node(NodeKind::Document);
        sink
    }

    fn node(&self, kind: NodeKind) -> Handle {
        let mut nodes = self.nodes.borrow_mut();
        if nodes.len() >= MAX_NODES {
            self.refused.set(true);
        }
        nodes.push(Node { kind, children: Vec::new(), parent: None, depth: 0 });
        Handle { id: nodes.len() - 1, name: Rc::clone(&self.unnamed) }
    }

    fn add_text(&self, parent: usize, before: usize, text: &str) {
        let last = before.checked_sub(1).map(|at| self.nodes.borrow()[parent].children[at]);
        if let Some(last) = last
            && let NodeKind::Text(held) = &mut self.nodes.borrow_mut()[last].kind
        {
            held.push_str(text);
            return;
        }
        let added = self.node(NodeKind::Text(text.to_owned()));
        self.place(parent, before, added.id);
    }

    fn place(&self, parent: usize, at: usize, child: usize) {
        let mut nodes = self.nodes.borrow_mut();
        let depth = nodes[parent].depth + 1;
        if depth > MAX_DEPTH {
            self.refused.set(true);
        }
        nodes[child].depth = depth;
        nodes[child].parent = Some(parent);
        nodes[parent].children.insert(at, child);
    }

    fn insert(&self, parent: usize, at: usize, child: NodeOrText<Handle>) {
        match child {
            NodeOrText::AppendText(text) => self.add_text(parent, at, &text),
            NodeOrText::AppendNode(node) => self.place(parent, at, node.id),
        }
    }

    fn detach(&self, id: usize) {
        let mut nodes = self.nodes.borrow_mut();
        let Some(parent) = nodes[id].parent.take() else { return };
        if let Some(at) = nodes[parent].children.iter().rposition(|&child| child == id) {
            nodes[parent].children.remove(at);
        }
    }

    fn place_of(&self, id: usize) -> Option<(usize, usize)> {
        let nodes = self.nodes.borrow();
        let parent = nodes[id].parent?;
        nodes[parent].children.iter().rposition(|&child| child == id).map(|at| (parent, at))
    }
}

fn marker(comment: &str) -> NodeKind {
    match comment.trim() {
        "StartFragment" => NodeKind::Fragment(Marker::Start),
        "EndFragment" => NodeKind::Fragment(Marker::End),
        _ => NodeKind::Other,
    }
}

impl TreeSink for Sink {
    type Handle = Handle;
    type Output = Dom;
    type ElemName<'a> = ExpandedName<'a>;

    fn finish(self) -> Dom {
        Dom { nodes: self.nodes.into_inner() }
    }

    fn parse_error(&self, _: Cow<'static, str>) {}

    fn get_document(&self) -> Handle {
        Handle { id: ROOT, name: Rc::clone(&self.unnamed) }
    }

    fn elem_name<'a>(&'a self, target: &'a Handle) -> ExpandedName<'a> {
        target.name.expanded()
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, _: ElementFlags) -> Handle {
        let attrs = attrs.into_iter().map(|a| (a.name.local, a.value.to_string())).collect();
        let made = self.node(NodeKind::Element { name: name.local.clone(), attrs });
        Handle { id: made.id, name: Rc::new(name) }
    }

    fn create_comment(&self, text: StrTendril) -> Handle {
        self.node(marker(&text))
    }

    fn create_pi(&self, _: StrTendril, _: StrTendril) -> Handle {
        self.node(NodeKind::Other)
    }

    fn append(&self, parent: &Handle, child: NodeOrText<Handle>) {
        let end = self.nodes.borrow()[parent.id].children.len();
        self.insert(parent.id, end, child);
    }

    fn append_based_on_parent_node(&self, element: &Handle, prev_element: &Handle, child: NodeOrText<Handle>) {
        if self.nodes.borrow()[element.id].parent.is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}

    fn get_template_contents(&self, target: &Handle) -> Handle {
        target.clone()
    }

    fn same_node(&self, x: &Handle, y: &Handle) -> bool {
        x.id == y.id
    }

    fn set_quirks_mode(&self, _: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Handle, new_node: NodeOrText<Handle>) {
        if let NodeOrText::AppendNode(node) = &new_node {
            self.detach(node.id);
        }
        if let Some((parent, at)) = self.place_of(sibling.id) {
            self.insert(parent, at, new_node);
        }
    }

    fn add_attrs_if_missing(&self, _: &Handle, _: Vec<Attribute>) {}

    fn remove_from_parent(&self, target: &Handle) {
        self.detach(target.id);
    }

    fn reparent_children(&self, node: &Handle, new_parent: &Handle) {
        let mut nodes = self.nodes.borrow_mut();
        let moved = std::mem::take(&mut nodes[node.id].children);
        for &child in &moved {
            nodes[child].parent = Some(new_parent.id);
        }
        nodes[new_parent.id].children.extend(moved);
    }
}

pub fn read(html: &str) -> Option<Dom> {
    let mut parser = parse_document(Sink::new(), ParseOpts::default());
    let mut rest = html;
    while !rest.is_empty() {
        let (chunk, after) = rest.split_at(rest.floor_char_boundary(CHUNK));
        parser.process(StrTendril::from_slice(chunk));
        if parser.tokenizer.sink.sink.refused.get() {
            return None;
        }
        rest = after;
    }
    Some(parser.finish())
}

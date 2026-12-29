use std::borrow::Cow;

use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use super::{OfficeError, OfficeResult};

pub const MAX_DEPTH: usize = 256;
const MAX_ELEMENTS: usize = 5_000_000;
const MAX_NAMESPACES: usize = 256;

const KEPT_OUTSIDE: &str = "This document refers to text kept outside it, which Notes does not open.";
pub const TOO_DEEP: &str = "This document nests its parts too deeply for Notes to read its text.";
const TOO_MANY_ELEMENTS: &str = "This document has too many pieces for Notes to read its text.";

#[derive(Debug, Default)]
pub struct Limits {
    elements: usize,
}

impl Limits {
    pub fn check(&mut self, part: &str) -> OfficeResult<()> {
        let mut reader = Reader::from_str(part);
        let config = reader.config_mut();
        config.check_end_names = false;
        config.allow_unmatched_ends = true;
        config.allow_dangling_amp = true;
        let mut depth = 0_usize;
        loop {
            match reader.read_event() {
                Ok(Event::Start(_)) => {
                    depth += 1;
                    self.elements += 1;
                }
                Ok(Event::Empty(_)) => self.elements += 1,
                Ok(Event::End(_)) => depth = depth.saturating_sub(1),
                Ok(Event::Eof) | Err(_) => return Ok(()),
                Ok(_) => {}
            }
            if depth > MAX_DEPTH {
                return Err(OfficeError::zip(TOO_DEEP));
            }
            if self.elements > MAX_ELEMENTS {
                return Err(OfficeError::zip(TOO_MANY_ELEMENTS));
            }
        }
    }
}

pub fn decoded(part: &[u8]) -> String {
    let text = String::from_utf8_lossy(part);
    text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()
}

pub fn with_xmldom_line_ends(text: String) -> String {
    if !text.contains(['\r', '\u{85}', '\u{2028}']) {
        return text;
    }
    text.replace("\r\n", "\n").replace("\r\u{85}", "\n").replace(['\r', '\u{85}', '\u{2028}'], "\n")
}

pub fn reference(entity: &BytesRef<'_>) -> OfficeResult<Cow<'static, str>> {
    if let Some(c) = entity.resolve_char_ref().map_err(OfficeError::damaged)? {
        return Ok(Cow::Owned(c.to_string()));
    }
    quick_xml::escape::resolve_predefined_entity(entity).map(Cow::Borrowed).ok_or_else(|| OfficeError::zip(KEPT_OUTSIDE))
}

#[derive(Debug)]
pub enum Node<T, A> {
    Element(Element<T, A>),
    Text(String),
}

#[derive(Debug)]
pub struct Element<T, A> {
    pub tag: T,
    pub attrs: Vec<(A, String)>,
    pub children: Vec<Node<T, A>>,
}

impl<T: PartialEq, A: PartialEq> Element<T, A> {
    pub fn elements(&self) -> impl Iterator<Item = &Self> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn first(&self, tag: T) -> Option<&Self> {
        self.elements().find(|e| e.tag == tag)
    }

    pub fn attr(&self, name: A) -> Option<&str> {
        self.attrs.iter().find(|(a, _)| *a == name).map(|(_, v)| v.as_str())
    }

    pub fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|n| match n {
                Node::Text(t) => Some(t.as_str()),
                Node::Element(_) => None,
            })
            .collect()
    }
}

pub trait Vocabulary {
    type Space: Copy + PartialEq;
    type Tag: Copy + PartialEq;
    type Attr: Copy + PartialEq;

    fn space(uri: &str) -> Option<Self::Space>;
    fn tag(space: Self::Space, local: &str) -> Option<Self::Tag>;
    fn attr(space: Option<Self::Space>, local: &str) -> Option<Self::Attr>;
    fn holds_text(tag: Self::Tag) -> bool;
    fn close(element: Element<Self::Tag, Self::Attr>) -> Vec<Node<Self::Tag, Self::Attr>>;
}

type ElementOf<V> = Element<<V as Vocabulary>::Tag, <V as Vocabulary>::Attr>;

struct Scope<S> {
    depth: usize,
    prefix: String,
    space: Option<S>,
}

struct Spaces<S>(Vec<Scope<S>>);

impl<S: Copy> Spaces<S> {
    fn of(&self, prefix: &str) -> Option<S> {
        self.0.iter().rev().find(|s| s.prefix == prefix).and_then(|s| s.space)
    }

    fn leave(&mut self, depth: usize) {
        while self.0.last().is_some_and(|s| s.depth >= depth) {
            self.0.pop();
        }
    }
}

fn split(name: &str) -> (&str, &str) {
    name.split_once(':').unwrap_or(("", name))
}

fn declared(name: &str) -> Option<&str> {
    match split(name) {
        ("", "xmlns") => Some(""),
        ("xmlns", prefix) => Some(prefix),
        _ => None,
    }
}

fn opened<V: Vocabulary>(start: &BytesStart<'_>, depth: usize, spaces: &mut Spaces<V::Space>, wanted: bool) -> OfficeResult<Option<ElementOf<V>>> {
    let mut attributes = start.attributes();
    attributes.with_checks(false);
    let attributes = attributes.collect::<Result<Vec<_>, _>>().map_err(OfficeError::damaged)?;
    let value = |a: &Attribute<'_>| a.normalized_value(XmlVersion::Implicit1_0).map(Cow::into_owned).map_err(OfficeError::damaged);
    for a in &attributes {
        if let Some(prefix) = declared(a.key.into_inner()) {
            spaces.0.push(Scope { depth, prefix: prefix.to_owned(), space: V::space(&value(a)?) });
        }
    }
    if spaces.0.len() > MAX_NAMESPACES {
        return Err(OfficeError::zip(TOO_MANY_ELEMENTS));
    }
    let (prefix, local) = split(start.name().into_inner());
    let Some(tag) = spaces.of(prefix).filter(|_| wanted).and_then(|space| V::tag(space, local)) else { return Ok(None) };
    let mut attrs = Vec::new();
    for a in &attributes {
        let (prefix, local) = split(a.key.into_inner());
        let space = spaces.of(prefix);
        if let Some(name) = (prefix.is_empty() || space.is_some()).then(|| V::attr(space.filter(|_| !prefix.is_empty()), local)).flatten() {
            attrs.push((name, value(a)?));
        }
    }
    Ok(Some(Element { tag, attrs, children: Vec::new() }))
}

struct Building<V: Vocabulary> {
    open: Vec<Option<ElementOf<V>>>,
    root: Option<ElementOf<V>>,
}

impl<V: Vocabulary> Building<V> {
    fn wanted(&self) -> bool {
        self.open.last().is_none_or(Option::is_some)
    }

    fn close(&mut self, element: Option<ElementOf<V>>) {
        let Some(element) = element else { return };
        match self.open.last_mut() {
            Some(Some(parent)) => parent.children.extend(V::close(element)),
            Some(None) => {}
            None => self.root = self.root.take().or(Some(element)),
        }
    }

    fn text(&mut self, text: &str) {
        if let Some(Some(top)) = self.open.last_mut()
            && V::holds_text(top.tag)
        {
            match top.children.last_mut() {
                Some(Node::Text(so_far)) => so_far.push_str(text),
                _ => top.children.push(Node::Text(text.to_owned())),
            }
        }
    }
}

pub fn tree<V: Vocabulary>(text: &str) -> OfficeResult<Option<ElementOf<V>>> {
    let mut reader = Reader::from_str(text);
    let mut spaces = Spaces(Vec::new());
    let mut building = Building::<V> { open: Vec::new(), root: None };
    loop {
        match reader.read_event().map_err(OfficeError::damaged)? {
            Event::Start(start) => {
                let element = opened::<V>(&start, building.open.len(), &mut spaces, building.wanted())?;
                building.open.push(element);
            }
            Event::Empty(start) => {
                let depth = building.open.len();
                let element = opened::<V>(&start, depth, &mut spaces, building.wanted())?;
                spaces.leave(depth);
                building.close(element);
            }
            Event::End(_) => {
                let element = building.open.pop().flatten();
                spaces.leave(building.open.len());
                building.close(element);
            }
            Event::Text(t) => building.text(&t.into_inner()),
            Event::CData(t) => building.text(&t.into_inner()),
            Event::GeneralRef(entity) => building.text(&reference(&entity)?),
            Event::Eof if building.open.is_empty() => return Ok(building.root),
            Event::Eof => return Err(OfficeError::damaged(())),
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
}

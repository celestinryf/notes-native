use std::collections::{HashMap, HashSet};

use super::OfficeResult;
use super::word::{Attr, Document, ParagraphLook, Tag, WordElement};
use crate::js::js_regex;

const DEPTHS: usize = 9;
const LAST_NUMBER: u32 = 999_999_999;
const LONGEST_CHAIN: usize = 32;
const LONGEST_ID: usize = 64;

#[derive(Debug, Default)]
struct Style {
    name: Option<String>,
    based_on: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct Level {
    is_ordered: bool,
    start: u32,
}

#[derive(Debug, Default)]
struct AbstractList {
    levels: [Option<Level>; DEPTHS],
    style_link: Option<String>,
}

#[derive(Debug, Default)]
struct List {
    abstract_id: String,
    starts: HashMap<usize, u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub depth: usize,
    pub number: Option<u32>,
}

#[derive(Debug, Default)]
pub struct Lists {
    styles: HashMap<String, Style>,
    run_styles: HashMap<String, String>,
    list_styles: HashMap<String, String>,
    abstracts: HashMap<String, AbstractList>,
    lists: HashMap<String, List>,
    by_style: HashMap<String, (String, usize)>,
    counts: HashMap<String, [Option<u32>; DEPTHS]>,
    restarted: HashSet<(String, usize)>,
}

fn value(parent: &WordElement, tag: Tag) -> Option<&str> {
    parent.first(tag).and_then(|e| e.attr(Attr::Val))
}

fn depth_of(text: Option<&str>) -> Option<usize> {
    text.and_then(|t| t.parse().ok()).filter(|depth| *depth < DEPTHS)
}

fn start_of(text: Option<&str>) -> Option<u32> {
    text.and_then(|t| t.parse::<u32>().ok()).map(|start| start.min(LAST_NUMBER))
}

fn heading_level(id: &str, name: Option<&str>) -> Option<u8> {
    let of = |found: regex::Captures<'_>| found.get(1).map_or(Some(1), |level| level.as_str().parse().ok());
    js_regex!(r"^Heading([1-6])?$").captures(id).or_else(|| js_regex!(r"^heading(?: ([1-6]))?$", "i").captures(name?)).and_then(of)
}

impl Lists {
    pub fn of(document: &mut Document<'_>) -> OfficeResult<Self> {
        let mut lists = Self::default();
        if let Some(styles) = document.related("styles")? {
            lists.read_styles(&styles);
        }
        if let Some(numbering) = document.related("numbering")? {
            lists.read_numbering(&numbering);
        }
        Ok(lists)
    }

    fn read_styles(&mut self, root: &WordElement) {
        for style in root.elements().filter(|e| e.tag == Tag::Style) {
            let Some(id) = style.attr(Attr::StyleId).map(str::to_owned) else { continue };
            let name = value(style, Tag::Name).map(str::to_owned);
            match style.attr(Attr::Type) {
                Some("paragraph") => {
                    self.styles.entry(id).or_insert_with(|| Style { name, based_on: value(style, Tag::BasedOn).map(str::to_owned) });
                }
                Some("character") => {
                    self.run_styles.entry(id).or_insert_with(|| name.unwrap_or_default());
                }
                Some("numbering") => {
                    let list = style.first(Tag::ParagraphProps).and_then(|p| p.first(Tag::ListProps)).and_then(|l| value(l, Tag::ListId));
                    self.list_styles.entry(id).or_insert_with(|| list.unwrap_or_default().to_owned());
                }
                _ => {}
            }
        }
    }

    fn read_numbering(&mut self, root: &WordElement) {
        for element in root.elements().filter(|e| e.tag == Tag::AbstractList) {
            let Some(id) = element.attr(Attr::AbstractListId).filter(|id| id.len() <= LONGEST_ID) else { continue };
            let mut found = AbstractList { style_link: value(element, Tag::ListStyleLink).map(str::to_owned), ..AbstractList::default() };
            for level in element.elements().filter(|e| e.tag == Tag::Level) {
                let Some(depth) = level.attr(Attr::Depth).map_or(Some(0), |depth| depth_of(Some(depth))) else { continue };
                if level.attr(Attr::Depth).is_none() && found.levels[0].is_some() {
                    continue;
                }
                found.levels[depth] = Some(Level { is_ordered: value(level, Tag::LevelFormat) != Some("bullet"), start: start_of(value(level, Tag::Start)).unwrap_or(1) });
                if let Some(style) = value(level, Tag::ParagraphStyle) {
                    self.by_style.insert(style.to_owned(), (id.to_owned(), depth));
                }
            }
            self.abstracts.insert(id.to_owned(), found);
        }
        for element in root.elements().filter(|e| e.tag == Tag::List) {
            let (Some(id), Some(abstract_id)) = (element.attr(Attr::ListId).filter(|id| id.len() <= LONGEST_ID), value(element, Tag::AbstractListId)) else { continue };
            let restart = |e: &WordElement| Some((depth_of(e.attr(Attr::Depth))?, start_of(value(e, Tag::StartOverride))?));
            let starts = element.elements().filter(|e| e.tag == Tag::LevelOverride).filter_map(restart).collect();
            self.lists.insert(id.to_owned(), List { abstract_id: abstract_id.to_owned(), starts });
        }
    }

    pub fn heading(&self, look: &ParagraphLook) -> Option<u8> {
        let mut id = look.style.as_deref()?;
        for _ in 0..LONGEST_CHAIN {
            let style = self.styles.get(id);
            let level = heading_level(id, style.and_then(|s| s.name.as_deref()));
            if level.is_some() {
                return level;
            }
            id = style?.based_on.as_deref()?;
        }
        None
    }

    pub fn is_strong(&self, run_style: Option<&str>) -> bool {
        run_style.and_then(|id| self.run_styles.get(id)).is_some_and(|name| name.eq_ignore_ascii_case("strong"))
    }

    fn in_list(&self, id: &str, depth: usize) -> Option<(String, String, usize)> {
        let mut id = id;
        for _ in 0..LONGEST_CHAIN {
            let list = self.lists.get(id)?;
            let found = self.abstracts.get(&list.abstract_id)?;
            let Some(link) = &found.style_link else {
                return found.levels[depth].is_some().then(|| (id.to_owned(), list.abstract_id.clone(), depth));
            };
            id = self.list_styles.get(link)?;
        }
        None
    }

    fn level_of(&self, look: &ParagraphLook) -> Option<(Option<String>, String, usize)> {
        let direct = |depth: usize| look.list.as_deref().and_then(|id| self.in_list(id, depth)).map(|(id, abstract_id, depth)| (Some(id), abstract_id, depth));
        if look.list.is_some() && look.depth.is_some() {
            return direct(depth_of(look.depth.as_deref())?);
        }
        if let Some((abstract_id, depth)) = look.style.as_deref().and_then(|style| self.by_style.get(style)) {
            return Some((look.list.clone(), abstract_id.clone(), *depth));
        }
        direct(0)
    }

    pub fn place(&mut self, look: &ParagraphLook) -> Option<Place> {
        let (id, abstract_id, depth) = self.level_of(look)?;
        let level = self.abstracts.get(&abstract_id)?.levels[depth]?;
        let restart = id.and_then(|id| Some((self.lists.get(&id)?.starts.get(&depth).copied()?, id)));
        let restart = restart.and_then(|(start, id)| self.restarted.insert((id, depth)).then_some(start));
        let counts = self.counts.entry(abstract_id).or_default();
        let number = restart.unwrap_or_else(|| counts[depth].map_or(level.start, |last| (last + 1).min(LAST_NUMBER)));
        counts[depth] = Some(number);
        counts[depth + 1..].fill(None);
        Some(Place { depth, number: level.is_ordered.then_some(number) })
    }
}

use std::ops::Range;
use std::str::FromStr;

use super::{Block, Inline, InlineKind};

pub const MAX_DEPTH: usize = 32;

const WITHOUT_CLOSE: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagStyle {
    Underline,
    Highlight,
    Subscript,
    Superscript,
    Key,
    Small,
    Strong,
    Emphasis,
    Strike,
    Colors { text: Option<Rgba>, ground: Option<Rgba> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Read {
    Open { name: String, style: Option<TagStyle> },
    Close { name: String },
    Break,
    Other,
}

fn plain_style(name: &str) -> Option<TagStyle> {
    match name {
        "u" => Some(TagStyle::Underline),
        "mark" => Some(TagStyle::Highlight),
        "sub" => Some(TagStyle::Subscript),
        "sup" => Some(TagStyle::Superscript),
        "kbd" => Some(TagStyle::Key),
        "small" => Some(TagStyle::Small),
        "b" | "strong" => Some(TagStyle::Strong),
        "i" | "em" => Some(TagStyle::Emphasis),
        "s" | "del" => Some(TagStyle::Strike),
        _ => None,
    }
}

fn css_color(value: &str) -> Option<Rgba> {
    let found = svgtypes::Color::from_str(value.trim()).ok()?;
    Some(Rgba { r: found.red, g: found.green, b: found.blue, a: found.alpha })
}

fn declared_colors(css: &str) -> Option<TagStyle> {
    let (mut text, mut ground) = (None, None);
    for declaration in css.split(';').map(str::trim).filter(|d| !d.is_empty()) {
        let (name, value) = declaration.split_once(':')?;
        match name.trim().to_ascii_lowercase().as_str() {
            "color" => text = Some(css_color(value)?),
            "background-color" => ground = Some(css_color(value)?),
            _ => return None,
        }
    }
    (text.is_some() || ground.is_some()).then_some(TagStyle::Colors { text, ground })
}

fn only_style_value(attributes: &str) -> Option<&str> {
    let name = attributes.get(..5).filter(|name| name.eq_ignore_ascii_case("style"))?;
    let value = attributes[name.len()..].trim_start().strip_prefix('=')?.trim_start();
    match value.chars().next()? {
        quote @ ('"' | '\'') => value[1..].strip_suffix(quote).filter(|css| !css.contains(quote)),
        _ => (!value.contains(char::is_whitespace)).then_some(value),
    }
}

fn read(html: &str) -> Read {
    let Some(inner) = html.strip_prefix('<').and_then(|rest| rest.strip_suffix('>')) else { return Read::Other };
    if let Some(name) = inner.strip_prefix('/') {
        return Read::Close { name: name.trim_end().to_ascii_lowercase() };
    }
    let end = inner.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').unwrap_or(inner.len());
    let name = inner[..end].to_ascii_lowercase();
    if name.is_empty() {
        return Read::Other;
    }
    let attributes = inner[end..].trim();
    if WITHOUT_CLOSE.contains(&name.as_str()) {
        return if name == "br" && matches!(attributes, "" | "/") { Read::Break } else { Read::Other };
    }
    let style = match attributes {
        "" => plain_style(&name),
        _ if name == "span" => only_style_value(attributes).and_then(declared_colors),
        _ => None,
    };
    Read::Open { name, style }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Plain,
    Open(TagStyle),
    Close(usize),
    Break,
}

fn parts(list: &[Inline]) -> Vec<Part> {
    let mut parts = vec![Part::Plain; list.len()];
    let mut open: Vec<(usize, String, Option<TagStyle>)> = Vec::new();
    for (i, inline) in list.iter().enumerate() {
        let InlineKind::Html { html } = &inline.kind else { continue };
        match read(html) {
            Read::Open { name, style } => open.push((i, name, style)),
            Read::Close { name } => {
                let Some(at) = open.iter().rposition(|(_, opened, _)| *opened == name) else { continue };
                let (start, _, style) = open.swap_remove(at);
                open.truncate(at);
                if let Some(style) = style {
                    parts[start] = Part::Open(style);
                    parts[i] = Part::Close(start);
                }
            }
            Read::Break => parts[i] = Part::Break,
            Read::Other => {}
        }
    }
    parts
}

struct Opened {
    at: usize,
    tag: Inline,
    style: TagStyle,
    children: Vec<Inline>,
}

fn pair(list: Vec<Inline>) -> Vec<Inline> {
    let parts = parts(&list);
    let mut out = Vec::with_capacity(list.len());
    let mut opened: Vec<Opened> = Vec::new();
    for (at, (mut inline, part)) in list.into_iter().zip(parts).enumerate() {
        inline.children = pair(std::mem::take(&mut inline.children));
        let done = match part {
            Part::Open(style) if opened.len() < MAX_DEPTH => {
                opened.push(Opened { at, tag: inline, style, children: Vec::new() });
                continue;
            }
            Part::Close(start) if opened.last().is_some_and(|o| o.at == start) => match opened.pop() {
                Some(o) => {
                    Inline { kind: InlineKind::Tag { style: o.style }, range: o.tag.range.start..inline.range.end, marks: vec![o.tag.range, inline.range], children: o.children }
                }
                None => inline,
            },
            Part::Break => Inline { kind: InlineKind::TagBreak, marks: vec![inline.range.clone()], ..inline },
            _ => inline,
        };
        match opened.last_mut() {
            Some(o) => o.children.push(done),
            None => out.push(done),
        }
    }
    out
}

pub fn pair_in_blocks(blocks: &mut [Block]) {
    for block in blocks {
        block.inlines = pair(std::mem::take(&mut block.inlines));
        pair_in_blocks(&mut block.children);
    }
}

fn tag_end(text: &str) -> Option<usize> {
    if !text[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
        return None;
    }
    let mut quote = None;
    for (i, c) in text.char_indices().skip(1) {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), c) if open == c => quote = None,
            (None, '>') => return Some(i + 1),
            (None, '<') => return None,
            _ => {}
        }
    }
    None
}

pub fn tagged_text(note: &str, range: Range<usize>) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut from = range.start;
    let mut at = range.start;
    let text = |r: Range<usize>| Inline { kind: InlineKind::Text { text: note[r.clone()].to_owned() }, range: r, marks: Vec::new(), children: Vec::new() };
    while let Some(next) = note.get(at..range.end).and_then(|rest| rest.find('<')) {
        let start = at + next;
        let Some(len) = tag_end(&note[start..range.end]) else {
            at = start + 1;
            continue;
        };
        if from < start {
            out.push(text(from..start));
        }
        at = start + len;
        from = at;
        out.push(Inline { kind: InlineKind::Html { html: note[start..at].to_owned() }, range: start..at, marks: Vec::new(), children: Vec::new() });
    }
    if from < range.end {
        out.push(text(from..range.end));
    }
    pair(out)
}

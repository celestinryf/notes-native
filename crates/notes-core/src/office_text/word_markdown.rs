use std::collections::HashMap;
use std::sync::Arc;

use regex::Regex;

use super::word::Document;
use super::word_lists::Lists;
use super::word_marks::with_marks_that_read;
use super::word_page::{ListKind, Node, Page, Tag, shows_nothing};
use super::{OfficeError, OfficeResult};
use crate::files::{ext_of, image_mime};
use crate::js::{self, js_regex};
use crate::math::escape_math_openers;
use crate::vault_files::MAX_TEXT_BYTES;

const HARD_BREAK: &str = "  \n";
const CELL_BREAK: &str = "<br>";
const OTHER_ENDING: &str = "bin";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordPicture {
    pub name: String,
    pub bytes: Arc<[u8]>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WordMarkdown {
    pub markdown: String,
    pub pictures: Vec<WordPicture>,
}

impl WordMarkdown {
    pub fn with_pictures_at(&self, places: &[Option<String>]) -> String {
        let mut out = String::with_capacity(self.markdown.len());
        let mut rest = self.markdown.as_str();
        let by_name: HashMap<&str, Option<&String>> = self.pictures.iter().zip(places).map(|(p, place)| (p.name.as_str(), place.as_ref())).collect();
        while let Some(found) = drawn_picture().captures(rest) {
            let (all, alt, name) = (found.get(0), &found[1], &found[2]);
            let (start, end) = all.map_or((0, rest.len()), |m| (m.start(), m.end()));
            out.push_str(&rest[..start]);
            match by_name.get(name) {
                Some(Some(place)) => out.push_str(&format!("![{alt}]({place})")),
                Some(None) => out.push_str(alt),
                None => out.push_str(&rest[start..end]),
            }
            rest = &rest[end..];
        }
        out.push_str(rest);
        out
    }

    pub fn times_shown(&self) -> Vec<usize> {
        let mut times: HashMap<&str, usize> = HashMap::new();
        for (_, [_, name]) in drawn_picture().captures_iter(&self.markdown).map(|c| c.extract()) {
            *times.entry(name).or_default() += 1;
        }
        self.pictures.iter().map(|picture| times.get(picture.name.as_str()).copied().unwrap_or_default()).collect()
    }
}

fn drawn_picture() -> &'static Regex {
    js_regex!(r"!\[((?:\\.|[^\\\]])*)\]\((image\d+\.[a-z0-9]+)\)")
}

fn ending_of(bytes: &[u8]) -> Option<&'static str> {
    const STARTS: [(&[u8], &str); 4] = [(b"\x89PNG", "png"), (b"\xff\xd8\xff", "jpg"), (b"GIF8", "gif"), (b"BM", "bmp")];
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some("webp");
    }
    STARTS.iter().find(|(start, _)| bytes.starts_with(start)).map(|(_, ending)| *ending)
}

fn picture_ending(part: &str, bytes: &[u8]) -> String {
    let ext = ext_of(part);
    match ext.as_str() {
        "jpeg" => "jpg".to_owned(),
        _ if image_mime(&ext).is_some() => ext,
        _ if ending_of(bytes).is_some() => ending_of(bytes).unwrap_or(OTHER_ENDING).to_owned(),
        _ if !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric()) => ext,
        _ => OTHER_ENDING.to_owned(),
    }
}

const MAX_MARKDOWN: u64 = MAX_TEXT_BYTES;
const TOO_LONG: &str = "This document has more text than Notes can show.";

pub fn docx_to_markdown(bytes: &[u8]) -> OfficeResult<WordMarkdown> {
    super::fits(bytes.len() as u64)?;
    let mut document = Document::open(bytes)?;
    let body = document.body()?;
    let notes = document.notes_for(&body)?;
    let lists = Lists::of(&mut document)?;
    let mut pictures: Vec<WordPicture> = Vec::new();
    let mut read: HashMap<String, Option<usize>> = HashMap::new();
    let nodes = {
        let mut picture = |part: &str| {
            if let Some(known) = read.get(part) {
                return *known;
            }
            let at = document.part(part).map(|bytes| {
                pictures.push(WordPicture { name: format!("image{}.{}", pictures.len() + 1, picture_ending(part, &bytes)), bytes: bytes.into() });
                pictures.len() - 1
            });
            read.insert(part.to_owned(), at);
            at
        };
        let mut page = Page::new(lists, &notes, &mut picture);
        let nodes = page.read(&body);
        if page.has_too_many_cells() {
            return Err(OfficeError::new("ETOOBIG", TOO_LONG));
        }
        nodes
    };
    let markdown = written(nodes, &pictures);
    if markdown.len() as u64 > MAX_MARKDOWN {
        return Err(OfficeError::new("ETOOBIG", TOO_LONG));
    }
    Ok(WordMarkdown { markdown, pictures })
}

fn written(mut nodes: Vec<Node>, pictures: &[WordPicture]) -> String {
    Spacing::settle(&mut nodes);
    let text = Writer { pictures }.write(&with_marks_that_read(nodes), Within::Page);
    format!("{}\n", js::trim(&escape_math_openers(&text, None)))
}

#[derive(Default)]
struct Spacing {
    last: Option<(usize, bool)>,
    keeps_leading: bool,
    seen: usize,
    trimmed: Vec<usize>,
}

impl Spacing {
    fn settle(nodes: &mut Vec<Node>) {
        let mut spacing = Self::default();
        spacing.visit_all(nodes);
        spacing.end_of_line();
        trim_ends(nodes, &mut 0, &mut spacing.trimmed.iter().copied().peekable());
    }

    fn end_of_line(&mut self) {
        if let Some((at, true)) = self.last {
            self.trimmed.push(at);
        }
        self.last = None;
        self.keeps_leading = false;
    }

    fn visit_all(&mut self, nodes: &mut Vec<Node>) {
        nodes.retain_mut(|node| self.visit(node));
    }

    fn visit(&mut self, node: &mut Node) -> bool {
        match node {
            Node::Text(text) => {
                let mut shown = js_regex!(r"[ \r\n\t]+").replace_all(text, " ").into_owned();
                if !self.keeps_leading && self.last.is_none_or(|(_, spaced)| spaced) && shown.starts_with(' ') {
                    shown.remove(0);
                }
                if shown.is_empty() {
                    return false;
                }
                self.last = Some((self.seen, shown.ends_with(' ')));
                self.seen += 1;
                *text = shown;
            }
            Node::Break => self.end_of_line(),
            Node::Checkbox(_) | Node::Picture { .. } => {
                self.last = None;
                self.keeps_leading = true;
            }
            Node::Element { tag, children } => {
                self.edge_of(tag);
                self.visit_all(children);
                self.edge_of(tag);
            }
            Node::Table(rows) => {
                for cell in rows.iter_mut().flatten() {
                    self.end_of_line();
                    self.visit_all(cell);
                }
                self.end_of_line();
            }
        }
        true
    }

    fn edge_of(&mut self, tag: &Tag) {
        if tag.is_block() {
            self.end_of_line();
        } else if self.last.is_some() {
            self.keeps_leading = false;
        }
    }
}

fn trim_ends(nodes: &mut [Node], seen: &mut usize, trimmed: &mut std::iter::Peekable<impl Iterator<Item = usize>>) {
    for node in nodes {
        match node {
            Node::Text(text) => {
                if trimmed.next_if_eq(seen).is_some() {
                    text.pop();
                }
                *seen += 1;
            }
            Node::Element { children, .. } => trim_ends(children, seen, trimmed),
            Node::Table(rows) => rows.iter_mut().flatten().for_each(|cell| trim_ends(cell, seen, trimmed)),
            Node::Break | Node::Checkbox(_) | Node::Picture { .. } => {}
        }
    }
}

fn text_of(nodes: &[Node], out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(text),
            Node::Element { children, .. } => text_of(children, out),
            Node::Table(rows) => rows.iter().flatten().for_each(|cell| text_of(cell, out)),
            Node::Break | Node::Checkbox(_) | Node::Picture { .. } => {}
        }
    }
}

struct Edges {
    before: String,
    after: String,
}

fn is_ascii_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn edges_of(text: &str, after_a_space: bool, before_a_space: bool) -> Edges {
    let before_len = text.find(|c| !js::is_space(c)).unwrap_or(text.len());
    let before = &text[..before_len];
    let after = &text[before_len..];
    let after = &after[after.rfind(|c| !js::is_space(c)).map_or(after.len(), |at| at + after[at..].chars().next().map_or(0, char::len_utf8))..];
    let before = if after_a_space && before.starts_with(is_ascii_blank) { before.trim_start_matches(is_ascii_blank) } else { before };
    let after = if before_a_space && after.ends_with(is_ascii_blank) { after.trim_end_matches(is_ascii_blank) } else { after };
    Edges { before: before.to_owned(), after: after.to_owned() }
}

fn inline_text(node: Option<&Node>) -> Option<String> {
    match node? {
        Node::Text(text) => Some(text.clone()),
        Node::Element { tag, children } if !tag.is_block() => {
            let mut text = String::new();
            text_of(children, &mut text);
            Some(text)
        }
        _ => None,
    }
}

fn escaped(text: &str) -> String {
    let mut rest = text.trim_start_matches(|c: char| js::is_space(c) && !c.is_ascii());
    let mut out = String::with_capacity(text.len() + 8);
    out.push_str(&text[..text.len() - rest.len()]);
    if let Some(start) = js_regex!(r"^(-|>|=+)|^(\+|#{1,6}|\d{1,9}[.)])(?: |$)|^([|:])[|: -]*-[|: -]*$").captures(rest).and_then(|c| c.get(1).or(c.get(2)).or(c.get(3))) {
        let (sign, after) = rest.split_at(start.end());
        match sign.strip_suffix(['.', ')']) {
            Some(number) => {
                out.push_str(number);
                out.push('\\');
                out.push_str(&sign[number.len()..]);
            }
            None => {
                out.push('\\');
                out.push_str(sign);
            }
        }
        rest = after;
    }
    for (at, c) in rest.char_indices() {
        let after = &rest[at + c.len_utf8()..];
        let is_sign = match c {
            '\\' | '*' | '`' | '[' | ']' | '_' => true,
            '<' => after.starts_with(|c: char| !js::is_space(c)),
            '&' => js_regex!(r"^(?:#x?)?[a-z0-9]+;", "i").is_match(after),
            '~' => at == 0 || after.is_empty() || after.starts_with('~') || rest[..at].ends_with('~'),
            _ => false,
        };
        if is_sign {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn destination(href: &str) -> String {
    let escaped = js_regex!(r"[<>()]").replace_all(href, "\\$0");
    if escaped.contains(' ') { format!("<{escaped}>") } else { escaped.into_owned() }
}

fn join(out: &mut String, more: &str) {
    let kept = out.trim_end_matches('\n').len();
    let added = more.trim_start_matches('\n');
    let lines = (out.len() - kept).max(more.len() - added.len()).min(2);
    out.truncate(kept);
    out.push_str(&"\n\n"[..lines]);
    out.push_str(added);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Within {
    Page,
    Item,
    Heading,
    Cell,
}

#[derive(Clone, Copy)]
struct Spot<'n> {
    siblings: &'n [Node],
    at: usize,
    other_signs: bool,
}

impl<'n> Spot<'n> {
    fn before(self) -> Option<&'n Node> {
        self.at.checked_sub(1).and_then(|at| self.siblings.get(at))
    }

    fn after(self) -> &'n [Node] {
        self.siblings.get(self.at + 1..).unwrap_or_default()
    }
}

fn is_numbered_list(node: &Node) -> bool {
    matches!(node, Node::Element { tag: Tag::List(ListKind::Ordered { .. }), .. })
}

const AT_EDGES: [&str; 4] = [HARD_BREAK, CELL_BREAK, " ", "\n"];

fn without_edge_breaks(content: &str) -> (&str, &str, &str) {
    let mut kept = content;
    while let Some(less) = AT_EDGES.iter().find_map(|edge| kept.strip_prefix(edge)) {
        kept = less;
    }
    let before = &content[..content.len() - kept.len()];
    let from_here = kept;
    while let Some(less) = AT_EDGES.iter().find_map(|edge| kept.strip_suffix(edge)) {
        kept = less;
    }
    (before, kept, &from_here[kept.len()..])
}

struct Writer<'a> {
    pictures: &'a [WordPicture],
}

impl Writer<'_> {
    fn write(&self, nodes: &[Node], within: Within) -> String {
        let mut out = String::new();
        let mut spot = Spot { siblings: nodes, at: 0, other_signs: false };
        for (at, node) in nodes.iter().enumerate() {
            spot = Spot { at, other_signs: !spot.other_signs && is_numbered_list(node) && at > 0 && is_numbered_list(&nodes[at - 1]), ..spot };
            let written = self.node(spot, node, within);
            if written.starts_with('[') && out.ends_with('!') {
                out.insert(out.len() - 1, '\\');
            }
            join(&mut out, &written);
        }
        out
    }

    fn node(&self, spot: Spot, node: &Node, within: Within) -> String {
        match node {
            Node::Text(text) => escaped(text),
            Node::Break => match within {
                Within::Cell => CELL_BREAK.to_owned(),
                Within::Heading => " ".to_owned(),
                Within::Page | Within::Item => HARD_BREAK.to_owned(),
            },
            Node::Checkbox(checked) => match (within, spot.at) {
                (Within::Item, 0) => format!("[{}] ", if *checked { 'x' } else { ' ' }),
                _ => (if *checked { "\u{2611}" } else { "\u{2610}" }).to_owned(),
            },
            Node::Picture { at, alt } => {
                self.pictures.get(*at).map(|p| format!("![{}]({})", escaped(&js_regex!(r"\s*[\r\n]\s*").replace_all(alt, " ")), p.name)).unwrap_or_default()
            }
            Node::Table(rows) => format!("\n\n{}\n\n", self.table(rows)),
            Node::Element { tag, children } if tag.is_block() => self.block(spot, tag, children, within),
            Node::Element { tag, children } => self.inline(spot, tag, children, within),
        }
    }

    fn inline(&self, spot: Spot, tag: &Tag, children: &[Node], within: Within) -> String {
        let mut text = String::new();
        text_of(children, &mut text);
        let spaced = |node: Option<&Node>, is_spaced: fn(&str) -> bool| inline_text(node).is_some_and(|t| is_spaced(&t));
        let mut edges = edges_of(&text, spaced(spot.before(), |t| t.ends_with(' ')), spaced(spot.after().first(), |t| t.starts_with(' ')));
        if js::trim(&text).is_empty() && !matches!(children.first(), Some(Node::Text(_))) {
            std::mem::swap(&mut edges.before, &mut edges.after);
        }
        let within = if within == Within::Item { Within::Page } else { within };
        let written = self.write(children, within);
        if shows_nothing(children) {
            return edges.before + &edges.after;
        }
        let content = if edges.before.is_empty() && edges.after.is_empty() { written.as_str() } else { js::trim(&written) };
        let (before, content, after) = without_edge_breaks(content);
        let marked = match tag {
            _ if content.is_empty() => String::new(),
            Tag::Strong => format!("**{content}**"),
            Tag::Emphasis => format!("*{content}*"),
            Tag::Strike => format!("~~{content}~~"),
            Tag::Link(href) => format!("[{content}]({})", destination(href)),
            _ => content.to_owned(),
        };
        format!("{}{before}{marked}{after}{}", edges.before, edges.after)
    }

    fn block(&self, spot: Spot, tag: &Tag, children: &[Node], within: Within) -> String {
        if shows_nothing(children) {
            return "\n\n".to_owned();
        }
        match tag {
            Tag::Heading(level) => {
                let written = self.write(children, Within::Heading);
                let text = js_regex!(r"(^|[ \t])(#+)$").replace(&written, "$1\\$2");
                format!("\n\n{} {text}\n\n", "#".repeat(usize::from(*level)))
            }
            Tag::List(kind) => {
                let written = self.list(kind, children, spot.other_signs);
                let is_last = spot.after().iter().all(|n| matches!(n, Node::Text(_)));
                let starts_empty = matches!(children.first(), Some(Node::Element { children, .. }) if shows_nothing(children));
                let joins_its_line = !starts_empty && !matches!(kind, ListKind::Ordered { start } if *start != 1);
                if within == Within::Item && is_last && joins_its_line { format!("\n{written}") } else { format!("\n\n{written}\n\n") }
            }
            _ => format!("\n\n{}\n\n", self.write(children, within)),
        }
    }

    fn list(&self, kind: &ListKind, items: &[Node], other_signs: bool) -> String {
        let mut out = String::new();
        for (at, item) in items.iter().enumerate() {
            let Node::Element { children, .. } = item else { continue };
            let sign = match kind {
                ListKind::Ordered { start } => format!("{}{}  ", *start as usize + at, if other_signs { ')' } else { '.' }),
                ListKind::Any | ListKind::Bullet => "-   ".to_owned(),
            };
            let written = self.write(children, Within::Item);
            let ends_a_line = if written.ends_with('\n') { "\n" } else { "" };
            let inside = format!("{}{ends_a_line}", written.trim_matches('\n')).replace('\n', &format!("\n{}", " ".repeat(sign.len())));
            let next = if at + 1 < items.len() { "\n" } else { "" };
            let line = if inside.is_empty() { js::trim(&sign).to_owned() } else { format!("{sign}{inside}") };
            join(&mut out, &format!("{line}{next}"));
        }
        out
    }

    fn table(&self, rows: &[Vec<Vec<Node>>]) -> String {
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        if width == 0 {
            return String::new();
        }
        let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
        let mut lines = Vec::new();
        for row in rows {
            let mut written: Vec<String> = row.iter().map(|cell| self.cell(cell).replace('|', "\\|")).collect();
            if lines.is_empty() {
                written.resize(width, String::new());
            }
            lines.push(line(written));
            if lines.len() == 1 {
                lines.push(line(vec!["---".to_owned(); width]));
            }
        }
        lines.join("\n")
    }

    fn cell(&self, blocks: &[Node]) -> String {
        let mut lines = Vec::new();
        self.cell_lines(blocks, &mut lines);
        lines.join(CELL_BREAK)
    }

    fn cell_lines(&self, blocks: &[Node], lines: &mut Vec<String>) {
        let mut add = |line: String| {
            if !js::trim(&line).is_empty() {
                lines.push(line.replace('\n', " "));
            }
        };
        for (at, block) in blocks.iter().enumerate() {
            match block {
                Node::Table(rows) => {
                    for row in rows {
                        add(row.iter().map(|cell| self.cell(cell)).collect::<Vec<_>>().join(" | "));
                    }
                }
                Node::Element { tag: Tag::List(kind), children } => {
                    for (at, item) in children.iter().enumerate() {
                        let Node::Element { children, .. } = item else { continue };
                        let split = children.iter().position(|n| matches!(n, Node::Element { tag: Tag::List(_), .. })).unwrap_or(children.len());
                        let sign = if let ListKind::Ordered { start } = kind { format!("{}.", *start as usize + at) } else { "\u{2022}".to_owned() };
                        let mut inside = Vec::new();
                        self.cell_lines(&children[split..], &mut inside);
                        let text = self.write(&children[..split], Within::Cell);
                        if split > 0 {
                            add(format!("{sign} {text}"));
                        }
                        inside.into_iter().for_each(&mut add);
                    }
                }
                Node::Element { tag, children } if tag.is_block() => add(self.write(children, Within::Cell)),
                _ => add(self.node(Spot { siblings: blocks, at, other_signs: false }, block, Within::Cell)),
            }
        }
    }
}

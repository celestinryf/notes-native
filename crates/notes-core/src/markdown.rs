pub(crate) mod emphasis;
mod rules;
mod tags;
mod tree;

use std::ops::Range;
use std::sync::OnceLock;

use markdown_it::MarkdownIt;

use crate::front_matter::split_front_matter;

pub use rules::{is_spaced_image_path, spaced_image_dest};
pub use tags::{Rgba, TagStyle, tagged_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Right,
    Center,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Heading { level: u8 },
    Quote,
    BulletList { tight: bool },
    OrderedList { start: u32, tight: bool },
    ListItem { task: Option<bool> },
    CodeFence { info: String, code: String },
    IndentedCode { code: String },
    MathBlock { latex: String },
    Html { html: String },
    Rule,
    Table,
    TableHead,
    TableBody,
    TableRow,
    TableCell { header: bool, align: Align },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    pub range: Range<usize>,
    pub marks: Vec<Range<usize>>,
    pub children: Vec<Block>,
    pub inlines: Vec<Inline>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineKind {
    Text { text: String },
    SoftBreak,
    HardBreak,
    Emphasis,
    Strong,
    Strike,
    Code { code: String },
    Link { href: String, title: Option<String> },
    Image { src: String, title: Option<String>, alt: String, written: Option<String> },
    WikiLink { raw: String, embed: bool },
    Math { latex: String, display: bool },
    EscapedDollar,
    Html { html: String },
    Tag { style: TagStyle },
    TagBreak,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inline {
    pub kind: InlineKind,
    pub range: Range<usize>,
    pub marks: Vec<Range<usize>>,
    pub children: Vec<Inline>,
}

fn parser() -> &'static MarkdownIt {
    static PARSER: OnceLock<MarkdownIt> = OnceLock::new();
    PARSER.get_or_init(|| {
        let mut md = MarkdownIt::new();
        markdown_it::plugins::cmark::add(&mut md);
        markdown_it::plugins::html::add(&mut md);
        markdown_it::plugins::extra::strikethrough::add(&mut md);
        markdown_it::plugins::extra::tables::add(&mut md);
        emphasis::add(&mut md);
        rules::add(&mut md);
        md
    })
}

struct Normalized {
    text: String,
    shifts: Vec<(usize, isize)>,
}

fn normalize(src: &str) -> Normalized {
    let mut text = String::with_capacity(src.len());
    let mut shifts = Vec::new();
    let mut shift: isize = 0;
    let mut chars = src.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        match c {
            '\r' => {
                text.push('\n');
                if chars.peek().is_some_and(|&(_, n)| n == '\n') {
                    chars.next();
                    shift += 1;
                    shifts.push((text.len(), shift));
                }
            }
            '\0' => {
                text.push('\u{FFFD}');
                shift -= 2;
                shifts.push((text.len(), shift));
            }
            _ => text.push(c),
        }
    }
    Normalized { text, shifts }
}

impl Normalized {
    fn original(&self, at: usize) -> usize {
        let i = self.shifts.partition_point(|&(from, _)| from <= at);
        let shift = if i == 0 { 0 } else { self.shifts[i - 1].1 };
        at.saturating_add_signed(shift)
    }
}

fn without_blank_last_line(body: &str) -> &str {
    let kept = body.trim_end_matches([' ', '\t']);
    if kept.is_empty() || kept.ends_with(['\n', '\r']) { kept } else { body }
}

pub fn parse(note: &str) -> Vec<Block> {
    let split = split_front_matter(note);
    let base = split.front.len();
    let body = normalize(without_blank_last_line(split.body));
    let root = parser().parse(&body.text);
    let mut blocks = tree::blocks(&root, &body.text);
    let place = |r: &mut Range<usize>| *r = base + body.original(r.start)..base + body.original(r.end);
    for b in &mut blocks {
        b.remap(&place);
    }
    blocks
}

pub fn parse_with_tags(note: &str) -> Vec<Block> {
    let mut blocks = parse(note);
    tags::pair_in_blocks(&mut blocks);
    blocks
}

impl Block {
    fn remap(&mut self, place: &impl Fn(&mut Range<usize>)) {
        place(&mut self.range);
        self.marks.iter_mut().for_each(place);
        self.children.iter_mut().for_each(|c| c.remap(place));
        self.inlines.iter_mut().for_each(|i| i.remap(place));
    }

    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Block)) {
        f(self);
        self.children.iter().for_each(|c| c.walk(f));
    }
}

impl Inline {
    fn remap(&mut self, place: &impl Fn(&mut Range<usize>)) {
        place(&mut self.range);
        self.marks.iter_mut().for_each(place);
        self.children.iter_mut().for_each(|c| c.remap(place));
    }

    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Inline)) {
        f(self);
        self.children.iter().for_each(|c| c.walk(f));
    }
}

use std::ops::Range;

use crate::js::js_regex;
use crate::markdown::{Block, BlockKind, Inline, tagged_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Details {
    pub opener: usize,
    pub closer: usize,
    pub starts_open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opener {
    pub starts_open: bool,
    pub summary: Range<usize>,
    pub rest: Range<usize>,
    pub closed: bool,
}

fn trimmed(source: &str, range: Range<usize>) -> Range<usize> {
    let text = &source[range.clone()];
    let start = range.start + (text.len() - text.trim_start().len());
    start..(range.start + text.trim_end().len()).max(start)
}

fn names_details(source: &str) -> bool {
    js_regex!(r"</?(details|summary)\b", "i").is_match(source)
}

pub fn read_opener(source: &str) -> Option<Opener> {
    let found = js_regex!(r#"^\s*<details(\s+open(?:\s*=\s*(?:""|''|"open"|'open'|open))?)?\s*>\s*<summary\s*>([\s\S]*?)</summary\s*>"#, "i").captures(source)?;
    let summary = found.get(2)?.range();
    let after = found.get(0)?.end();
    let close = js_regex!(r"</details\s*>\s*$", "i").find(&source[after..]).map(|m| after + m.start());
    let rest = after..close.unwrap_or(source.len());
    let nested = names_details(&source[summary.clone()]) || names_details(&source[rest.clone()]);
    (!nested).then(|| Opener { starts_open: found.get(1).is_some(), summary: trimmed(source, summary), rest: trimmed(source, rest), closed: close.is_some() })
}

pub fn is_closer(source: &str) -> bool {
    js_regex!(r"^\s*</details\s*>\s*$", "i").is_match(source)
}

pub fn find(note: &str, blocks: &[Block]) -> Vec<Details> {
    let mut out = Vec::new();
    let mut open: Vec<(usize, bool)> = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        let BlockKind::Html { .. } = &block.kind else { continue };
        let source = note.get(block.range.clone()).unwrap_or("");
        if let Some(opener) = read_opener(source) {
            if opener.closed {
                out.push(Details { opener: at, closer: at, starts_open: opener.starts_open });
            } else {
                open.push((at, opener.starts_open));
            }
        } else if is_closer(source) {
            out.extend(open.pop().map(|(opener, starts_open)| Details { opener, closer: at, starts_open }));
        } else if names_details(source) {
            open.clear();
        }
    }
    out.sort_by_key(|d| d.opener);
    out
}

fn text_block(note: &str, range: Range<usize>) -> Block {
    let inlines: Vec<Inline> = tagged_text(note, range.clone());
    Block { kind: BlockKind::Paragraph, range, marks: Vec::new(), children: Vec::new(), inlines }
}

pub fn drawn_parts(note: &str, block: &Block) -> Option<(Block, Option<Block>)> {
    let opener = read_opener(note.get(block.range.clone())?)?;
    let moved = |r: Range<usize>| block.range.start + r.start..block.range.start + r.end;
    let rest = (!opener.rest.is_empty()).then(|| text_block(note, moved(opener.rest)));
    Some((text_block(note, moved(opener.summary)), rest))
}

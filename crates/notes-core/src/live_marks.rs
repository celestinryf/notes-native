use std::ops::Range;

use crate::markdown::{Block, BlockKind, Inline, InlineKind};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    pub marks: Vec<Range<usize>>,
    pub source: Vec<Range<usize>>,
}

impl Shown {
    pub fn shows_mark(&self, mark: &Range<usize>) -> bool {
        self.marks.contains(mark)
    }

    pub fn shows_source(&self, block: &Range<usize>) -> bool {
        self.source.contains(block)
    }
}

pub fn ordered(selection: &Range<usize>) -> Range<usize> {
    selection.start.min(selection.end)..selection.start.max(selection.end)
}

pub fn touches(range: &Range<usize>, selection: &Range<usize>) -> bool {
    selection.start <= range.end && selection.end >= range.start
}

pub fn inside(range: &Range<usize>, selection: &Range<usize>) -> bool {
    if selection.is_empty() { range.start < selection.start && selection.start < range.end } else { selection.start < range.end && selection.end > range.start }
}

pub fn line_around(text: &str, at: usize) -> Range<usize> {
    let at = at.min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |nl| nl + 1);
    let end = text[at..].find('\n').map_or(text.len(), |nl| at + nl);
    start..end
}

pub fn shows_whole_source(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Table | BlockKind::MathBlock { .. } | BlockKind::Html { .. } | BlockKind::Rule)
}

pub fn escape_span(text: &str, mark: &Range<usize>) -> Range<usize> {
    let next = text.get(mark.end..).and_then(|rest| rest.chars().next()).map_or(0, char::len_utf8);
    mark.start..mark.end + next
}

pub fn shown(text: &str, blocks: &[Block], selection: &Range<usize>) -> Shown {
    let selection = ordered(selection);
    let mut out = Shown::default();
    let first = blocks.partition_point(|b| b.range.end < selection.start);
    for block in blocks[first..].iter().take_while(|b| b.range.start <= selection.end) {
        visit_block(text, block, &selection, &mut out);
    }
    out
}

fn visit_block(text: &str, block: &Block, selection: &Range<usize>, out: &mut Shown) {
    if shows_whole_source(&block.kind) {
        if touches(&block.range, selection) {
            out.source.push(block.range.clone());
        } else {
            for child in &block.children {
                child.walk(&mut |b| visit_inlines(text, &b.inlines, selection, out));
            }
        }
        return;
    }
    match &block.kind {
        BlockKind::Heading { .. } | BlockKind::CodeFence { .. } => {
            if touches(&block.range, selection) {
                out.marks.extend(block.marks.iter().cloned());
            }
        }
        BlockKind::Quote => {
            for mark in &block.marks {
                if touches(&line_around(text, mark.start), selection) {
                    out.marks.push(mark.clone());
                }
            }
        }
        BlockKind::ListItem { .. } => {
            for mark in &block.marks {
                if inside(mark, selection) {
                    out.marks.push(mark.clone());
                }
            }
        }
        _ => {}
    }
    visit_inlines(text, &block.inlines, selection, out);
    for child in &block.children {
        visit_block(text, child, selection, out);
    }
}

fn visit_inlines(text: &str, inlines: &[Inline], selection: &Range<usize>, out: &mut Shown) {
    for inline in inlines {
        match inline.kind {
            InlineKind::Text { .. } => {
                for mark in &inline.marks {
                    if touches(&escape_span(text, mark), selection) {
                        out.marks.push(mark.clone());
                    }
                }
            }
            _ => {
                if touches(&inline.range, selection) {
                    out.marks.extend(inline.marks.iter().cloned());
                }
            }
        }
        visit_inlines(text, &inline.children, selection, out);
    }
}

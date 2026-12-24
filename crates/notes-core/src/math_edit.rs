use std::ops::Range;

use crate::markdown::{Block, BlockKind, Inline, InlineKind};
use crate::math::{block_latex_for_saving, display_latex_for_saving, inline_latex_for_saving, math_source};
use crate::source_edit::Edit;

pub const EMPTY_BLOCK: &str = "$$\n$$";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormulaKind {
    Inline,
    Display,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaSpot {
    pub kind: FormulaKind,
    pub range: Range<usize>,
    pub latex: String,
    pub in_table: bool,
    pub prefix: String,
}

impl FormulaSpot {
    pub fn is_block(&self) -> bool {
        self.kind == FormulaKind::Block
    }

    pub fn field_text(&self) -> String {
        if self.kind != FormulaKind::Block {
            return self.latex.clone();
        }
        let indent = self.prefix.len() - self.prefix.trim_end_matches([' ', '\t']).len();
        let mut lines: Vec<&str> = self.latex.split('\n').collect();
        if lines.first().is_some_and(|l| l.is_empty()) {
            lines.remove(0);
        }
        if lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let unindent = |line: &str| {
            let spaces = line.len() - line.trim_start_matches([' ', '\t']).len();
            line[spaces.min(indent)..].to_owned()
        };
        lines.into_iter().map(unindent).collect::<Vec<_>>().join("\n")
    }
}

fn container_prefix(text: &str, at: usize) -> String {
    let start = text[..at].rfind('\n').map_or(0, |nl| nl + 1);
    text[start..at].chars().map(|c| if c == '>' || c == '\t' { c } else { ' ' }).collect()
}

fn inline_spot(inlines: &[Inline], at: usize, in_table: bool) -> Option<FormulaSpot> {
    for inline in inlines {
        if let InlineKind::Math { latex, display } = &inline.kind
            && inline.range.start <= at
            && at <= inline.range.end
        {
            let kind = if *display { FormulaKind::Display } else { FormulaKind::Inline };
            return Some(FormulaSpot { kind, range: inline.range.clone(), latex: latex.clone(), in_table, prefix: String::new() });
        }
        if let Some(found) = inline_spot(&inline.children, at, in_table) {
            return Some(found);
        }
    }
    None
}

fn block_spot(text: &str, block: &Block, at: usize, in_table: bool) -> Option<FormulaSpot> {
    if at < block.range.start || at > block.range.end {
        return None;
    }
    if let BlockKind::MathBlock { latex } = &block.kind {
        return Some(FormulaSpot { kind: FormulaKind::Block, range: block.range.clone(), latex: latex.clone(), in_table, prefix: container_prefix(text, block.range.start) });
    }
    let in_table = in_table || block.kind == BlockKind::Table;
    if let Some(found) = inline_spot(&block.inlines, at, in_table) {
        return Some(found);
    }
    block.children.iter().find_map(|child| block_spot(text, child, at, in_table))
}

pub fn formula_at(text: &str, blocks: &[Block], at: usize) -> Option<FormulaSpot> {
    blocks.iter().find_map(|block| block_spot(text, block, at, false))
}

fn table_safe(latex: &str, in_table: bool) -> String {
    if !in_table {
        return latex.to_owned();
    }
    let mut out = String::with_capacity(latex.len());
    let mut previous = None;
    for c in latex.chars() {
        if c == '|' && previous != Some('\\') {
            out.push('\\');
        }
        previous = Some(c);
        out.push(c);
    }
    out
}

pub fn saved_latex(kind: FormulaKind, latex: &str) -> String {
    match kind {
        FormulaKind::Inline => inline_latex_for_saving(latex),
        FormulaKind::Display => display_latex_for_saving(&inline_latex_for_saving(latex)),
        FormulaKind::Block => block_latex_for_saving(latex),
    }
}

pub fn is_empty_formula(kind: FormulaKind, latex: &str) -> bool {
    saved_latex(kind, latex).trim().is_empty()
}

fn source_for(spot: &FormulaSpot, saved: &str) -> String {
    match spot.kind {
        FormulaKind::Inline => math_source(&table_safe(saved, spot.in_table), false),
        FormulaKind::Display => math_source(&table_safe(saved, spot.in_table), true),
        FormulaKind::Block => format!("$${}$$", saved.replace('\n', &format!("\n{}", spot.prefix))),
    }
}

fn mapped(selection: &Range<usize>, range: &Range<usize>, inserted: usize, settle: usize) -> Range<usize> {
    let place = |at: usize| {
        if at <= range.start {
            at
        } else if at > range.end {
            at - range.len() + inserted
        } else {
            settle
        }
    };
    place(selection.start)..place(selection.end)
}

fn removal(text: &str, range: &Range<usize>) -> Range<usize> {
    let after = text[range.end..].bytes().take_while(|&b| b == b'\n').count();
    let before = text[..range.start].bytes().rev().take_while(|&b| b == b'\n').count();
    let end = range.end + after;
    if end == text.len() {
        return range.start - before..end;
    }
    if range.start == 0 {
        return 0..end;
    }
    range.start..range.end + (before + after).saturating_sub(2).min(after)
}

pub fn formula_edit(text: &str, spot: &FormulaSpot, latex: &str, selection: &Range<usize>) -> Edit {
    let saved = saved_latex(spot.kind, latex);
    if saved.trim().is_empty() {
        let range = removal(text, &spot.range);
        let selection = mapped(selection, &range, 0, range.start);
        return Edit { range, text: String::new(), selection };
    }
    let source = source_for(spot, &saved);
    let end = spot.range.start + source.len();
    let rest = &text[spot.range.end..];
    let settle = if spot.is_block() && rest.starts_with('\n') { end + 1 } else { end };
    let selection = mapped(selection, &spot.range, source.len(), settle);
    Edit { range: spot.range.clone(), text: source, selection }
}

pub fn preview_edit(spot: &FormulaSpot, original: &str, current: &Range<usize>, latex: &str, selection: &Range<usize>) -> Edit {
    let saved = saved_latex(spot.kind, latex);
    let source = if saved.trim().is_empty() && !spot.is_block() { original.to_owned() } else { source_for(spot, &saved) };
    let settle = current.start + source.len();
    let selection = mapped(selection, current, source.len(), settle);
    Edit { range: current.clone(), text: source, selection }
}

pub fn restore_edit(original: &str, current: &Range<usize>, selection: &Range<usize>) -> Edit {
    let settle = current.start + original.len();
    let selection = mapped(selection, current, original.len(), settle);
    Edit { range: current.clone(), text: original.to_owned(), selection }
}

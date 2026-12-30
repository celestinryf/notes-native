use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::live_marks::ordered;
use crate::markdown::{Block, BlockKind, Inline};
use crate::source_edit::{self, Edit};

pub const UNDO_LIMIT: usize = 500;
pub const LINE_BREAK: &str = "\\\n";
pub const PARAGRAPH_BREAK: &str = "\n\n";

pub fn prev_boundary(text: &str, at: usize) -> usize {
    let at = at.min(text.len());
    text[..at].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
}

pub fn next_boundary(text: &str, at: usize) -> usize {
    let at = at.min(text.len());
    text[at..].graphemes(true).next().map_or(text.len(), |g| at + g.len())
}

pub fn word_at(text: &str, at: usize) -> Range<usize> {
    let at = at.min(text.len());
    let mut found = at..at;
    for (start, word) in text.split_word_bound_indices() {
        let end = start + word.len();
        if start <= at && at < end {
            return start..end;
        }
        if end == at {
            found = start..end;
        }
        if start > at {
            break;
        }
    }
    found
}

pub fn replace(selection: &Range<usize>, with: &str) -> Edit {
    let range = ordered(selection);
    let caret = range.start + with.len();
    Edit { range, text: with.to_owned(), selection: caret..caret }
}

pub fn backspace(text: &str, blocks: &[Block], selection: &Range<usize>) -> Option<Edit> {
    let range = ordered(selection);
    if !range.is_empty() {
        return Some(replace(&range, ""));
    }
    let at = range.start;
    if at == 0 {
        return None;
    }
    let path = path_at(blocks, at);
    if let Some(marker) = path.iter().rev().find_map(|b| marker_before(text, b, at)) {
        return Some(replace(&marker, ""));
    }
    if path.last().is_some_and(|b| b.range.start == at) {
        let before = &text[..at];
        let content_end = before.trim_end_matches([' ', '\t', '\n', '\r']).len();
        if before[content_end..].contains('\n') {
            return Some(replace(&(content_end..at), ""));
        }
    }
    Some(replace(&(prev_boundary(text, at)..at), ""))
}

fn marker_before(text: &str, item: &Block, at: usize) -> Option<Range<usize>> {
    if !matches!(item.kind, BlockKind::ListItem { .. }) {
        return None;
    }
    let start = item.marks.first()?.start;
    let end = item.marks.last()?.end;
    let gap = text.get(end..at)?;
    (gap.chars().all(|c| c == ' ' || c == '\t') && !text[start..end].contains('\n')).then_some(start..at)
}

pub fn delete_forward(text: &str, selection: &Range<usize>) -> Option<Edit> {
    let range = ordered(selection);
    if !range.is_empty() {
        return Some(replace(&range, ""));
    }
    (range.start < text.len()).then(|| replace(&(range.start..next_boundary(text, range.start)), ""))
}

pub fn path_at(blocks: &[Block], at: usize) -> Vec<&Block> {
    let mut path = Vec::new();
    let mut level = blocks;
    while let Some(block) = level.iter().find(|b| b.range.start <= at && at <= b.range.end) {
        path.push(block);
        level = &block.children;
    }
    path
}

fn in_code_or_table(path: &[&Block]) -> bool {
    path.iter().any(|b| matches!(b.kind, BlockKind::CodeFence { .. } | BlockKind::IndentedCode { .. } | BlockKind::Table))
}

pub fn enter(text: &str, blocks: &[Block], selection: &Range<usize>) -> Edit {
    let path = path_at(blocks, ordered(selection).start);
    if in_code_or_table(&path) {
        return replace(selection, "\n");
    }
    if path.iter().any(|b| matches!(b.kind, BlockKind::ListItem { .. })) {
        return source_edit::continue_list(text, selection).unwrap_or_else(|| replace(selection, "\n"));
    }
    replace(selection, PARAGRAPH_BREAK)
}

pub fn line_break(blocks: &[Block], selection: &Range<usize>) -> Edit {
    let path = path_at(blocks, ordered(selection).start);
    replace(selection, if in_code_or_table(&path) { "\n" } else { LINE_BREAK })
}

fn list_indent(list: &Block) -> Option<usize> {
    match list.kind {
        BlockKind::BulletList { .. } => Some(2),
        BlockKind::OrderedList { start, .. } => {
            let last = u64::from(start) + list.children.len().saturating_sub(1) as u64;
            Some(last.to_string().len() + 2)
        }
        _ => None,
    }
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].rfind('\n').map_or(0, |nl| nl + 1)
}

struct Reindented {
    region: Range<usize>,
    text: String,
    shifts: Vec<(usize, isize, usize)>,
}

impl Reindented {
    fn place(&self, at: usize) -> usize {
        if at < self.region.start {
            return at;
        }
        let mut moved: isize = 0;
        for &(start, delta, removed) in &self.shifts {
            if start > at {
                break;
            }
            if at < start + removed {
                return start.saturating_add_signed(moved);
            }
            moved += delta;
        }
        at.saturating_add_signed(moved)
    }

    fn edit(self, selection: &Range<usize>) -> Edit {
        let selection = self.place(selection.start)..self.place(selection.end);
        Edit { range: self.region, text: self.text, selection }
    }
}

fn reindent(text: &str, region: Range<usize>, change: impl Fn(&str) -> (usize, usize)) -> Reindented {
    let mut out = String::with_capacity(region.len() + 16);
    let mut shifts = Vec::new();
    let mut at = region.start;
    for line in text[region.clone()].split_inclusive('\n') {
        let (removed, added) = change(line);
        out.push_str(&" ".repeat(added));
        out.push_str(&line[removed..]);
        shifts.push((at, added as isize - removed as isize, removed));
        at += line.len();
    }
    Reindented { region, text: out, shifts }
}

fn innermost_item<'a>(path: &[&'a Block]) -> Option<(usize, &'a Block)> {
    path.iter().rposition(|b| matches!(b.kind, BlockKind::ListItem { .. })).map(|i| (i, path[i]))
}

pub fn nest(text: &str, blocks: &[Block], selection: &Range<usize>) -> Option<Edit> {
    let path = path_at(blocks, ordered(selection).start);
    let (i, item) = innermost_item(&path)?;
    let list = path.get(i.checked_sub(1)?)?;
    let index = list.children.iter().position(|c| c.range == item.range)?;
    if index == 0 {
        return None;
    }
    let width = list_indent(list)?;
    let region = line_start(text, item.range.start)..item.range.end;
    let nested = reindent(text, region, |line| (0, if line.trim().is_empty() { 0 } else { width }));
    Some(nested.edit(selection))
}

pub fn lift(text: &str, blocks: &[Block], selection: &Range<usize>) -> Option<Edit> {
    let path = path_at(blocks, ordered(selection).start);
    let (i, item) = innermost_item(&path)?;
    let (_, outer) = innermost_item(&path[..i])?;
    let outer_index = path.iter().position(|b| b.range == outer.range && b.kind == outer.kind)?;
    let outer_list = path.get(outer_index.checked_sub(1)?)?;
    let width = list_indent(outer_list)?;
    let region = line_start(text, item.range.start)..item.range.end;
    let lifted = reindent(text, region, |line| {
        let spaces = line.len() - line.trim_start_matches(' ').len();
        (spaces.min(width), 0)
    });
    Some(lifted.edit(selection))
}

fn moved_start(p: usize, at: usize, removed: usize, inserted: usize) -> usize {
    if p < at {
        p
    } else if p >= at + removed {
        p - removed + inserted
    } else {
        at
    }
}

fn moved_end(p: usize, at: usize, removed: usize, inserted: usize) -> usize {
    if p < at {
        p
    } else if p >= at + removed {
        p - removed + inserted
    } else {
        at + inserted
    }
}

fn move_range(r: &mut Range<usize>, at: usize, removed: usize, inserted: usize) {
    let start = moved_start(r.start, at, removed, inserted);
    let end = moved_end(r.end, at, removed, inserted).max(start);
    *r = start..end;
}

pub fn shift_range(r: &Range<usize>, edit: &Range<usize>, inserted: usize) -> Range<usize> {
    let mut moved = r.clone();
    move_range(&mut moved, edit.start, edit.len(), inserted);
    moved
}

fn shift_inline(inline: &mut Inline, at: usize, removed: usize, inserted: usize) {
    move_range(&mut inline.range, at, removed, inserted);
    inline.marks.iter_mut().for_each(|m| move_range(m, at, removed, inserted));
    inline.children.iter_mut().for_each(|c| shift_inline(c, at, removed, inserted));
}

pub fn shift(blocks: &mut [Block], edit: &Range<usize>, inserted: usize) {
    for block in blocks {
        move_range(&mut block.range, edit.start, edit.len(), inserted);
        block.marks.iter_mut().for_each(|m| move_range(m, edit.start, edit.len(), inserted));
        block.inlines.iter_mut().for_each(|i| shift_inline(i, edit.start, edit.len(), inserted));
        shift(&mut block.children, edit, inserted);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Step {
    at: usize,
    removed: String,
    inserted: String,
    before: Range<usize>,
    after: Range<usize>,
    typing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

pub fn is_typing(edit: &Edit) -> bool {
    edit.range.is_empty() && !edit.text.is_empty() && !edit.text.contains('\n')
}

impl History {
    pub fn record(&mut self, before_text: &str, edit: &Edit, before: &Range<usize>) {
        self.add(before_text, edit, before, is_typing(edit));
    }

    pub fn record_alone(&mut self, before_text: &str, edit: &Edit, before: &Range<usize>) {
        self.add(before_text, edit, before, false);
    }

    fn add(&mut self, before_text: &str, edit: &Edit, before: &Range<usize>, typing: bool) {
        self.redo.clear();
        if let Some(last) = self.undo.last_mut()
            && typing
            && last.typing
            && edit.range.start == last.at + last.inserted.len()
        {
            last.inserted.push_str(&edit.text);
            last.after = edit.selection.clone();
            return;
        }
        self.undo.push(Step {
            at: edit.range.start,
            removed: before_text[edit.range.clone()].to_owned(),
            inserted: edit.text.clone(),
            before: before.clone(),
            after: edit.selection.clone(),
            typing,
        });
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
    }

    pub fn end_typing(&mut self) {
        if let Some(last) = self.undo.last_mut() {
            last.typing = false;
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> Option<Edit> {
        let mut step = self.undo.pop()?;
        step.typing = false;
        let edit = Edit { range: step.at..step.at + step.inserted.len(), text: step.removed.clone(), selection: step.before.clone() };
        self.redo.push(step);
        Some(edit)
    }

    pub fn redo(&mut self) -> Option<Edit> {
        let step = self.redo.pop()?;
        let edit = Edit { range: step.at..step.at + step.removed.len(), text: step.inserted.clone(), selection: step.after.clone() };
        self.undo.push(step);
        Some(edit)
    }
}

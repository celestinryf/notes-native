use std::ops::Range;

use crate::front_matter::split_front_matter;
use crate::html_markdown::Converted;
use crate::live_edit::{LINE_BREAK, path_at};
use crate::live_marks::{line_around, ordered};
use crate::markdown::{Block, BlockKind, Inline, InlineKind, parse};
use crate::source_edit::Edit;

const LONGEST_CHECKED: usize = 20_000;
const STAND_IN: &str = "\u{E000}";

fn is_gap(text: &str) -> bool {
    text.trim_matches([' ', '\t', '\r', '\n']).is_empty()
}

fn inside_whole(inlines: &[Inline], at: usize) -> bool {
    inlines.iter().any(|inline| {
        let inside = inline.range.start < at && at < inline.range.end;
        let whole = matches!(
            inline.kind,
            InlineKind::Code { .. }
                | InlineKind::Math { .. }
                | InlineKind::Link { .. }
                | InlineKind::Image { .. }
                | InlineKind::WikiLink { .. }
                | InlineKind::Html { .. }
                | InlineKind::TagBreak
        );
        let in_tag = matches!(inline.kind, InlineKind::Tag { .. }) && inline.marks.iter().any(|m| m.start < at && at < m.end);
        inside && (whole || in_tag || inside_whole(&inline.children, at))
    })
}

fn end_of_words(text: &str, at: usize) -> usize {
    let line = line_around(text, at);
    let before = &text[line.start..at];
    if is_gap(before) { at } else { line.start + before.trim_end_matches([' ', '\t']).len() }
}

pub fn takes_only_text(text: &str, blocks: &[Block], selection: &Range<usize>) -> bool {
    let at = end_of_words(text, ordered(selection).start);
    let path = path_at(blocks, at);
    let as_written =
        |kind: &BlockKind| matches!(kind, BlockKind::CodeFence { .. } | BlockKind::IndentedCode { .. } | BlockKind::Table | BlockKind::MathBlock { .. } | BlockKind::Html { .. });
    at < split_front_matter(text).front.len() || path.iter().any(|b| as_written(&b.kind)) || path.last().is_some_and(|b| inside_whole(&b.inlines, at))
}

fn holds(block: &Block, text: &str, at: usize) -> bool {
    let line = line_around(text, at);
    let marks = match block.kind {
        BlockKind::Quote => block.marks.len(),
        BlockKind::ListItem { .. } => 1,
        _ => return false,
    };
    block.marks.iter().take(marks).filter(|m| line.contains(&m.start)).all(|m| m.end <= at || (is_gap(&text[at..line.end]) && m.start < at))
}

fn holder<'a>(path: &[&'a Block], text: &str, at: usize) -> Option<(usize, &'a Block)> {
    path.iter().enumerate().rev().find(|(_, b)| holds(b, text, at)).map(|(i, b)| (i, *b))
}

fn line_prefix(text: &str, container: Option<&Block>) -> String {
    let Some((block, mark)) = container.and_then(|b| Some((b, b.marks.first()?))) else { return String::new() };
    let start = line_around(text, block.range.start).start;
    let mut prefix: String = text[start..mark.end].chars().map(|c| if matches!(c, '>' | '\t') { c } else { ' ' }).collect();
    if !prefix.ends_with([' ', '\t']) {
        prefix.push(' ');
    }
    prefix
}

fn with_prefix(markdown: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    for (i, line) in markdown.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
            out.push_str(if line.is_empty() { prefix.trim_end() } else { prefix });
        }
        out.push_str(line);
    }
    out
}

fn empty_item<'a>(text: &str, path: &[&'a Block], range: &Range<usize>) -> Option<(usize, &'a Block)> {
    let (at, item) = holder(path, text, range.start)?;
    let content = item.marks.first()?.end..line_around(text, range.end).end.max(item.range.end);
    let written = text.get(content.clone())?.trim();
    let empty = matches!(item.kind, BlockKind::ListItem { .. }) && matches!(written, "" | "[ ]") && content.start <= range.start && range.end <= content.end;
    empty.then_some((at, item))
}

fn task_box<'a>(path: &[&'a Block]) -> Option<&'a Range<usize>> {
    let item = path.iter().rfind(|b| matches!(b.kind, BlockKind::ListItem { task: Some(_) }))?;
    item.marks.get(1)
}

fn shown_text(markdown: &str) -> String {
    let mut out = String::new();
    for block in &parse(markdown) {
        block.walk(&mut |block| {
            for inline in &block.inlines {
                inline.walk(&mut |inline| match &inline.kind {
                    InlineKind::Text { text } => out.push_str(text),
                    InlineKind::Code { code } => out.push_str(code),
                    InlineKind::Image { src, .. } => out.push_str(src),
                    InlineKind::WikiLink { raw, .. } => out.push_str(raw),
                    InlineKind::Math { latex, .. } => out.push_str(latex),
                    InlineKind::Html { html } => out.push_str(html),
                    InlineKind::EscapedDollar => out.push('$'),
                    InlineKind::SoftBreak | InlineKind::HardBreak | InlineKind::TagBreak => out.push(' '),
                    InlineKind::Emphasis | InlineKind::Strong | InlineKind::Strike | InlineKind::Link { .. } | InlineKind::Tag { .. } => {}
                });
            }
        });
    }
    out
}

fn reads_as_pasted(text: &str, around: Option<&&Block>, edit: &Edit, pasted: &str) -> bool {
    let line = line_around(text, edit.range.start).start..line_around(text, edit.range.end).end;
    let alone = is_gap(&text[line.start..edit.range.start]) && is_gap(&text[edit.range.end..line.end]);
    if alone {
        return true;
    }
    let area = around.map_or(line.clone(), |b| b.range.start.min(line.start)..b.range.end.max(line.end));
    let with = |inserted: &str| shown_text(&format!("{}{inserted}{}", &text[area.start..edit.range.start], &text[edit.range.end..area.end]));
    if area.len() + edit.text.len() > LONGEST_CHECKED {
        return false;
    }
    let (before, after) = (edit.text.len() - edit.text.trim_start().len(), edit.text.trim_end().len());
    let spaced = format!("{}{STAND_IN}{}", &edit.text[..before], &edit.text[after.max(before)..]);
    with(&edit.text) == with(&spaced).replace(STAND_IN, &shown_text(pasted))
}

pub fn place_markdown(text: &str, blocks: &[Block], selection: &Range<usize>, pasted: &Converted) -> Option<Edit> {
    let mut range = ordered(selection);
    let path = path_at(blocks, end_of_words(text, range.start));
    let after_box = task_box(&path).map(|task| task.end + 1);
    if after_box == Some(range.start + 1) {
        range = range.start + 1..range.end.max(range.start + 1);
    }
    let container = holder(&path, text, range.start).map(|(_, b)| b);
    let prefix = line_prefix(text, container);
    if pasted.one_paragraph {
        let in_heading = path.iter().any(|b| matches!(b.kind, BlockKind::Heading { .. }));
        let inserted = if in_heading { pasted.markdown.replace(LINE_BREAK, " ") } else { with_prefix(&pasted.markdown, &prefix) };
        let edit = edit(range, inserted.len(), inserted);
        return reads_as_pasted(text, path.first(), &edit, pasted.markdown.trim()).then_some(edit);
    }
    if pasted.starts_with_list
        && let Some((at, item)) = empty_item(text, &path, &range)
    {
        let outer = line_prefix(text, holder(&path[..at], text, range.start).map(|(_, b)| b));
        let inserted = with_prefix(&pasted.markdown, &outer);
        return Some(edit(item.range.start..line_around(text, range.end).end, inserted.len(), inserted));
    }
    let line = line_around(text, range.start);
    let on_first_line = container.is_some_and(|b| line.contains(&b.range.start));
    let words = container.and_then(|b| b.marks.iter().map(|m| m.end).filter(|end| (line.start..=range.start).contains(end)).max());
    let lead = &text[words.unwrap_or(line.start)..range.start];
    let tail = &text[range.end..line_around(text, range.end).end];
    let quiet = prefix.trim_end();
    let has_words = |line: &str| !is_gap(line.trim_start_matches(['>', ' ', '\t']));
    let above = line.start > 0 && has_words(&text[line_around(text, line.start - 1)]);
    let below = text.get(range.end + tail.len() + 1..).is_some_and(|rest| has_words(&rest[..rest.find('\n').unwrap_or(rest.len())]));
    let (start, before) = if !is_gap(lead) {
        (end_of_words(text, range.start), format!("\n{quiet}\n{prefix}"))
    } else if on_first_line && after_box != Some(range.start) {
        (range.start, String::new())
    } else if on_first_line {
        (range.start - 1, format!("\n{quiet}\n{prefix}"))
    } else {
        (line.start, if above { format!("{quiet}\n{prefix}") } else { prefix.clone() })
    };
    let (end, after) = if !is_gap(tail) {
        (range.end + (tail.len() - tail.trim_start_matches([' ', '\t']).len()), format!("\n{quiet}\n{prefix}"))
    } else if below {
        (range.end, format!("\n{quiet}"))
    } else {
        (range.end, String::new())
    };
    let inserted = format!("{before}{}", with_prefix(&pasted.markdown, &prefix));
    Some(edit(start..end, inserted.len(), inserted + &after))
}

fn edit(range: Range<usize>, caret: usize, text: String) -> Edit {
    let caret = range.start + caret;
    Edit { range, text, selection: caret..caret }
}

pub fn follow(target: &Range<usize>, edited: &Range<usize>, inserted: usize) -> Range<usize> {
    if edited.start >= target.end {
        target.clone()
    } else if edited.end <= target.start {
        target.start - edited.len() + inserted..target.end - edited.len() + inserted
    } else {
        edited.start..edited.start
    }
}

pub fn selection_after(selection: &Range<usize>, target: &Range<usize>, edit: &Edit) -> Range<usize> {
    if ordered(selection) == *target {
        return edit.selection.clone();
    }
    let moved = |at: usize| {
        if at < edit.range.start {
            at
        } else if at >= edit.range.end {
            at - edit.range.len() + edit.text.len()
        } else {
            edit.range.start + edit.text.len()
        }
    };
    moved(selection.start)..moved(selection.end)
}

use std::collections::HashSet;
use std::ops::Range;

use crate::front_matter::split_front_matter;
use crate::live_edit::path_at;
use crate::live_marks::ordered;
use crate::markdown::{Block, BlockKind, Inline, InlineKind, Rgba, TagStyle, parse_with_tags};
use crate::source_edit::Edit;
use crate::themes::TextColor;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Underline,
    Highlight,
    Color(TextColor),
}

impl Format {
    pub fn tags(&self) -> (String, &'static str) {
        match self {
            Self::Underline => ("<u>".to_owned(), "</u>"),
            Self::Highlight => ("<mark>".to_owned(), "</mark>"),
            Self::Color(color) => (format!("<span style=\"color:{}\">", color.hex()), "</span>"),
        }
    }

    fn style(&self) -> TagStyle {
        match self {
            Self::Underline => TagStyle::Underline,
            Self::Highlight => TagStyle::Highlight,
            Self::Color(TextColor { rgb: [r, g, b], .. }) => TagStyle::Colors { text: Some(Rgba { r: *r, g: *g, b: *b, a: 255 }), ground: None },
        }
    }

    fn is_kin(&self, style: &TagStyle) -> bool {
        match self {
            Self::Color(_) => matches!(style, TagStyle::Colors { text: Some(_), ground: None }),
            _ => *style == self.style(),
        }
    }

    fn kin<'a>(&self, inline: &'a Inline) -> Option<&'a TagStyle> {
        match &inline.kind {
            InlineKind::Tag { style } if self.is_kin(style) => Some(style),
            _ => None,
        }
    }
}

struct Wrap {
    range: Range<usize>,
    open: String,
    close: String,
}

#[derive(Default)]
struct Plan {
    wraps: Vec<Wrap>,
    cuts: Vec<Range<usize>>,
}

fn overlap(a: &Range<usize>, b: &Range<usize>) -> Range<usize> {
    let start = a.start.max(b.start);
    start..a.end.min(b.end).max(start)
}

fn inner(inline: &Inline) -> Range<usize> {
    match (inline.marks.first(), inline.marks.last()) {
        (Some(open), Some(close)) if inline.marks.len() > 1 => open.end..close.start,
        _ => inline.range.clone(),
    }
}

fn holds_text(kind: &InlineKind) -> bool {
    matches!(kind, InlineKind::Emphasis | InlineKind::Strong | InlineKind::Strike | InlineKind::Link { .. } | InlineKind::Tag { .. })
}

fn is_break(kind: &InlineKind) -> bool {
    matches!(kind, InlineKind::SoftBreak | InlineKind::HardBreak | InlineKind::TagBreak)
}

fn without_tags(list: &[Inline], cut: &HashSet<usize>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(list.len());
    for inline in list {
        let children = without_tags(&inline.children, cut);
        if matches!(inline.kind, InlineKind::Tag { .. }) && cut.contains(&inline.range.start) {
            out.extend(children);
        } else {
            out.push(Inline { children, ..inline.clone() });
        }
    }
    out
}

struct Runs<'a> {
    text: &'a str,
    at: Range<usize>,
    run: Option<Range<usize>>,
    out: Vec<Range<usize>>,
}

impl Runs<'_> {
    fn add(&mut self, part: Range<usize>) {
        self.run = Some(self.run.as_ref().map_or(part.start, |run| run.start)..part.end);
    }

    fn end(&mut self) {
        let Some(run) = self.run.take() else { return };
        let text = &self.text[run.clone()];
        let start = run.start + (text.len() - text.trim_start().len());
        let end = run.start + text.trim_end().len();
        if start < end {
            self.out.push(start..end);
        }
    }

    fn visit(&mut self, list: &[Inline]) {
        for inline in list.iter().filter(|i| !i.range.is_empty()) {
            let part = overlap(&inline.range, &self.at);
            if part.is_empty() {
                self.end();
                continue;
            }
            if is_break(&inline.kind) {
                continue;
            }
            if matches!(inline.kind, InlineKind::Text { .. }) {
                self.add(self.whole_escapes(inline, part));
                continue;
            }
            let content = inner(inline);
            if !holds_text(&inline.kind) || (self.at.start <= content.start && content.end <= self.at.end) {
                self.add(inline.range.clone());
                continue;
            }
            self.end();
            self.visit(&inline.children);
            self.end();
        }
    }

    fn whole_escapes(&self, inline: &Inline, part: Range<usize>) -> Range<usize> {
        let (mut start, mut end) = (part.start, part.end);
        for mark in &inline.marks {
            if mark.end == start {
                start = mark.start;
            }
            if mark.end == end {
                end += self.text[end..].chars().next().map_or(0, char::len_utf8);
            }
        }
        start..end
    }
}

fn runs(text: &str, list: &[Inline], at: &Range<usize>) -> Vec<Range<usize>> {
    let mut runs = Runs { text, at: at.clone(), run: None, out: Vec::new() };
    runs.visit(list);
    runs.end();
    runs.out
}

fn kin_tags<'a>(list: &'a [Inline], format: &Format, out: &mut Vec<&'a Inline>) {
    for inline in list {
        if format.kin(inline).is_some() {
            out.push(inline);
        }
        kin_tags(&inline.children, format, out);
    }
}

fn all_have(text: &str, list: &[Inline], at: &Range<usize>, format: &Format, have: bool) -> bool {
    list.iter().all(|inline| {
        let part = overlap(&inline.range, at);
        if part.is_empty() || is_break(&inline.kind) {
            return true;
        }
        if holds_text(&inline.kind) {
            let have = format.kin(inline).map_or(have, |style| *style == format.style());
            return all_have(text, &inline.children, at, format, have);
        }
        have || (matches!(inline.kind, InlineKind::Text { .. }) && text[part].trim().is_empty())
    })
}

fn leaves<'a>(blocks: &'a [Block], at: &Range<usize>, out: &mut Vec<&'a Block>) {
    for block in blocks.iter().filter(|b| !overlap(&b.range, at).is_empty()) {
        if !block.inlines.is_empty() {
            out.push(block);
        }
        leaves(&block.children, at, out);
    }
}

fn cut_tags(plan: &mut Plan, tags: &[&Inline]) {
    plan.cuts.extend(tags.iter().flat_map(|tag| tag.marks.iter().cloned()));
}

fn hull(a: &Range<usize>, b: &Range<usize>) -> Range<usize> {
    a.start.min(b.start)..a.end.max(b.end)
}

fn ends_of(runs: &[Range<usize>]) -> Option<Range<usize>> {
    Some(runs.first()?.start..runs.last()?.end)
}

fn plan_adding(text: &str, leaf: &Block, at: &Range<usize>, format: &Format, plan: &mut Plan) -> Option<Range<usize>> {
    let mut kin = Vec::new();
    kin_tags(&leaf.inlines, format, &mut kin);
    let same = |tag: &Inline| format.kin(tag) == Some(&format.style());
    let mut at = at.clone();
    loop {
        let replaced = |tag: &&Inline| hull(&at, &inner(tag)) == at || (same(tag) && !overlap(&inner(tag), &at).is_empty());
        let cut: Vec<&Inline> = kin.iter().copied().filter(replaced).collect();
        let starts: HashSet<usize> = cut.iter().map(|tag| tag.range.start).collect();
        let found = runs(text, &without_tags(&leaf.inlines, &starts), &at);
        let ends = ends_of(&found)?;
        let joins = |tag: &&Inline| same(tag) && (cut.contains(tag) || tag.range.end == ends.start || tag.range.start == ends.end);
        let grown = kin.iter().copied().filter(joins).fold(at.clone(), |grown, tag| hull(&grown, &inner(tag)));
        if grown == at {
            cut_tags(plan, &cut);
            let (open, close) = format.tags();
            plan.wraps.extend(found.into_iter().map(|range| Wrap { range, open: open.clone(), close: close.to_owned() }));
            return Some(ends);
        }
        at = grown;
    }
}

fn plan_removing(text: &str, leaf: &Block, at: &Range<usize>, format: &Format, plan: &mut Plan) -> Option<Range<usize>> {
    let mut kin = Vec::new();
    kin_tags(&leaf.inlines, format, &mut kin);
    let cut: Vec<&Inline> = kin.into_iter().filter(|tag| format.kin(tag) == Some(&format.style()) && !overlap(&inner(tag), at).is_empty()).collect();
    let starts: HashSet<usize> = cut.iter().map(|tag| tag.range.start).collect();
    let list = without_tags(&leaf.inlines, &starts);
    let ends = ends_of(&runs(text, &list, at))?;
    for tag in &cut {
        let [open, close] = tag.marks.as_slice() else { continue };
        for kept in [open.end..ends.start, ends.end..close.start] {
            let wrap = |range| Wrap { range, open: text[open.clone()].to_owned(), close: text[close.clone()].to_owned() };
            plan.wraps.extend(runs(text, &list, &kept).into_iter().map(wrap));
        }
    }
    cut_tags(plan, &cut);
    Some(ends)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    TargetEnd,
    Close { inner_first: usize, last_first: usize, tag: String },
    Open { outer_first: usize, order: usize, tag: String },
    TargetStart,
    Cut { to: usize },
}

fn written(text: &str, plan: Plan, target: &Range<usize>) -> Edit {
    let mut steps = vec![(target.start, Step::TargetStart), (target.end, Step::TargetEnd)];
    for (order, Wrap { range, open, close }) in plan.wraps.into_iter().enumerate() {
        steps.push((range.start, Step::Open { outer_first: usize::MAX - range.end, order, tag: open }));
        steps.push((range.end, Step::Close { inner_first: usize::MAX - range.start, last_first: usize::MAX - order, tag: close }));
    }
    steps.extend(plan.cuts.into_iter().map(|cut| (cut.start, Step::Cut { to: cut.end })));
    steps.sort();
    let from = steps.first().map_or(target.start, |(at, _)| *at);
    let mut out = String::new();
    let mut at = from;
    let mut selection = target.clone();
    for (place, step) in steps {
        out.push_str(&text[at..place]);
        at = place;
        match step {
            Step::TargetStart => selection.start = from + out.len(),
            Step::TargetEnd => selection.end = from + out.len(),
            Step::Open { tag, .. } | Step::Close { tag, .. } => out.push_str(&tag),
            Step::Cut { to } => at = to,
        }
    }
    Edit { range: from..at, text: out, selection }
}

fn all_blocks<'a>(blocks: &'a [Block], out: &mut Vec<&'a Block>) {
    for block in blocks {
        out.push(block);
        all_blocks(&block.children, out);
    }
}

#[derive(Debug, PartialEq)]
struct Letter<'a> {
    source: &'a str,
    around: Vec<&'a InlineKind>,
}

fn letters<'a>(
    text: &'a str,
    list: &'a [Inline],
    format: &Format,
    around: &mut Vec<&'a InlineKind>,
    kin: Option<&'a TagStyle>,
    out: &mut Vec<(usize, Letter<'a>, Option<&'a TagStyle>)>,
) {
    for inline in list {
        if holds_text(&inline.kind) {
            let own = format.kin(inline);
            if own.is_none() {
                around.push(&inline.kind);
            }
            letters(text, &inline.children, format, around, own.or(kin), out);
            if own.is_none() {
                around.pop();
            }
        } else if let InlineKind::Text { .. } = &inline.kind {
            let source = &text[inline.range.clone()];
            let split = source.char_indices().map(|(i, c)| (inline.range.start + i, Letter { source: &source[i..i + c.len_utf8()], around: around.clone() }, kin));
            out.extend(split);
        } else {
            let mut around = around.clone();
            around.push(&inline.kind);
            out.push((inline.range.start, Letter { source: &text[inline.range.clone()], around }, kin));
        }
    }
}

fn read_text(list: &[Inline]) -> String {
    list.iter()
        .map(|inline| match &inline.kind {
            InlineKind::Text { text } => text.clone(),
            _ => read_text(&inline.children),
        })
        .collect()
}

struct Wanted<'a> {
    runs: &'a [Range<usize>],
    has: bool,
}

fn keeps_the_rest(text: &str, blocks: &[Block], edit: &Edit, format: &Format, wanted: &Wanted) -> bool {
    let after = edit.apply(text);
    let after_blocks = parse_with_tags(&after);
    let (mut old, mut new) = (Vec::new(), Vec::new());
    all_blocks(blocks, &mut old);
    all_blocks(&after_blocks, &mut new);
    if old.len() != new.len() || old.iter().zip(&new).any(|(a, b)| a.kind != b.kind) {
        return false;
    }
    old.iter().zip(&new).filter(|(a, _)| a.range.start <= edit.range.end && edit.range.start <= a.range.end).all(|(a, b)| {
        let (mut before, mut now) = (Vec::new(), Vec::new());
        letters(text, &a.inlines, format, &mut Vec::new(), None, &mut before);
        letters(&after, &b.inlines, format, &mut Vec::new(), None, &mut now);
        before.len() == now.len()
            && read_text(&a.inlines) == read_text(&b.inlines)
            && before.iter().zip(&now).all(|((at, letter, had), (_, same, has))| {
                let next = wanted.runs.partition_point(|run| run.end <= *at);
                let formatted = match wanted.runs.get(next).is_some_and(|run| run.contains(at)) {
                    _ if letter.source.trim().is_empty() => true,
                    true => (*has == Some(&format.style())) == wanted.has,
                    false => had == has,
                };
                letter == same && formatted
            })
    })
}

fn attempt(text: &str, blocks: &[Block], selection: &Range<usize>, format: &Format) -> Option<Edit> {
    let mut found = Vec::new();
    leaves(blocks, selection, &mut found);
    let mut chosen = Vec::new();
    found.retain(|leaf| {
        let runs = runs(text, &leaf.inlines, selection);
        let any = !runs.is_empty();
        chosen.extend(runs);
        any
    });
    let whole = ends_of(&chosen)?;
    let removing = found.iter().all(|leaf| all_have(text, &leaf.inlines, selection, format, false));
    let mut plan = Plan::default();
    let mut ends = Vec::new();
    for leaf in found {
        let at = overlap(&leaf.range, selection);
        ends.extend(if removing { plan_removing(text, leaf, &at, format, &mut plan) } else { plan_adding(text, leaf, &at, format, &mut plan) });
    }
    let edit = written(text, plan, &overlap(&ends_of(&ends)?, &whole));
    keeps_the_rest(text, blocks, &edit, format, &Wanted { runs: &chosen, has: !removing }).then_some(edit)
}

fn widened(blocks: &[Block], selection: &Range<usize>) -> Range<usize> {
    let mut found = Vec::new();
    leaves(blocks, selection, &mut found);
    found
        .iter()
        .flat_map(|leaf| &leaf.inlines)
        .filter(|i| holds_text(&i.kind) && !overlap(&i.range, selection).is_empty())
        .fold(selection.clone(), |grown, i| hull(&grown, &i.range))
}

fn tag_around<'a>(list: &'a [Inline], at: usize, format: &Format) -> Option<&'a Inline> {
    list.iter().filter(|i| i.range.start <= at && at <= i.range.end).find_map(|inline| {
        let content = inner(inline);
        let own = || (format.kin(inline) == Some(&format.style()) && content.start <= at && at <= content.end).then_some(inline);
        tag_around(&inline.children, at, format).or_else(own)
    })
}

fn tag_starts_at(blocks: &[Block], at: usize) -> bool {
    let mut found = false;
    for block in blocks {
        block.walk(&mut |b| b.inlines.iter().for_each(|i| i.walk(&mut |i| found |= matches!(i.kind, InlineKind::Tag { .. }) && i.range.start == at)));
    }
    found
}

fn words_in(blocks: &[Block]) -> (Vec<&BlockKind>, String) {
    let mut all = Vec::new();
    all_blocks(blocks, &mut all);
    let mut text: String = all.iter().map(|b| read_text(&b.inlines)).collect();
    text.retain(|c| !c.is_whitespace());
    (all.iter().filter(|b| b.kind != BlockKind::Paragraph).map(|b| &b.kind).collect(), text)
}

fn at_caret(text: &str, blocks: &[Block], at: usize, format: &Format) -> Option<Edit> {
    if at < split_front_matter(text).front.len() {
        return None;
    }
    let last = path_at(blocks, at).last().copied();
    if let Some(tag) = last.and_then(|leaf| tag_around(&leaf.inlines, at, format)) {
        let content = inner(tag);
        let caret = at - (content.start - tag.range.start);
        let edit = Edit { range: tag.range.clone(), text: text[content].to_owned(), selection: caret..caret };
        let fits = words_in(blocks) == words_in(&parse_with_tags(&edit.apply(text)));
        return fits.then_some(edit);
    }
    let (open, close) = format.tags();
    let caret = at + open.len();
    let edit = Edit { range: at..at, text: format!("{open}{close}"), selection: caret..caret };
    let after = parse_with_tags(&edit.apply(text));
    let fits = match last {
        Some(leaf) if !leaf.inlines.is_empty() => keeps_the_rest(text, blocks, &edit, format, &Wanted { runs: &[], has: false }),
        Some(leaf) => matches!(leaf.kind, BlockKind::Paragraph | BlockKind::Heading { .. } | BlockKind::Quote | BlockKind::ListItem { .. } | BlockKind::TableCell { .. }),
        None => true,
    };
    (fits && words_in(blocks) == words_in(&after) && tag_starts_at(&after, at)).then_some(edit)
}

pub fn toggle(text: &str, blocks: &[Block], selection: &Range<usize>, format: &Format) -> Option<Edit> {
    let range = ordered(selection);
    if range.is_empty() {
        return at_caret(text, blocks, range.start, format);
    }
    attempt(text, blocks, &range, format).or_else(|| attempt(text, blocks, &widened(blocks, &range), format))
}

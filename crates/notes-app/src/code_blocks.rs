use std::collections::HashMap;
use std::mem::size_of;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::input::Rope;
use gpui_kit::component::highlighter::SyntaxHighlighter;
use gpui_kit::{App, Context, Task, Window};
use notes_core::live_marks::line_around;
use notes_core::markdown::{Block, BlockKind};

use crate::copy_button::{CopyState, Copying};
use crate::highlight::{EDIT_PARSE_BUDGET, FIRST_PARSE_BUDGET, PARSE_PAUSE, Tinted, grammar_for_fence, load_grammars, tints_of};

pub const FIRST_INLINE_MAX: usize = 4 * 1024;
pub const EDIT_INLINE_MAX: usize = 16 * 1024;
pub const KEPT_COLOURS: usize = 16 * 1024 * 1024;
const COSTLY_FIRST_PARSE: [&str; 2] = ["rust", "html"];
pub const DRAWN_WHOLE_MAX: usize = 4_096;
pub const DRAWN_PART_MAX: usize = 16_384;
pub const LINES_AROUND_VIEW: usize = 200;
const TAB_STOP: usize = 4;

pub type CopyCodeFn = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Piece {
    at: usize,
    source: usize,
    len: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeText {
    pub code: String,
    pieces: Vec<Piece>,
}

fn columns(prefix: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(prefix.len());
    for c in prefix.chars() {
        let width = if c == '\t' { TAB_STOP - out.len() % TAB_STOP } else { 1 };
        out.extend(std::iter::repeat_n(c, width));
    }
    out
}

fn content_start(line: &str, prefix: &[char]) -> usize {
    let mut column = 0;
    for (at, c) in line.char_indices() {
        match prefix.get(column) {
            None => return at,
            Some('>') if c == '>' => column += 1,
            Some(_) if c == ' ' => column += 1,
            Some(_) if c == '\t' => column += TAB_STOP - column % TAB_STOP,
            Some(_) => return at,
        }
    }
    line.len()
}

impl CodeText {
    pub fn of(text: &str, block: &Block) -> Self {
        let mut out = Self::default();
        let Some(open) = block.marks.first() else { return out };
        let first = line_around(text, open.start);
        let start = first.end + 1;
        let end = match block.marks.get(1) {
            Some(close) => line_around(text, close.start).start.saturating_sub(1),
            None => block.range.end,
        };
        let Some(body) = text.get(start..end) else { return out };
        let prefix = columns(text.get(first.start..open.start).unwrap_or(""));
        let mut from = start;
        for (n, line) in body.split('\n').enumerate() {
            let content = line.strip_suffix('\r').unwrap_or(line);
            let skipped = content_start(content, &prefix);
            if n > 0 {
                out.code.push('\n');
            }
            out.push(&content[skipped..], from + skipped);
            from += line.len() + 1;
        }
        if block.marks.len() == 1 {
            out.drop_closing_fence(text.get(open.clone()).unwrap_or(""));
        }
        out
    }

    fn drop_closing_fence(&mut self, open: &str) {
        let open = open.trim_start();
        let Some(mark) = open.chars().next() else { return };
        let run = open.chars().take_while(|c| *c == mark).count();
        let start = self.code.rfind('\n');
        let last = self.code[start.map_or(0, |at| at + 1)..].trim();
        if last.chars().all(|c| c == mark) && last.chars().count() >= run {
            let end = start.unwrap_or(0);
            self.code.truncate(end);
            self.pieces.retain(|p| p.at < end);
            if let Some(piece) = self.pieces.last_mut() {
                piece.len = piece.len.min(end - piece.at);
            }
        }
    }

    fn push(&mut self, content: &str, source: usize) {
        let at = self.code.len();
        self.code.push_str(content);
        match self.pieces.last_mut() {
            Some(last) if last.at + last.len + 1 == at && last.source + last.len + 1 == source => last.len += 1 + content.len(),
            _ => self.pieces.push(Piece { at, source, len: content.len() }),
        }
    }

    pub fn placed(&self, tints: &[Tinted]) -> Vec<Tinted> {
        let mut out = Vec::with_capacity(tints.len());
        let mut first = 0;
        for Tinted { range, tint } in tints {
            while self.pieces.get(first).is_some_and(|p| p.at + p.len <= range.start) {
                first += 1;
            }
            for piece in self.pieces[first..].iter().take_while(|p| p.at < range.end) {
                let (from, to) = (range.start.max(piece.at), range.end.min(piece.at + piece.len));
                if from < to {
                    out.push(Tinted { range: piece.source + from - piece.at..piece.source + to - piece.at, tint: *tint });
                }
            }
        }
        out
    }
}

fn drawn_code(code: &str) -> &str {
    code.strip_suffix('\n').unwrap_or(code)
}

pub fn code_of(kind: &BlockKind) -> Option<&str> {
    match kind {
        BlockKind::CodeFence { code, .. } | BlockKind::IndentedCode { code } => Some(drawn_code(code)),
        _ => None,
    }
}

pub fn code_at(blocks: &[Block], at: usize) -> Option<String> {
    let mut found = None;
    for block in blocks.iter().filter(|b| b.range.start <= at && at <= b.range.end) {
        block.walk(&mut |b| {
            if found.is_none() && b.range.start == at {
                found = code_of(&b.kind).map(str::to_owned);
            }
        });
    }
    found
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub range: Range<usize>,
    pub len: usize,
}

pub fn change_between(old: &str, new: &str) -> Change {
    let shared = old.len().min(new.len());
    let mut start = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = old.bytes().rev().zip(new.bytes().rev()).take(shared - start).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
        end -= 1;
    }
    Change { range: start..old.len() - end, len: new.len() - end - start }
}

pub fn carried(tints: &[Tinted], change: &Change) -> Vec<Tinted> {
    let Change { range, len } = change;
    let after = |at: usize| at - range.end + range.start + *len;
    tints
        .iter()
        .filter_map(|t| {
            let start = match t.range.start {
                at if at >= range.end => after(at),
                at if at <= range.start => at,
                _ => range.start + *len,
            };
            let end = match t.range.end {
                at if at <= range.start => at,
                at if at >= range.end => after(at),
                _ => range.start,
            };
            (start < end).then_some(Tinted { range: start..end, tint: t.tint })
        })
        .collect()
}

fn point_at(text: &str, at: usize) -> tree_sitter::Point {
    let before = &text.as_bytes()[..at];
    let row = before.iter().filter(|b| **b == b'\n').count();
    let column = before.iter().rev().take_while(|b| **b != b'\n').count();
    tree_sitter::Point::new(row, column)
}

fn whole_change(old: &str, new: &str) -> Change {
    Change { range: 0..old.len(), len: new.len() }
}

fn tree_change(old: &str, new: &str, change: &Change) -> tree_sitter::InputEdit {
    let new_end = change.range.start + change.len;
    tree_sitter::InputEdit {
        start_byte: change.range.start,
        old_end_byte: change.range.end,
        new_end_byte: new_end,
        start_position: point_at(old, change.range.start),
        old_end_position: point_at(old, change.range.end),
        new_end_position: point_at(new, new_end),
    }
}

struct Slot {
    tints: Rc<[Tinted]>,
    parse: Option<Task<()>>,
    used: u64,
}

impl Slot {
    fn weight(&self, code: &str) -> usize {
        code.len() + self.tints.len() * size_of::<Tinted>()
    }
}

#[derive(Clone)]
struct Seen {
    used: u64,
    grammar: &'static str,
    code: Rc<str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockCode {
    pub at: usize,
    pub tints: Rc<[Tinted]>,
    pub in_parts: bool,
    pub copy: CopyState,
}

fn bytes_of_lines(code: &str, lines: &Range<usize>) -> Range<usize> {
    let mut starts = std::iter::once(0).chain(code.match_indices('\n').map(|(at, _)| at + 1)).skip(lines.start);
    let start = starts.next().unwrap_or(code.len());
    let end = starts.nth(lines.len().saturating_sub(1)).unwrap_or(code.len());
    start..end
}

fn tints_in<'a>(tints: &'a [Tinted], bytes: &Range<usize>) -> &'a [Tinted] {
    let from = tints.partition_point(|t| t.range.end <= bytes.start);
    let to = tints.partition_point(|t| t.range.start < bytes.end);
    &tints[from..to.max(from)]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgets {
    pub first: Duration,
    pub edit: Duration,
}

impl Default for Budgets {
    fn default() -> Self {
        Self { first: FIRST_PARSE_BUDGET, edit: EDIT_PARSE_BUDGET }
    }
}

#[derive(Default)]
pub struct CodeBlocks {
    budgets: Budgets,
    kept: HashMap<&'static str, HashMap<Rc<str>, Slot>>,
    weight: usize,
    used: u64,
    recent: HashMap<usize, Seen>,
    frame_start: u64,
    last_frame_start: u64,
    spent: Duration,
    waits_for_frame: bool,
    coloured_lines: HashMap<usize, Range<usize>>,
    parsers: HashMap<&'static str, Parser>,
    loading: HashMap<&'static str, Task<()>>,
    parses: usize,
    copying: Copying,
    copied: usize,
}

struct Parser {
    highlighter: SyntaxHighlighter,
    code: Rc<str>,
}

impl Parser {
    fn take(&mut self, code: &Rc<str>, change: &Change, budget: Duration) -> Option<Vec<Tinted>> {
        let edit = tree_change(&self.code, code, change);
        self.code = Rc::clone(code);
        if self.highlighter.update(Some(edit), &Rope::from(code.as_ref()), Some(budget)) {
            return Some(tints_of(&self.highlighter, code));
        }
        let nothing: Rc<str> = Rc::default();
        let cleared = tree_change(&self.code, &nothing, &whole_change(&self.code, &nothing));
        self.highlighter.update(Some(cleared), &Rope::new(), None);
        self.code = nothing;
        None
    }
}

fn parsed(grammar: &str, code: &str) -> (SyntaxHighlighter, Vec<Tinted>) {
    load_grammars();
    let mut highlighter = SyntaxHighlighter::new(grammar);
    highlighter.update(None, &Rope::from(code), None);
    let tints = tints_of(&highlighter, code);
    (highlighter, tints)
}

impl CodeBlocks {
    pub fn parses(&self) -> usize {
        self.parses
    }

    pub fn set_budgets(&mut self, budgets: Budgets) {
        self.budgets = budgets;
    }

    pub fn is_parsing(&self) -> bool {
        self.waits_for_frame || !self.loading.is_empty() || self.kept.values().flat_map(HashMap::values).any(|slot| slot.parse.is_some())
    }

    pub fn kept(&self) -> usize {
        self.kept.values().map(HashMap::len).sum()
    }

    pub fn copying(&mut self) -> &mut Copying {
        &mut self.copying
    }

    pub fn copy(&mut self, at: usize, code: &str, cx: &mut Context<Self>) -> bool {
        self.copied = at;
        self.copying.copy(code, Self::copying, cx)
    }

    pub fn copy_state(&self, at: usize) -> CopyState {
        if self.copied == at { self.copying.state() } else { CopyState::Idle }
    }

    pub fn leave_note(&mut self) {
        self.copying.reset();
        for (_, seen) in std::mem::take(&mut self.recent) {
            self.drop_unfinished(&seen);
        }
        self.coloured_lines.clear();
    }

    pub fn begin_frame(&mut self) {
        self.last_frame_start = self.frame_start;
        self.frame_start = self.used;
        self.spent = Duration::ZERO;
        self.waits_for_frame = false;
        let oldest = self.last_frame_start;
        self.recent.retain(|_, seen| seen.used > oldest);
    }

    fn wait_for_frame(&mut self, cx: &mut Context<Self>) {
        if !self.waits_for_frame {
            self.waits_for_frame = true;
            let id = cx.entity_id();
            cx.defer(move |cx| cx.notify(id));
        }
    }

    fn lines_to_colour(&self, at: usize) -> Range<usize> {
        self.coloured_lines.get(&at).cloned().unwrap_or(0..LINES_AROUND_VIEW * 2)
    }

    pub fn see_lines(&mut self, at: usize, seen: Range<usize>, cx: &mut Context<Self>) {
        let coloured = self.lines_to_colour(at);
        let near = LINES_AROUND_VIEW / 2;
        let above = coloured.start == 0 || seen.start >= coloured.start + near;
        if !above || seen.end + near > coloured.end {
            self.coloured_lines.insert(at, seen.start.saturating_sub(LINES_AROUND_VIEW)..seen.end + LINES_AROUND_VIEW);
            cx.notify();
        }
    }

    fn drawn_part(&self, at: usize, code: &str, tints: Rc<[Tinted]>) -> (Rc<[Tinted]>, bool) {
        if tints.len() <= DRAWN_WHOLE_MAX {
            return (tints, false);
        }
        let part = tints_in(&tints, &bytes_of_lines(code, &self.lines_to_colour(at)));
        (part[..part.len().min(DRAWN_PART_MAX)].into(), true)
    }

    pub fn blocks_in(&mut self, block: &Block, source: Option<&str>, cx: &mut Context<Self>) -> Vec<BlockCode> {
        let mut found = Vec::new();
        block.walk(&mut |b| {
            let at = b.range.start;
            let (tints, in_parts) = match (&b.kind, source) {
                (BlockKind::CodeFence { info, .. }, Some(text)) => {
                    let code = CodeText::of(text, b);
                    let tints = self.tints(at, info, &code.code, cx);
                    let (tints, in_parts) = self.drawn_part(at, &code.code, tints);
                    (code.placed(&tints).into(), in_parts)
                }
                (BlockKind::CodeFence { info, code }, None) => {
                    let tints = self.tints(at, info, drawn_code(code), cx);
                    self.drawn_part(at, drawn_code(code), tints)
                }
                (BlockKind::IndentedCode { .. }, _) => (Rc::default(), false),
                _ => return,
            };
            found.push(BlockCode { at, tints, in_parts, copy: self.copy_state(at) });
        });
        found
    }

    pub fn tints(&mut self, at: usize, info: &str, code: &str, cx: &mut Context<Self>) -> Rc<[Tinted]> {
        let Some(grammar) = grammar_for_fence(info).filter(|_| !code.trim().is_empty()) else { return Rc::default() };
        self.used += 1;
        let used = self.used;
        let hit = self.kept.get_mut(grammar).and_then(|codes| {
            let key = codes.get_key_value(code).map(|(key, _)| Rc::clone(key))?;
            let slot = codes.get_mut(code)?;
            slot.used = used;
            Some((key, Rc::clone(&slot.tints)))
        });
        let before = self.recent.get(&at).filter(|seen| seen.grammar == grammar && *seen.code != *code).cloned();
        if let Some((code, tints)) = hit {
            self.recent.insert(at, Seen { used, grammar, code });
            if let Some(seen) = before {
                self.drop_unfinished(&seen);
            }
            return tints;
        }
        let code: Rc<str> = code.into();
        let shown = before.as_ref().map(|seen| self.carry(seen, &code)).unwrap_or_default();
        let edited = before.as_ref().filter(|seen| self.parsers.get(grammar).is_some_and(|parser| parser.code == seen.code));
        let inline = match edited {
            Some(_) => code.len() <= EDIT_INLINE_MAX,
            None => code.len() <= FIRST_INLINE_MAX && !COSTLY_FIRST_PARSE.contains(&grammar),
        };
        if inline && !self.parsers.contains_key(grammar) {
            self.load(grammar, cx);
            return shown.into();
        }
        if inline && edited.is_none() && !self.spent.is_zero() && self.spent >= self.budgets.first {
            self.wait_for_frame(cx);
            return shown.into();
        }
        let edited = edited.is_some();
        self.recent.insert(at, Seen { used, grammar, code: Rc::clone(&code) });
        self.parses += 1;
        let now = if inline { self.parse_now(grammar, &code, edited) } else { None };
        let tints = match now {
            Some(tints) => self.keep(grammar, &code, tints, None),
            None => {
                let parse = self.parse_later(grammar, &code, before.is_some(), cx);
                self.keep(grammar, &code, shown, Some(parse))
            }
        };
        if let Some(seen) = before {
            self.drop_unfinished(&seen);
        }
        tints
    }

    fn load(&mut self, grammar: &'static str, cx: &mut Context<Self>) {
        self.loading.entry(grammar).or_insert_with(|| {
            cx.spawn(async move |this, cx| {
                let (highlighter, _) = cx.background_executor().spawn(async move { parsed(grammar, "") }).await;
                let _ = this.update(cx, |this, cx| {
                    this.loading.remove(grammar);
                    this.parsers.entry(grammar).or_insert(Parser { highlighter, code: Rc::default() });
                    cx.notify();
                });
            })
        });
    }

    fn parse_now(&mut self, grammar: &str, code: &Rc<str>, edited: bool) -> Option<Vec<Tinted>> {
        let budgets = self.budgets;
        let left = budgets.first.saturating_sub(self.spent);
        let started = Instant::now();
        let parser = self.parsers.get_mut(grammar)?;
        let (change, budget) = if edited { (change_between(&parser.code, code), budgets.edit) } else { (whole_change(&parser.code, code), left) };
        let tints = parser.take(code, &change, budget);
        self.spent += started.elapsed();
        tints
    }

    fn parse_later(&self, grammar: &'static str, code: &Rc<str>, pause: bool, cx: &mut Context<Self>) -> Task<()> {
        let text = code.to_string();
        let code = Rc::clone(code);
        cx.spawn(async move |this, cx| {
            if pause {
                cx.background_executor().timer(PARSE_PAUSE).await;
            }
            let (highlighter, tints) = cx.background_executor().spawn(async move { parsed(grammar, &text) }).await;
            let _ = this.update(cx, |this, cx| {
                if code.len() <= EDIT_INLINE_MAX {
                    this.parsers.insert(grammar, Parser { highlighter, code: Rc::clone(&code) });
                }
                this.keep(grammar, &code, tints, None);
                cx.notify();
            });
        })
    }

    fn carry(&self, seen: &Seen, code: &str) -> Vec<Tinted> {
        let slot = self.kept.get(seen.grammar).and_then(|codes| codes.get(&seen.code));
        slot.map(|slot| carried(&slot.tints, &change_between(&seen.code, code))).unwrap_or_default()
    }

    fn keep(&mut self, grammar: &'static str, code: &Rc<str>, tints: Vec<Tinted>, parse: Option<Task<()>>) -> Rc<[Tinted]> {
        let used = self.forget(grammar, code).unwrap_or(self.used);
        let tints: Rc<[Tinted]> = tints.into();
        let slot = Slot { tints: Rc::clone(&tints), parse, used };
        self.weight += slot.weight(code);
        self.kept.entry(grammar).or_default().insert(Rc::clone(code), slot);
        self.trim();
        tints
    }

    fn forget(&mut self, grammar: &str, code: &str) -> Option<u64> {
        let slot = self.kept.get_mut(grammar)?.remove(code)?;
        self.weight -= slot.weight(code);
        Some(slot.used)
    }

    fn drop_unfinished(&mut self, seen: &Seen) {
        let unfinished = self.kept.get(seen.grammar).and_then(|codes| codes.get(&seen.code)).is_some_and(|slot| slot.parse.is_some());
        if unfinished {
            self.forget(seen.grammar, &seen.code);
        }
    }

    fn trim(&mut self) {
        while self.weight > KEPT_COLOURS {
            let oldest = self
                .kept
                .iter()
                .flat_map(|(grammar, codes)| codes.iter().map(move |(code, slot)| (*grammar, code, slot.used)))
                .filter(|(_, _, used)| *used <= self.last_frame_start)
                .min_by_key(|(_, _, used)| *used)
                .map(|(grammar, code, _)| (grammar, Rc::clone(code)));
            let Some((grammar, code)) = oldest else { return };
            self.forget(grammar, &code);
        }
    }
}

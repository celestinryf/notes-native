use std::cell::RefCell;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Entity, FontStyle, FontWeight, HighlightStyle, ImageSource, InteractiveText, ListAlignment, ListState, MouseButton, MouseDownEvent, ObjectFit, Pixels,
    RenderImage, Role, SharedString, StrikethroughStyle, StyledText, TextLayout, UnderlineStyle, Window, canvas, div, fill, img, list, point, px, relative, size, svg,
};
use notes_core::attachments::attachment_name;
use notes_core::details::drawn_parts;
use notes_core::links::{wiki_link_label, wiki_link_name};
use notes_core::live_marks::{Shown, shows_whole_source};
use notes_core::markdown::{Align, Block, BlockKind, Inline, InlineKind, TagStyle, parse_with_tags};
use notes_core::math_engine::MathNode;

use crate::band::Os;
use crate::code_blocks::{BlockCode, CodeBlocks, CopyCodeFn, code_at, code_of};
use crate::copy_button::{CopyFace, CopyLook, CopyState, copy_button, copy_fills, copy_said};
use crate::editor::{BODY_LINE_HEIGHT, EDITOR_FONT, caret_color, selection_color, source_features};
use crate::folds::{Fold, Folds};
use crate::highlight::{Syntax, Tint, Tinted};
use crate::math_view::{DISPLAY_SPACE, EMPTY_DISPLAY, EMPTY_INLINE, EMPTY_SIZE, ERROR_UNDERLINE, Formula, Formulas, MathColors, MathElement, Placement, source_of};
use crate::note_list::key_text;
use crate::pictures::{Pictures, Slot};
use crate::tag_look::{Shape, Shaped, TagPaint, has_shapes, line_through, line_under, pieces, shaped_box};
use crate::theme::{
    BULLET_DOT, CARET_W, CHECK_BOX, CONTROL_SM_H, Color, FONT_DISPLAY, FONT_MONO, FONT_SANS, GLYPH, HAIRLINE, ICON, ICON_SM, LIST_OVERDRAW, Mode, R_MD, R_SM, R_XS, S1, S2, S3, S4,
    S5, T_XS, Theme, UNDERLINE_STRONG,
};

pub const PARAGRAPH_AFTER: f32 = 0.75;
pub const HEADING_BEFORE: f32 = 1.5;
pub const HEADING_AFTER: f32 = 0.5;
pub const HEADING_LINE_HEIGHT: f32 = 1.25;
pub const HEADING_SIZES: [f32; 3] = [1.875, 1.375, 1.125];
pub const STRONG_WEIGHT: f32 = 650.0;
pub const LIST_INDENT: f32 = 1.4;
pub const TASK_LIST_INDENT: f32 = 0.1;
pub const ITEM_GAP: f32 = 0.3;
pub const TASK_GAP: Pixels = S3;
pub const TASK_BOX: Pixels = CHECK_BOX;
pub const TASK_BOX_DROP: f32 = 0.32;
pub const TASK_CHECK: Pixels = GLYPH;
pub const TASK_STRIKE_SHARE: f32 = 0.6;
pub const BULLET: Pixels = BULLET_DOT;
pub const BULLET_GAP: Pixels = S2;
pub const NUMBER_GAP: Pixels = S1;
pub const CODE_SIZE: f32 = 0.875;
pub const CODE_LINE_HEIGHT: f32 = 1.55;
pub const CODE_AFTER: f32 = 1.0;
pub const COPY_BLOCK: CopyFace = CopyFace { icon: Some("icons/copy.svg"), label: "Copy" };
pub const COPY_BLOCK_TITLE: &str = "Copy code block (Ctrl+Shift+C)";
pub const CODE_COPIED: &str = "Code copied";
pub const RULE_SPACE: f32 = 2.0;
pub const TABLE_SIZE: f32 = 0.9375;
pub const TABLE_AFTER: f32 = 1.0;
pub const CELL_PAD_X: Pixels = S3;
pub const CELL_PAD_Y: Pixels = S2;
pub const CELL_MIN: f32 = 3.0;
pub const MATH_SPACE: f32 = 0.75;
pub const LINK_UNDERLINE: Pixels = HAIRLINE;
pub const UNRESOLVED_UNDERLINE: Pixels = UNDERLINE_STRONG;
pub const PICTURE_MARGIN: f32 = 0.4;
pub const OPEN_DETAILS: &str = "Show the details";
pub const CLOSE_DETAILS: &str = "Hide the details";

fn em(share: f32) -> Pixels {
    EDITOR_FONT * share
}

pub fn heading_size(level: u8) -> Pixels {
    match level {
        1..=3 => em(HEADING_SIZES[usize::from(level - 1)]),
        _ => EDITOR_FONT,
    }
}

pub fn task_box_fill(t: &Theme) -> Color {
    caret_color(t)
}

pub fn task_check_color(t: &Theme) -> Color {
    match t.mode {
        Mode::Light => t.paper,
        Mode::Dark => t.accent_fg,
    }
}

pub fn done_task_strike(t: &Theme) -> Color {
    Color { a: t.fg_3.a * TASK_STRIKE_SHARE, ..t.fg_3 }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawn {
    pub text: String,
    pub runs: Vec<(Range<usize>, HighlightStyle)>,
    pub mono: Vec<Range<usize>>,
    pub links: Vec<(Range<usize>, LinkTarget)>,
}

impl Drawn {
    fn push(&mut self, s: &str, style: HighlightStyle, mono: bool) {
        if s.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(s);
        let range = start..self.text.len();
        if mono {
            match self.mono.last_mut() {
                Some(last) if last.end == start => last.end = range.end,
                _ => self.mono.push(range.clone()),
            }
        }
        self.runs.push((range, style));
    }
}

fn over(base: HighlightStyle, top: HighlightStyle) -> HighlightStyle {
    HighlightStyle {
        color: top.color.or(base.color),
        font_weight: top.font_weight.or(base.font_weight),
        font_style: top.font_style.or(base.font_style),
        background_color: top.background_color.or(base.background_color),
        underline: top.underline.or(base.underline),
        strikethrough: top.strikethrough.or(base.strikethrough),
        fade_out: top.fade_out.or(base.fade_out),
    }
}

pub struct Look<'a> {
    pub theme: &'static Theme,
    pub note: &'a str,
    pub unresolved: &'a HashSet<String>,
    pub live: Option<&'a LiveLook>,
    pub pictures: Option<&'a Pictures>,
    pub on_task: Option<&'a TaskFn>,
    pub follow: Option<&'a FollowFn>,
    pub math: Option<&'a Rc<Formulas>>,
    pub code: Option<&'a CodeLook>,
}

pub struct CodeLook {
    pub blocks: Vec<BlockCode>,
    pub copy: CopyCodeFn,
    pub held: Entity<CodeBlocks>,
}

impl CodeLook {
    fn at(&self, at: usize) -> Option<&BlockCode> {
        self.blocks.iter().find(|b| b.at == at)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    Href(String),
    Wiki(String),
}

pub type FollowFn = Rc<dyn Fn(LinkTarget, &mut Window, &mut App)>;
pub type FoldFn = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub type TaskFn = Rc<dyn Fn(usize, &mut Window, &mut App)>;

pub fn link_target(inline: &Inline) -> Option<LinkTarget> {
    match &inline.kind {
        InlineKind::Link { href, .. } => Some(LinkTarget::Href(href.clone())),
        InlineKind::WikiLink { raw, embed: false } => Some(LinkTarget::Wiki(raw.clone())),
        _ => None,
    }
}

pub fn link_at(blocks: &[Block], at: usize) -> Option<LinkTarget> {
    fn in_inlines(list: &[Inline], at: usize) -> Option<LinkTarget> {
        for inline in list {
            if inline.range.start <= at && at <= inline.range.end {
                if let Some(target) = link_target(inline) {
                    return Some(target);
                }
                if let Some(found) = in_inlines(&inline.children, at) {
                    return Some(found);
                }
            }
        }
        None
    }
    fn in_blocks(list: &[Block], at: usize) -> Option<LinkTarget> {
        for block in list.iter().filter(|b| b.range.start <= at && at <= b.range.end) {
            if let Some(found) = in_inlines(&block.inlines, at).or_else(|| in_blocks(&block.children, at)) {
                return Some(found);
            }
        }
        None
    }
    in_blocks(blocks, at)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceMap {
    pub starts: Vec<(usize, usize)>,
    pub range: Range<usize>,
    pub visible_end: usize,
    pub display_len: usize,
}

impl SourceMap {
    pub fn to_source(&self, display: usize) -> usize {
        match self.starts.binary_search_by_key(&display, |&(d, _)| d) {
            Ok(i) => self.starts[i].1,
            Err(i) => self.starts.get(i).map_or(self.visible_end, |&(_, s)| s),
        }
    }

    pub fn to_display(&self, source: usize) -> usize {
        let first = self.starts.partition_point(|&(_, s)| s < source);
        let same = self.starts[first..].iter().take_while(|&&(_, s)| s == source).count();
        self.starts.get(first + same.saturating_sub(1)).map_or(self.display_len, |&(d, _)| d)
    }

    pub fn claims(&self, source: usize) -> bool {
        self.range.start <= source && source <= self.range.end
    }

    pub fn is_visible(&self, source: usize) -> bool {
        source == self.visible_end || self.starts.binary_search_by_key(&source, |&(_, s)| s).is_ok()
    }
}

#[derive(Clone)]
pub struct Hit {
    pub source: Range<usize>,
    pub map: Rc<SourceMap>,
    pub layout: TextLayout,
}

pub type FormulaFn = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub type FormulaBoxes = Rc<RefCell<Vec<(usize, Bounds<Pixels>)>>>;

pub struct LiveLook {
    pub shown: Shown,
    pub selection: Range<usize>,
    pub caret: Option<usize>,
    pub hits: Rc<RefCell<Vec<Hit>>>,
    pub on_formula: Option<FormulaFn>,
    pub boxes: FormulaBoxes,
    pub editing: Option<usize>,
    hidden: RefCell<Vec<Range<usize>>>,
    covered: RefCell<Vec<usize>>,
}

impl LiveLook {
    pub fn new(shown: Shown, selection: Range<usize>, caret: Option<usize>, hits: Rc<RefCell<Vec<Hit>>>) -> Self {
        Self {
            shown,
            selection,
            caret,
            hits,
            on_formula: None,
            boxes: Rc::new(RefCell::new(Vec::new())),
            editing: None,
            hidden: RefCell::new(Vec::new()),
            covered: RefCell::new(Vec::new()),
        }
    }

    pub fn with_formulas(mut self, on_formula: FormulaFn, boxes: FormulaBoxes, editing: Option<usize>) -> Self {
        self.on_formula = Some(on_formula);
        self.boxes = boxes;
        self.editing = editing;
        self
    }

    pub fn cover(&self, text: &str, block: &Block) {
        if self.covered.borrow().contains(&block.range.start) {
            return;
        }
        self.covered.borrow_mut().push(block.range.start);
        let found = hidden_marks(text, std::slice::from_ref(block), &self.shown);
        let mut hidden = self.hidden.borrow_mut();
        let at = hidden.partition_point(|r| r.start < block.range.start);
        hidden.splice(at..at, found);
    }

    fn is_hidden(&self, at: usize) -> bool {
        let hidden = self.hidden.borrow();
        let i = hidden.partition_point(|r| r.start <= at);
        i > 0 && at < hidden[i - 1].end
    }

    fn starts_shown_mark(&self, at: usize) -> bool {
        self.shown.marks.iter().any(|m| m.start == at && !m.is_empty())
    }

    fn in_shown_mark(&self, at: usize) -> bool {
        self.shown.marks.iter().any(|m| m.start <= at && at < m.end)
    }

    pub fn shows_source(&self, range: &Range<usize>) -> bool {
        self.shown.shows_source(range)
    }

    pub fn shows_mark(&self, mark: &Range<usize>) -> bool {
        self.shown.shows_mark(mark)
    }
}

pub fn hidden_marks(text: &str, blocks: &[Block], shown: &Shown) -> Vec<Range<usize>> {
    fn inlines(list: &[Inline], out: &mut Vec<(Range<usize>, Range<usize>)>) {
        for i in list {
            out.extend(i.marks.iter().map(|m| (m.clone(), m.clone())));
            if let InlineKind::WikiLink { raw, .. } = &i.kind
                && let Some(bar) = raw.find('|')
                && let (Some(open), Some(close)) = (i.marks.first(), i.marks.last())
            {
                out.push((close.clone(), open.end..open.end + bar + 1));
            }
            inlines(&i.children, out);
        }
    }
    fn blocks_of(text: &str, list: &[Block], out: &mut Vec<(Range<usize>, Range<usize>)>) {
        for b in list {
            match (&b.kind, b.marks.as_slice()) {
                (BlockKind::CodeFence { .. }, [open, rest @ ..]) => {
                    let after = if text.as_bytes().get(open.end) == Some(&b'\n') { open.end + 1 } else { open.end };
                    out.push((open.clone(), open.start..after));
                    for close in rest {
                        let before = if close.start > after && text.as_bytes().get(close.start - 1) == Some(&b'\n') { close.start - 1 } else { close.start };
                        out.push((close.clone(), before..close.end));
                    }
                }
                (BlockKind::Rule, _) => {}
                _ => out.extend(b.marks.iter().map(|m| (m.clone(), m.clone()))),
            }
            inlines(&b.inlines, out);
            blocks_of(text, &b.children, out);
        }
    }
    let mut all = Vec::new();
    blocks_of(text, blocks, &mut all);
    let mut hidden: Vec<Range<usize>> = all
        .into_iter()
        .filter(|(mark, cut)| !cut.is_empty() && !shown.shows_mark(mark) && !shown.source.iter().any(|w| w.start <= cut.start && cut.end <= w.end))
        .map(|(_, cut)| cut)
        .collect();
    hidden.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(hidden.len());
    for r in hidden {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

const STRONG: u16 = 1;
const EM: u16 = 2;
const STRIKE: u16 = 4;
const CODE: u16 = 8;
const LINK: u16 = 16;
const WIKI: u16 = 32;
const UNRESOLVED: u16 = 64;
const QUIET: u16 = 128;
const MONO: u16 = 256;
const MARK: u16 = 512;
const SELECTED: u16 = 1024;
const FAILED: u16 = 2048;
const UNDERLINED: u16 = 4096;

struct Span {
    range: Range<usize>,
    flags: u16,
    paint: TagPaint,
}

#[derive(Default)]
struct Spans {
    all: Vec<Span>,
    breaks: Vec<Range<usize>>,
    turns: Vec<Range<usize>>,
}

fn tag_flags(style: &TagStyle) -> u16 {
    match style {
        TagStyle::Underline => UNDERLINED,
        TagStyle::Strong => STRONG,
        TagStyle::Emphasis => EM,
        TagStyle::Strike => STRIKE,
        _ => 0,
    }
}

fn spans_of(inlines: &[Inline], look: &Look, paint: TagPaint, out: &mut Spans) {
    for i in inlines {
        let flag = match &i.kind {
            InlineKind::Strong => STRONG,
            InlineKind::Emphasis => EM,
            InlineKind::Strike => STRIKE,
            InlineKind::Code { .. } => CODE | MONO,
            InlineKind::Link { .. } => LINK,
            InlineKind::WikiLink { raw, embed: false } => WIKI | if look.is_unresolved(raw) { UNRESOLVED } else { 0 },
            InlineKind::WikiLink { embed: true, .. } | InlineKind::Image { .. } => QUIET,
            InlineKind::Math { latex, display } => MONO | if look.has_failed(latex, *display) { FAILED } else { 0 },
            InlineKind::Html { .. } => MONO,
            InlineKind::HardBreak => {
                out.breaks.push(i.range.clone());
                0
            }
            InlineKind::TagBreak => {
                out.turns.push(i.range.clone());
                0
            }
            InlineKind::Tag { style } => tag_flags(style),
            _ => 0,
        };
        let own = match &i.kind {
            InlineKind::Link { .. } | InlineKind::WikiLink { .. } => paint.inside_link(),
            InlineKind::Tag { style } => paint.inside(style, look.theme),
            _ => paint,
        };
        if flag != 0 || own != paint {
            out.all.push(Span { range: i.range.clone(), flags: flag, paint: own });
        }
        spans_of(&i.children, look, own, out);
    }
}

fn live_style(flags: u16, paint: TagPaint, look: &Look, base: HighlightStyle) -> HighlightStyle {
    let t = look.theme;
    let mut style = base;
    let on = |bit: u16| flags & bit != 0;
    if let Some(ground) = paint.ground {
        style.background_color = Some(ground.into());
    }
    if on(UNDERLINED) {
        style.underline = Some(line_under());
    }
    if on(STRONG) {
        style = over(style, HighlightStyle { font_weight: Some(FontWeight(STRONG_WEIGHT)), ..HighlightStyle::default() });
    }
    if on(EM) {
        style = over(style, HighlightStyle { font_style: Some(FontStyle::Italic), ..HighlightStyle::default() });
    }
    if on(STRIKE) {
        style = over(style, HighlightStyle { strikethrough: Some(line_through()), ..HighlightStyle::default() });
    }
    if on(CODE) {
        style = over(style, HighlightStyle { background_color: Some(t.well.into()), ..HighlightStyle::default() });
    }
    if on(LINK) || (on(WIKI) && !on(UNRESOLVED)) {
        style = over(style, look.underlined(t.accent_text, LINK_UNDERLINE));
    }
    if on(UNRESOLVED) {
        style = over(style, look.underlined(t.fg_2, UNRESOLVED_UNDERLINE));
    }
    if on(QUIET) {
        style = over(style, look.colored(t.fg_2));
    }
    if on(SELECTED) {
        style.background_color = Some(selection_color(t).into());
    }
    style = paint.inked(style, t);
    if on(MARK) {
        style.color = Some(t.fg_3.into());
        style.underline = None;
    }
    if on(FAILED) {
        style = over(style, look.failed_style());
    }
    style
}

fn apart_from_page(base: HighlightStyle) -> (HighlightStyle, TagPaint) {
    (HighlightStyle { background_color: None, ..base }, TagPaint::on(base.background_color))
}

fn add_lines(turns: &[&Range<usize>], d: &mut Drawn, map: &mut SourceMap) {
    for tag in turns {
        map.starts.push((d.text.len(), map.visible_end.max(tag.start)));
        d.text.push('\n');
    }
}

pub fn live_drawn(range: &Range<usize>, inlines: &[Inline], look: &Look, live: &LiveLook, base: HighlightStyle, code: bool) -> (Drawn, SourceMap) {
    let (base, page) = apart_from_page(base);
    let mut spans = Spans::default();
    if !code {
        spans_of(inlines, look, page, &mut spans);
    }
    let tints = if code { look.tints_at(range.start) } else { &[] };
    let syntax = Syntax::of(look.theme);
    let mut next = 0;
    let mut d = Drawn::default();
    let mut map = SourceMap { range: range.clone(), visible_end: range.start, ..SourceMap::default() };
    let mut run: Option<(usize, (u16, TagPaint, Tint))> = None;
    let flush = |d: &mut Drawn, run: Option<(usize, (u16, TagPaint, Tint))>, end: usize| {
        if let Some((start, (flags, paint, tint))) = run.filter(|(start, _)| *start < end) {
            let range = start..end;
            if flags & MONO != 0 || code {
                match d.mono.last_mut() {
                    Some(last) if last.end == start => last.end = end,
                    _ => d.mono.push(range.clone()),
                }
            }
            d.runs.push((range, live_style(flags, paint, look, over(base, syntax.tint(tint)))));
        }
    };
    let mut turns = spans.turns.iter().filter(|tag| range.start < tag.end && tag.end <= range.end).peekable();
    let source = look.note.get(range.clone()).unwrap_or("");
    for (offset, c) in source.char_indices() {
        let at = range.start + offset;
        if live.is_hidden(at) {
            continue;
        }
        let (mut flags, mut paint) = spans.all.iter().filter(|s| s.range.contains(&at)).fold((0, page), |(flags, _), span| (flags | span.flags, span.paint));
        if live.in_shown_mark(at) {
            flags |= MARK;
            paint = TagPaint::default();
        }
        if live.selection.start <= at && at < live.selection.end {
            flags |= SELECTED;
        }
        let mut ended: Vec<&Range<usize>> = std::iter::from_fn(|| turns.next_if(|tag| tag.end <= at)).collect();
        let joined = if c == '\n' { ended.pop() } else { None };
        add_lines(&ended, &mut d, &mut map);
        let keep_line = code || joined.is_some() || spans.breaks.iter().any(|b| b.contains(&at)) || live.starts_shown_mark(at + 1);
        let shown_char = if c == '\n' && !keep_line { ' ' } else { c };
        while tints.get(next).is_some_and(|t| t.range.end <= at) {
            next += 1;
        }
        let tint = tints.get(next).filter(|t| t.range.start <= at).map(|t| t.tint).unwrap_or_default();
        if run.map(|(_, kind)| kind) != Some((flags, paint, tint)) {
            let here = d.text.len();
            flush(&mut d, run, here);
            run = Some((here, (flags, paint, tint)));
        }
        map.starts.push((d.text.len(), joined.map_or(at, |tag| map.visible_end.max(tag.start))));
        d.text.push(shown_char);
        map.visible_end = at + c.len_utf8();
    }
    let mut ended: Vec<&Range<usize>> = turns.collect();
    ended.pop();
    add_lines(&ended, &mut d, &mut map);
    let end = d.text.len();
    flush(&mut d, run, end);
    map.display_len = end;
    (d, map)
}

fn live_element(range: &Range<usize>, inlines: &[Inline], look: &Look, live: &LiveLook, base: HighlightStyle, code: bool) -> AnyElement {
    live_box(range, inlines, look, live, base, code).w_full().into_any_element()
}

fn live_box(range: &Range<usize>, inlines: &[Inline], look: &Look, live: &LiveLook, base: HighlightStyle, code: bool) -> gpui_kit::Div {
    live_piece(range, inlines, look, live, base, code, true)
}

fn live_word(range: &Range<usize>, inlines: &[Inline], look: &Look, live: &LiveLook, base: HighlightStyle, last: bool) -> gpui_kit::Div {
    live_piece(range, inlines, look, live, base, false, last)
}

fn live_piece(range: &Range<usize>, inlines: &[Inline], look: &Look, live: &LiveLook, base: HighlightStyle, code: bool, claim_end: bool) -> gpui_kit::Div {
    let (d, map) = live_drawn(range, inlines, look, live, base, code);
    let caret_color: gpui_kit::Hsla = caret_color(look.theme).into();
    let caret = live.caret.filter(|c| map.claims(*c) && (claim_end || *c < range.end)).map(|c| map.to_display(c));
    let map = Rc::new(map);
    let mono: Vec<(Range<usize>, SharedString)> = d.mono.into_iter().map(|r| (r, SharedString::from(FONT_MONO))).collect();
    let text = if d.text.is_empty() { " ".to_owned() } else { d.text };
    let styled = StyledText::new(text).with_highlights(d.runs).with_font_family_overrides(mono);
    let layout = styled.layout().clone();
    let drawn = layout.clone();
    let hits = live.hits.clone();
    let source = range.clone();
    div().relative().child(styled).child(
        canvas(
            move |_, _, _| hits.borrow_mut().push(Hit { source, map, layout }),
            move |_, _, window, _| {
                if let Some(at) = caret
                    && let Some(p) = drawn.position_for_index(at)
                {
                    window.paint_quad(fill(gpui_kit::Bounds { origin: point(p.x, p.y), size: size(CARET_W, drawn.line_height()) }, caret_color));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}

impl<'a> Look<'a> {
    pub fn with_math(self, math: Option<&'a Rc<Formulas>>) -> Self {
        Self { math, ..self }
    }

    pub fn with_code(self, code: Option<&'a CodeLook>) -> Self {
        Self { code, ..self }
    }

    fn tints_at(&self, at: usize) -> &'a [Tinted] {
        self.code.and_then(|code| code.at(at)).map_or(&[], |block| &block.tints)
    }

    fn formula(&self, tex: &str, display: bool) -> Option<Formula> {
        self.math.and_then(|m| m.formula(tex, display))
    }

    fn has_failed(&self, tex: &str, display: bool) -> bool {
        matches!(self.formula(tex, display), Some(Formula::Failed(_)))
    }

    fn failed_style(&self) -> HighlightStyle {
        let danger: gpui_kit::Hsla = self.theme.danger.into();
        HighlightStyle { color: Some(danger), underline: Some(UnderlineStyle { thickness: ERROR_UNDERLINE, color: Some(danger), wavy: true }), ..HighlightStyle::default() }
    }

    fn colored(&self, color: Color) -> HighlightStyle {
        HighlightStyle { color: Some(color.into()), ..HighlightStyle::default() }
    }

    fn underlined(&self, color: Color, thickness: Pixels) -> HighlightStyle {
        HighlightStyle { color: Some(color.into()), underline: Some(UnderlineStyle { color: Some(color.into()), thickness, wavy: false }), ..HighlightStyle::default() }
    }

    fn source(&self, range: &Range<usize>) -> &str {
        self.note.get(range.clone()).unwrap_or("")
    }

    pub fn is_unresolved(&self, raw: &str) -> bool {
        self.unresolved.contains(&wiki_link_name(raw))
    }
}

pub fn drawn(inlines: &[Inline], look: &Look, base: HighlightStyle) -> Drawn {
    drawn_with_shapes(inlines, look, base).0
}

fn drawn_with_shapes(inlines: &[Inline], look: &Look, base: HighlightStyle) -> (Drawn, Vec<Shaped>) {
    let (base, page) = apart_from_page(base);
    let mut pen = Pen { look, out: Drawn::default(), shapes: Vec::new(), turned: false };
    pen.draw_all(inlines, base, page);
    if !pen.turned {
        return (pen.out, pen.shapes);
    }
    let end = pen.out.text.len().saturating_sub(1);
    let shapes = pen.shapes.into_iter().map(|(r, shape)| (r.start.min(end)..r.end.min(end), shape)).collect();
    (cut(&pen.out, 0..end), shapes)
}

struct Pen<'a> {
    look: &'a Look<'a>,
    out: Drawn,
    shapes: Vec<Shaped>,
    turned: bool,
}

impl Pen<'_> {
    fn draw_all(&mut self, inlines: &[Inline], style: HighlightStyle, paint: TagPaint) {
        for inline in inlines {
            if self.turned && inline.kind == InlineKind::SoftBreak {
                self.turned = false;
            } else {
                self.draw(inline, style, paint);
            }
        }
    }

    fn push(&mut self, s: &str, style: HighlightStyle, paint: TagPaint, mono: bool) {
        self.turned &= s.is_empty();
        self.out.push(s, paint.inked(style, self.look.theme), mono);
    }

    fn draw_tag(&mut self, inline: &Inline, tag: &TagStyle, style: HighlightStyle, paint: TagPaint) {
        let paint = paint.inside(tag, self.look.theme);
        let plain = HighlightStyle::default();
        let own = match tag {
            TagStyle::Underline => HighlightStyle { underline: Some(line_under()), ..plain },
            TagStyle::Strong => HighlightStyle { font_weight: Some(FontWeight(STRONG_WEIGHT)), ..plain },
            TagStyle::Emphasis => HighlightStyle { font_style: Some(FontStyle::Italic), ..plain },
            TagStyle::Strike => HighlightStyle { strikethrough: Some(line_through()), ..plain },
            TagStyle::Highlight | TagStyle::Colors { .. } => HighlightStyle { background_color: paint.ground.map(Into::into), ..plain },
            TagStyle::Subscript | TagStyle::Superscript | TagStyle::Small | TagStyle::Key => plain,
        };
        let start = self.out.text.len();
        self.draw_all(&inline.children, over(style, own), paint);
        self.shapes.extend(Shape::of(tag).map(|shape| (start..self.out.text.len(), shape)));
    }

    fn draw(&mut self, inline: &Inline, style: HighlightStyle, paint: TagPaint) {
        let look = self.look;
        let t = look.theme;
        match &inline.kind {
            InlineKind::Text { text } => self.push(text, style, paint, false),
            InlineKind::SoftBreak | InlineKind::HardBreak => self.push("\n", style, paint, false),
            InlineKind::TagBreak => {
                self.push("\n", style, paint, false);
                self.turned = true;
            }
            InlineKind::Tag { style: tag } => self.draw_tag(inline, tag, style, paint),
            InlineKind::Emphasis => self.draw_all(&inline.children, over(style, HighlightStyle { font_style: Some(FontStyle::Italic), ..HighlightStyle::default() }), paint),
            InlineKind::Strong => {
                self.draw_all(&inline.children, over(style, HighlightStyle { font_weight: Some(FontWeight(STRONG_WEIGHT)), ..HighlightStyle::default() }), paint);
            }
            InlineKind::Strike => self.draw_all(&inline.children, over(style, HighlightStyle { strikethrough: Some(line_through()), ..HighlightStyle::default() }), paint),
            InlineKind::Code { code } => self.push(code, over(style, HighlightStyle { background_color: Some(t.well.into()), ..HighlightStyle::default() }), paint, true),
            InlineKind::Link { href, .. } => {
                let start = self.out.text.len();
                self.draw_all(&inline.children, over(style, look.underlined(t.accent_text, LINK_UNDERLINE)), paint.inside_link());
                self.out.links.push((start..self.out.text.len(), LinkTarget::Href(href.clone())));
            }
            InlineKind::Image { alt, src, .. } => {
                let web = matches!(look.pictures.and_then(|p| p.slot(inline)), Some(Slot::Alt)) && src.to_lowercase().trim_start().starts_with("http");
                let alt_style = if web { look.underlined(t.accent_text, LINK_UNDERLINE) } else { look.colored(t.fg_2) };
                self.push(alt, over(style, alt_style), paint, false);
            }
            InlineKind::WikiLink { raw, embed: true } => {
                let missing = matches!(look.pictures.and_then(|p| p.slot(inline)), Some(Slot::Missing(_)));
                let label = if missing { look.underlined(t.fg_2, UNRESOLVED_UNDERLINE) } else { look.colored(t.fg_2) };
                self.push(&wiki_link_label(raw), over(style, label), paint, false);
            }
            InlineKind::WikiLink { raw, embed: false } => {
                let link = if look.is_unresolved(raw) { look.underlined(t.fg_2, UNRESOLVED_UNDERLINE) } else { look.underlined(t.accent_text, LINK_UNDERLINE) };
                let start = self.out.text.len();
                self.push(&wiki_link_label(raw), over(style, link), paint.inside_link(), false);
                self.out.links.push((start..self.out.text.len(), LinkTarget::Wiki(raw.clone())));
            }
            InlineKind::Math { latex, display } if look.has_failed(latex, *display) => {
                self.push(look.source(&inline.range), over(style, look.failed_style()), TagPaint::default(), true)
            }
            InlineKind::Math { .. } => self.push(look.source(&inline.range), style, paint, true),
            InlineKind::EscapedDollar => self.push("$", style, paint, false),
            InlineKind::Html { html } => self.push(html, style, paint, true),
        }
    }
}

fn text_element(d: Drawn) -> AnyElement {
    let mono: Vec<(Range<usize>, SharedString)> = d.mono.into_iter().map(|r| (r, SharedString::from(FONT_MONO))).collect();
    StyledText::new(d.text).with_highlights(d.runs).with_font_family_overrides(mono).into_any_element()
}

fn linked_text(d: Drawn, at: usize, look: &Look) -> AnyElement {
    let Some(follow) = look.follow.filter(|_| !d.links.is_empty()).cloned() else { return text_element(d) };
    let links = d.links.clone();
    let ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
    let mono: Vec<(Range<usize>, SharedString)> = d.mono.into_iter().map(|r| (r, SharedString::from(FONT_MONO))).collect();
    let styled = StyledText::new(d.text).with_highlights(d.runs).with_font_family_overrides(mono);
    InteractiveText::new(("rendered-text", at), styled)
        .on_click(ranges, move |ix, window, cx| {
            if window.modifiers().secondary(cx)
                && let Some((_, target)) = links.get(ix)
            {
                follow(target.clone(), window, cx);
            }
        })
        .into_any_element()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Top,
    Item,
    Cell,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margins {
    pub before: Pixels,
    pub after: Pixels,
}

fn collapses(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Quote | BlockKind::BulletList { .. } | BlockKind::OrderedList { .. } | BlockKind::ListItem { .. })
}

fn own_margins(block: &Block, place: Place) -> Margins {
    let zero = Pixels::ZERO;
    let (before, after) = match &block.kind {
        BlockKind::Paragraph if place != Place::Top => (zero, zero),
        BlockKind::Paragraph | BlockKind::Html { .. } | BlockKind::Quote | BlockKind::BulletList { .. } | BlockKind::OrderedList { .. } => (zero, em(PARAGRAPH_AFTER)),
        BlockKind::Heading { level } => (heading_size(*level) * HEADING_BEFORE, heading_size(*level) * HEADING_AFTER),
        BlockKind::CodeFence { .. } | BlockKind::IndentedCode { .. } => (zero, em(CODE_AFTER)),
        BlockKind::MathBlock { .. } => (em(MATH_SPACE), em(MATH_SPACE)),
        BlockKind::Rule => (em(RULE_SPACE), em(RULE_SPACE)),
        BlockKind::Table => (zero, em(TABLE_AFTER)),
        _ => (zero, zero),
    };
    Margins { before, after }
}

fn child_place(kind: &BlockKind, place: Place) -> Place {
    match kind {
        BlockKind::ListItem { .. } => Place::Item,
        BlockKind::TableCell { .. } => Place::Cell,
        _ => place,
    }
}

fn margins(block: &Block, place: Place) -> Margins {
    let own = own_margins(block, place);
    if !collapses(&block.kind) || block.children.is_empty() {
        return own;
    }
    let inner = child_place(&block.kind, place);
    let first = block.children.first().map_or(Pixels::ZERO, |c| margins(c, inner).before);
    let last = block.children.last().map_or(Pixels::ZERO, |c| margins(c, inner).after);
    Margins { before: own.before.max(first), after: own.after.max(last) }
}

pub fn top_margins(block: &Block) -> Margins {
    margins(block, Place::Top)
}

pub fn row_gaps(blocks: &[Block]) -> Vec<Pixels> {
    let mut gaps = Vec::with_capacity(blocks.len());
    let mut after = None;
    for block in blocks {
        let m = top_margins(block);
        gaps.push(after.map_or(Pixels::ZERO, |a: Pixels| a.max(m.before)));
        after = Some(m.after);
    }
    gaps
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bullet {
    Disc,
    Circle,
    Square,
}

pub fn bullet_at(depth: usize) -> Bullet {
    match depth {
        0 => Bullet::Disc,
        1 => Bullet::Circle,
        _ => Bullet::Square,
    }
}

#[derive(Clone, Copy)]
struct Ctx {
    place: Place,
    depth: usize,
    done: bool,
}

pub fn table_grid(table: &Block) -> Vec<Vec<Option<&Block>>> {
    let rows: Vec<&Block> = table.children.iter().flat_map(|part| part.children.iter()).collect();
    let columns = rows.first().map_or(0, |r| r.children.len());
    rows.iter().map(|row| (0..columns).map(|c| row.children.get(c)).collect()).collect()
}

pub fn column_aligns(table: &Block) -> Vec<Align> {
    let head = table.children.first().and_then(|part| part.children.first());
    head.map(|row| row.children.iter().map(|cell| if let BlockKind::TableCell { align, .. } = cell.kind { align } else { Align::None }).collect()).unwrap_or_default()
}

fn stacked(children: &[Block], look: &Look, ctx: Ctx) -> AnyElement {
    let mut column = div().w_full().flex().flex_col();
    let mut after: Option<Pixels> = None;
    for child in children {
        let m = margins(child, ctx.place);
        let gap = after.map_or(Pixels::ZERO, |a| a.max(m.before));
        column = column.child(div().w_full().pt(gap).child(block_element(child, look, ctx)));
        after = Some(m.after);
    }
    column.into_any_element()
}

fn base_style(ctx: Ctx, look: &Look) -> HighlightStyle {
    if ctx.done {
        let t = look.theme;
        HighlightStyle {
            color: Some(t.fg_3.into()),
            strikethrough: Some(StrikethroughStyle { thickness: HAIRLINE, color: Some(done_task_strike(t).into()) }),
            ..HighlightStyle::default()
        }
    } else {
        HighlightStyle::default()
    }
}

fn inline_text(block: &Block, look: &Look, base: HighlightStyle) -> AnyElement {
    if let Some((parts, math)) = inline_parts(&block.range, &block.inlines, look) {
        return parts_element(parts, math, look, base, LineSize::of(block));
    }
    match look.live {
        Some(live) => live_element(&block.range, &block.inlines, look, live, base, false),
        None => linked_text(drawn(&block.inlines, look, base), block.range.start, look),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct LineSize {
    text: Pixels,
    line: Pixels,
}

impl LineSize {
    fn of(block: &Block) -> Self {
        let (text, share) = match &block.kind {
            BlockKind::Heading { level } => (heading_size(*level), HEADING_LINE_HEIGHT),
            BlockKind::TableCell { .. } => (em(TABLE_SIZE), BODY_LINE_HEIGHT),
            _ => (EDITOR_FONT, BODY_LINE_HEIGHT),
        };
        Self { text, line: text * share }
    }
}

fn shows_tags(inline: &Inline, look: &Look) -> bool {
    look.live.is_some_and(|live| inline.marks.iter().any(|m| live.shows_mark(m)))
}

fn drawn_apart(inline: &Inline, look: &Look) -> bool {
    look.pictures.is_some_and(|p| p.slot(inline).is_some()) || math_part(inline, look).is_some()
}

fn holds_part(inlines: &[Inline], look: &Look) -> bool {
    inlines.iter().any(|i| drawn_apart(i, look) || (matches!(i.kind, InlineKind::Tag { .. }) && holds_part(&i.children, look)))
}

fn with_parts_outside_tags(inlines: &[Inline], look: &Look) -> Vec<Inline> {
    let mut out = Vec::with_capacity(inlines.len());
    for inline in inlines {
        let (InlineKind::Tag { .. }, [open, close]) = (&inline.kind, inline.marks.as_slice()) else {
            out.push(inline.clone());
            continue;
        };
        if !holds_part(&inline.children, look) {
            out.push(inline.clone());
            continue;
        }
        let mut from = inline.range.start;
        let mut marks = vec![open.clone()];
        let mut children = Vec::new();
        for child in with_parts_outside_tags(&inline.children, look) {
            if drawn_apart(&child, look) {
                out.push(Inline { range: from..child.range.start, marks: std::mem::take(&mut marks), children: std::mem::take(&mut children), ..inline.clone() });
                from = child.range.end;
                out.push(child);
            } else {
                children.push(child);
            }
        }
        marks.push(close.clone());
        out.push(Inline { range: from..inline.range.end, marks, children, ..inline.clone() });
    }
    out
}

enum Part {
    Text(Range<usize>, Vec<Inline>),
    Turn(usize),
    Picture(Arc<RenderImage>, f32, f32),
    Missing(usize, String, String),
    Math { at: usize, tex: String, display: bool, tree: Arc<MathNode> },
    Empty { at: usize, display: bool },
}

fn math_part(inline: &Inline, look: &Look) -> Option<Part> {
    let InlineKind::Math { latex, display } = &inline.kind else { return None };
    look.math?;
    if source_of(latex).is_empty() {
        return Some(Part::Empty { at: inline.range.start, display: *display });
    }
    match look.formula(latex, *display) {
        Some(Formula::Ready(tree)) => Some(Part::Math { at: inline.range.start, tex: latex.clone(), display: *display, tree }),
        _ => None,
    }
}

fn holds_turn(inlines: &[Inline]) -> bool {
    inlines.iter().any(|i| i.kind == InlineKind::TagBreak || holds_turn(&i.children))
}

fn holds_tag(inline: &Inline) -> bool {
    matches!(inline.kind, InlineKind::Tag { .. }) || inline.children.iter().any(holds_tag)
}

fn is_empty_tag(inline: &Inline) -> bool {
    matches!(inline.kind, InlineKind::Tag { .. }) && inline.children.iter().all(is_empty_tag)
}

fn last_turn(inlines: &[Inline]) -> Option<usize> {
    let last = inlines.iter().rfind(|i| !is_empty_tag(i))?;
    if last.kind == InlineKind::TagBreak { Some(last.range.start) } else { last_turn(&last.children) }
}

fn inline_parts(range: &Range<usize>, inlines: &[Inline], look: &Look) -> Option<(Vec<Part>, bool)> {
    let mut parts = Vec::new();
    let mut texts: Vec<Inline> = Vec::new();
    let mut from = range.start;
    let mut any = false;
    let mut math = false;
    for inline in &with_parts_outside_tags(inlines, look) {
        let part = if shows_tags(inline, look) {
            None
        } else {
            match look.pictures.and_then(|p| p.slot(inline)) {
                Some(Slot::Ready { image, width, height }) => Some(Part::Picture(image, width, height)),
                Some(Slot::Missing(title)) => match &inline.kind {
                    InlineKind::WikiLink { raw, .. } => Some(Part::Missing(inline.range.start, wiki_link_label(raw), title)),
                    InlineKind::Image { src, .. } => attachment_name(src).map(|name| Part::Missing(inline.range.start, name, title)),
                    _ => None,
                },
                _ => math_part(inline, look),
            }
        };
        match part {
            Some(part) => {
                any = true;
                math |= matches!(part, Part::Math { .. } | Part::Empty { .. });
                if from < inline.range.start {
                    let turn = last_turn(&texts);
                    parts.push(Part::Text(from..inline.range.start, std::mem::take(&mut texts)));
                    parts.extend(turn.map(Part::Turn));
                }
                texts.clear();
                parts.push(part);
                from = inline.range.end;
            }
            None => texts.push(inline.clone()),
        }
    }
    let shaped = has_shapes(inlines, &|inline| shows_tags(inline, look));
    if !any && !shaped {
        return None;
    }
    if from < range.end {
        parts.push(Part::Text(from..range.end, texts));
    }
    Some((parts, math || shaped || holds_turn(inlines)))
}

fn blank_line(at: usize, look: &Look, base: HighlightStyle) -> Option<gpui_kit::Div> {
    look.live.map(|live| live_word(&(at..at), &[], look, live, base, true))
}

pub fn cut(d: &Drawn, range: Range<usize>) -> Drawn {
    let clip = |r: &Range<usize>| (r.start.max(range.start) < r.end.min(range.end)).then(|| r.start.max(range.start) - range.start..r.end.min(range.end) - range.start);
    Drawn {
        text: d.text.get(range.clone()).unwrap_or("").to_owned(),
        runs: d.runs.iter().filter_map(|(r, style)| clip(r).map(|r| (r, *style))).collect(),
        mono: d.mono.iter().filter_map(clip).collect(),
        links: d.links.iter().filter_map(|(r, target)| clip(r).map(|r| (r, target.clone()))).collect(),
    }
}

pub fn words_of(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut spaced = false;
    for (at, c) in text.char_indices() {
        if c == '\n' {
            if at > start {
                out.push(start..at);
            }
            out.push(at..at + 1);
            start = at + 1;
            spaced = false;
        } else if c.is_whitespace() {
            spaced = true;
        } else if spaced {
            if at > start {
                out.push(start..at);
            }
            start = at;
            spaced = false;
        }
    }
    if text.len() > start {
        out.push(start..text.len());
    }
    out
}

fn word_box(word: AnyElement) -> AnyElement {
    div().debug_selector(|| "rendered-math-word".into()).flex().min_w_0().child(word).into_any_element()
}

pub fn ends_line(text: &str, words: &[Range<usize>], i: usize) -> bool {
    i + 1 >= words.len() || words.get(i + 1).and_then(|next| text.get(next.clone())) == Some("\n")
}

pub fn formula_shown(inline: &Inline, look: &Look) -> bool {
    matches!(math_part(inline, look), Some(Part::Math { .. }))
}

fn live_shapes(inlines: &[Inline], look: &Look, map: &SourceMap, out: &mut Vec<Shaped>) {
    for inline in inlines {
        if let InlineKind::Tag { style } = &inline.kind
            && !shows_tags(inline, look)
        {
            let start = inline.marks.iter().find(|m| m.start == inline.range.start).map_or(inline.range.start, |open| open.end);
            let end = inline.marks.iter().find(|m| m.end == inline.range.end && m.start >= start).map_or(inline.range.end, |close| close.start);
            out.extend(Shape::of(style).map(|shape| (map.to_display(start)..map.to_display(end), shape)));
        }
        live_shapes(&inline.children, look, map, out);
    }
}

struct Words {
    row: gpui_kit::Div,
    joined: Vec<AnyElement>,
    fresh: bool,
}

impl Words {
    fn turn(&mut self, size: LineSize, blank: impl FnOnce() -> Option<gpui_kit::Div>) {
        let height = if self.fresh { size.line } else { Pixels::ZERO };
        let line = blank().filter(|_| self.fresh).unwrap_or_else(div);
        self.add(line.w_full().h(height).into_any_element(), false);
        self.fresh = true;
    }

    fn part(&mut self, part: AnyElement) {
        self.add(part, false);
    }

    fn add(&mut self, word: AnyElement, glued: bool) {
        self.fresh = false;
        if !glued {
            self.settle();
        }
        self.joined.push(word);
    }

    fn settle(&mut self) {
        let word = if self.joined.len() > 1 { Some(div().flex().flex_none().items_baseline().children(self.joined.drain(..)).into_any_element()) } else { self.joined.pop() };
        if let Some(word) = word {
            self.row = std::mem::replace(&mut self.row, div()).child(word);
        }
    }

    fn done(mut self) -> gpui_kit::Div {
        self.settle();
        self.row
    }
}

fn word_parts(range: &Range<usize>, inlines: &[Inline], look: &Look, base: HighlightStyle, size: LineSize, words: &mut Words) {
    let (text, shapes, live) = match look.live {
        Some(live) => {
            let (d, map) = live_drawn(range, inlines, look, live, base, false);
            let mut shapes = Vec::new();
            live_shapes(inlines, look, &map, &mut shapes);
            (d, shapes, Some((live, map)))
        }
        None => {
            let (d, shapes) = drawn_with_shapes(inlines, look, base);
            (d, shapes, None)
        }
    };
    let all = pieces(&text.text, &shapes, words_of);
    let ranges: Vec<Range<usize>> = all.iter().map(|p| p.range.clone()).collect();
    let mut after_key = false;
    for (i, piece) in all.iter().enumerate() {
        let word = &piece.range;
        if &text.text[word.clone()] == "\n" {
            words.turn(size, || blank_line(live.as_ref().map_or(word.start, |(_, map)| map.to_source(word.start)), look, base));
            after_key = false;
            continue;
        }
        let drawn = match &live {
            Some((live, map)) => {
                let last = i + 1 == all.len();
                let end = if last { range.end } else { map.to_source(word.end) };
                let turned = all.get(i + 1).is_some_and(|next| map.to_source(next.range.end) == end);
                let claims_end = ends_line(&text.text, &ranges, i) && (last || !turned);
                live_word(&(map.to_source(word.start)..end), inlines, look, live, base, claims_end).into_any_element()
            }
            None => linked_text(cut(&text, word.clone()), range.start + word.start, look),
        };
        let boxed = if piece.shape == Shape::default() { word_box(drawn) } else { shaped_box(drawn, piece.shape, after_key, size.text, size.line, look.theme) };
        words.add(boxed, piece.glued);
        after_key = piece.shape.key;
    }
}

fn math_colors(look: &Look) -> MathColors {
    MathColors::of(look.theme, FONT_SANS)
}

fn empty_math(display: bool, look: &Look) -> AnyElement {
    let mut d = Drawn::default();
    let style = HighlightStyle { color: Some(look.theme.fg_3.into()), font_style: Some(FontStyle::Italic), ..HighlightStyle::default() };
    d.push(if display { EMPTY_DISPLAY } else { EMPTY_INLINE }, style, false);
    div().debug_selector(|| "rendered-math-empty".into()).flex().px(crate::math_view::INLINE_PAD).text_size(em(EMPTY_SIZE)).child(text_element(d)).into_any_element()
}

fn formula_element(look: &Look, tex: &str, display: bool, tree: Arc<MathNode>, placement: Placement) -> Option<MathElement> {
    let formulas = look.math?;
    Some(MathElement::new(Rc::clone(formulas), tex, display, tree, placement, math_colors(look)))
}

fn formula_box(element: MathElement) -> AnyElement {
    div().debug_selector(|| "rendered-math-formula".into()).flex().flex_none().child(element).into_any_element()
}

fn math_inline(look: &Look, tex: &str, display: bool, tree: Arc<MathNode>) -> AnyElement {
    let Some(element) = formula_element(look, tex, display, tree.clone(), if display { Placement::Display } else { Placement::Inline }) else { return div().into_any_element() };
    if display {
        div().debug_selector(|| "rendered-math-display".into()).w_full().flex().justify_center().my(em(DISPLAY_SPACE)).child(formula_box(element)).into_any_element()
    } else {
        div().debug_selector(|| "rendered-math-inline".into()).flex().flex_none().child(element).into_any_element()
    }
}

fn parts_element(parts: Vec<Part>, math: bool, look: &Look, base: HighlightStyle, size: LineSize) -> AnyElement {
    let t = look.theme;
    let row = if math {
        div().debug_selector(|| "rendered-math-line".into()).w_full().flex().flex_row().flex_wrap().items_baseline()
    } else {
        div().debug_selector(|| "rendered-picture-line".into()).w_full().flex().flex_row().flex_wrap().items_center()
    };
    let mut words = Words { row, joined: Vec::new(), fresh: true };
    for part in parts {
        if let Part::Text(range, inlines) = &part {
            if math {
                word_parts(range, inlines, look, base, size, &mut words);
                continue;
            }
            if look.live.is_some_and(|live| live_drawn(range, inlines, look, live, base, false).0.text.is_empty()) {
                continue;
            }
        }
        words.part(match part {
            Part::Turn(at) => {
                words.turn(size, || blank_line(at, look, base));
                continue;
            }
            Part::Text(range, inlines) => match look.live {
                Some(live) => live_box(&range, &inlines, look, live, base, false).min_w_0().into_any_element(),
                None => div().min_w_0().child(linked_text(drawn(&inlines, look, base), range.start, look)).into_any_element(),
            },
            Part::Picture(image, width, height) => img(ImageSource::Render(image))
                .debug_selector(|| "rendered-picture".into())
                .flex_none()
                .self_center()
                .w(px(width))
                .h(px(height))
                .max_w_full()
                .my(em(PICTURE_MARGIN))
                .rounded(R_MD)
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            Part::Missing(at, label, title) => {
                let mut d = Drawn::default();
                d.push(&label, over(base, look.underlined(t.fg_2, UNRESOLVED_UNDERLINE)), false);
                div()
                    .id(("missing-picture", at))
                    .debug_selector(|| "rendered-missing-picture".into())
                    .min_w_0()
                    .child(text_element(d))
                    .tooltip(crate::window::tip(title, t))
                    .into_any_element()
            }
            Part::Math { at, tex, display, tree } => editable(math_inline(look, &tex, display, tree), at, display, look),
            Part::Empty { at, display } => editable(empty_math(display, look), at, display, look),
        });
    }
    words.done().into_any_element()
}

fn editable(formula: AnyElement, at: usize, full: bool, look: &Look) -> AnyElement {
    let Some(live) = look.live else { return formula };
    let Some(on_formula) = live.on_formula.clone() else { return formula };
    let t = look.theme;
    let boxes = Rc::clone(&live.boxes);
    let editing = live.editing == Some(at);
    div()
        .debug_selector(move || format!("rendered-formula-{at}"))
        .when(full, |d| d.w_full())
        .when(!full, |d| d.flex().flex_none())
        .rounded(if full { R_SM } else { R_XS })
        .cursor_pointer()
        .when(editing, |d| d.bg(t.selected))
        .when(!editing, |d| d.hover(move |s| s.bg(t.hover)))
        .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, window, cx| {
            let mods = &event.modifiers;
            if mods.control || mods.platform || mods.shift || mods.alt {
                return;
            }
            cx.stop_propagation();
            on_formula(at, window, cx);
        })
        .on_children_prepainted(move |bounds, _, _| {
            if let Some(found) = bounds.first() {
                boxes.borrow_mut().push((at, *found));
            }
        })
        .child(formula)
        .into_any_element()
}

fn math_block_element(block: &Block, latex: &str, look: &Look) -> AnyElement {
    editable(math_block_shell(block, latex, look), block.range.start, true, look)
}

fn math_block_shell(block: &Block, latex: &str, look: &Look) -> AnyElement {
    let shell = div().debug_selector(|| "rendered-math-block".into()).w_full().rounded(R_SM).py(S2).px(S3);
    if source_of(latex).is_empty() && look.math.is_some() {
        return shell.flex().justify_center().child(empty_math(true, look)).into_any_element();
    }
    match look.formula(latex, true) {
        Some(Formula::Ready(tree)) => match formula_element(look, latex, true, tree, Placement::Display) {
            Some(element) => shell
                .child(
                    div()
                        .id(("rendered-math-block", block.range.start))
                        .w_full()
                        .overflow_x_scroll()
                        .flex()
                        .flex_row()
                        .child(div().flex_none().min_w_full().flex().justify_center().child(formula_box(element))),
                )
                .into_any_element(),
            None => mono_element(look.source(&block.range)),
        },
        Some(Formula::Failed(_)) => {
            let mut d = Drawn::default();
            d.push(look.source(&block.range), look.failed_style(), true);
            div().w_full().font_features(source_features()).child(text_element(d)).into_any_element()
        }
        _ => mono_element(look.source(&block.range)),
    }
}

fn source_block(block: &Block, look: &Look, live: &LiveLook) -> AnyElement {
    div()
        .debug_selector(|| "rendered-source-block".into())
        .w_full()
        .font_features(source_features())
        .child(live_element(&block.range, &[], look, live, HighlightStyle::default(), true))
        .into_any_element()
}

fn block_element(block: &Block, look: &Look, ctx: Ctx) -> AnyElement {
    let t = look.theme;
    if let Some(live) = look.live
        && shows_whole_source(&block.kind)
        && live.shows_source(&block.range)
    {
        return source_block(block, look, live);
    }
    match &block.kind {
        BlockKind::Paragraph => div().w_full().child(inline_text(block, look, base_style(ctx, look))).into_any_element(),
        BlockKind::Heading { level } => {
            let size = heading_size(*level);
            let display = *level <= 3;
            div()
                .debug_selector(move || format!("rendered-heading-{level}"))
                .w_full()
                .font_family(if display { FONT_DISPLAY } else { FONT_SANS })
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(size)
                .line_height(relative(HEADING_LINE_HEIGHT))
                .child(inline_text(block, look, base_style(ctx, look)))
                .into_any_element()
        }
        BlockKind::Quote => div().w_full().border_l_2().border_color(t.line_2).pl(S4).text_color(t.fg_2).italic().child(stacked(&block.children, look, ctx)).into_any_element(),
        BlockKind::BulletList { .. } | BlockKind::OrderedList { .. } => list_element(block, look, ctx),
        BlockKind::ListItem { .. } => stacked(&block.children, look, Ctx { place: Place::Item, ..ctx }),
        BlockKind::CodeFence { .. } | BlockKind::IndentedCode { .. } if look.live.is_some() => live_code_element(block, look),
        BlockKind::CodeFence { .. } | BlockKind::IndentedCode { .. } => code_element(block, look),
        BlockKind::MathBlock { latex } => math_block_element(block, latex, look),
        BlockKind::Html { html } => mono_element(html.strip_suffix('\n').unwrap_or(html)),
        BlockKind::Rule => div().w_full().h(HAIRLINE).bg(t.line_2).into_any_element(),
        BlockKind::Table => table_element(block, look, ctx),
        BlockKind::TableHead | BlockKind::TableBody | BlockKind::TableRow | BlockKind::TableCell { .. } => stacked(&block.children, look, ctx),
    }
}

fn mono_element(text: &str) -> AnyElement {
    let mut d = Drawn::default();
    d.push(text, HighlightStyle::default(), true);
    div().w_full().font_features(source_features()).child(text_element(d)).into_any_element()
}

fn code_group(at: usize) -> SharedString {
    SharedString::from(format!("rendered-code-{at}"))
}

fn copy_code_button(block: &Block, look: &Look) -> Option<AnyElement> {
    let t = look.theme;
    let at = block.range.start;
    let shown = look.code.filter(|_| code_of(&block.kind).is_some_and(|code| !code.is_empty()))?;
    let state = shown.at(at).map_or(CopyState::Idle, |b| b.copy);
    let has_caret = look.live.and_then(|live| live.caret).is_some_and(|caret| at <= caret && caret <= block.range.end);
    let copy = Rc::clone(&shown.copy);
    let block_fill = t.well.over(t.paper, t.well.a);
    let idle_fill = t.pressed.over(block_fill, t.pressed.a);
    let fills = copy_fills(t, state, (idle_fill, t.hover.over(idle_fill, t.hover.a)));
    let button = copy_button(
        t,
        state,
        CopyLook { id: format!("copy-code-{at}").into(), idle: COPY_BLOCK, icon_size: ICON_SM, keeps_width: false, said: copy_said(state, CODE_COPIED), fills },
    )
    .h(CONTROL_SM_H)
    .px(S2)
    .rounded(R_SM)
    .font_family(FONT_SANS)
    .text_size(T_XS)
    .when(look.live.is_some(), |button| button.tooltip(crate::window::tip(key_text(COPY_BLOCK_TITLE, Os::CURRENT), t)))
    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
        cx.stop_propagation();
        copy(at, window, cx);
    });
    let place = div().debug_selector(move || format!("copy-code-place-{at}")).absolute().top(S2).right(S2);
    let place = if has_caret || state != CopyState::Idle { place } else { place.invisible().group_hover(code_group(at), |style| style.visible()) };
    Some(place.child(button).into_any_element())
}

fn lines_in_view(block: &Block, look: &Look) -> Option<AnyElement> {
    let at = block.range.start;
    let held = look.code.filter(|code| code.at(at).is_some_and(|b| b.in_parts))?.held.clone();
    let count = code_of(&block.kind)?.matches('\n').count() + 1;
    let measure = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let line = bounds.size.height / count as f32;
        let view = window.content_mask().bounds;
        let line_at = |y: Pixels| ((y - bounds.top()) / line).clamp(0.0, count as f32);
        let seen = line_at(view.top()).floor() as usize..line_at(view.bottom()).ceil() as usize;
        cx.defer(move |cx| held.update(cx, |code, cx| code.see_lines(at, seen, cx)));
    };
    Some(canvas(measure, |_, (), _, _| {}).absolute().top_0().left_0().size_full().into_any_element())
}

fn code_box(block: &Block, look: &Look, code: AnyElement) -> AnyElement {
    let t = look.theme;
    let at = block.range.start;
    div()
        .debug_selector(|| "rendered-code".into())
        .group(code_group(at))
        .relative()
        .w_full()
        .bg(t.well)
        .rounded(R_MD)
        .py(S3)
        .px(S4)
        .font_family(FONT_MONO)
        .font_features(source_features())
        .text_size(em(CODE_SIZE))
        .line_height(relative(CODE_LINE_HEIGHT))
        .child(
            div()
                .id(("rendered-code", at))
                .w_full()
                .overflow_x_scroll()
                .flex()
                .flex_row()
                .child(div().relative().flex_none().whitespace_nowrap().child(code).children(lines_in_view(block, look))),
        )
        .children(copy_code_button(block, look))
        .into_any_element()
}

pub fn code_runs(tints: &[Tinted], theme: &Theme) -> Vec<(Range<usize>, HighlightStyle)> {
    let syntax = Syntax::of(theme);
    tints.iter().map(|t| (t.range.clone(), syntax.tint(t.tint))).collect()
}

fn code_element(block: &Block, look: &Look) -> AnyElement {
    let code = code_of(&block.kind).unwrap_or("").to_owned();
    let runs = code_runs(look.tints_at(block.range.start), look.theme);
    code_box(block, look, StyledText::new(code).with_highlights(runs).into_any_element())
}

fn live_code_element(block: &Block, look: &Look) -> AnyElement {
    let Some(live) = look.live else { return div().into_any_element() };
    code_box(block, look, live_element(&block.range, &[], look, live, HighlightStyle::default(), true))
}

fn task_box(checked: bool, t: &Theme) -> AnyElement {
    let square = div().flex_none().size(TASK_BOX).rounded(R_XS).flex().items_center().justify_center();
    let square = if checked {
        square.debug_selector(|| "rendered-task-checked".into()).bg(task_box_fill(t)).child(svg().path("icons/check.svg").size(TASK_CHECK).text_color(task_check_color(t)))
    } else {
        square.debug_selector(|| "rendered-task-open".into()).bg(t.field_bg).border_1().border_color(t.field)
    };
    div().flex_none().mt(em(TASK_BOX_DROP)).h(EDITOR_FONT * BODY_LINE_HEIGHT).child(square).into_any_element()
}

fn clickable_task(item: &Block, checked: bool, look: &Look) -> AnyElement {
    let boxed = task_box(checked, look.theme);
    let (Some(on_task), Some(mark)) = (look.on_task, item.marks.get(1)) else { return boxed };
    let on_task = on_task.clone();
    let at = mark.start + 1;
    div()
        .id(("task-box", item.range.start))
        .debug_selector(|| "rendered-task-box".into())
        .flex_none()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            on_task(at, window, cx);
        })
        .child(boxed)
        .into_any_element()
}

fn marker(bullet: Option<Bullet>, number: Option<u64>, indent: Pixels, t: &Theme) -> AnyElement {
    let line = EDITOR_FONT * BODY_LINE_HEIGHT;
    let slot = div().absolute().top_0().left(-indent).h(line).flex().flex_row().items_center().justify_end().text_color(t.fg_3);
    match (bullet, number) {
        (_, Some(n)) => slot.w((indent - NUMBER_GAP).max(Pixels::ZERO)).child(SharedString::from(format!("{n}."))).into_any_element(),
        (Some(b), None) => {
            let dot = div().flex_none().size(BULLET);
            let dot = match b {
                Bullet::Disc => dot.rounded_full().bg(t.fg_3),
                Bullet::Circle => dot.rounded_full().border_1().border_color(t.fg_3),
                Bullet::Square => dot.bg(t.fg_3),
            };
            slot.w((indent - BULLET_GAP).max(Pixels::ZERO)).child(dot).into_any_element()
        }
        (None, None) => div().into_any_element(),
    }
}

fn list_element(list: &Block, look: &Look, ctx: Ctx) -> AnyElement {
    let t = look.theme;
    let start = if let BlockKind::OrderedList { start, .. } = list.kind { Some(u64::from(start)) } else { None };
    let tasks = !list.children.is_empty() && list.children.iter().all(|item| matches!(item.kind, BlockKind::ListItem { task: Some(_) }));
    let indent = em(if tasks { TASK_LIST_INDENT } else { LIST_INDENT });
    let inner = Ctx { place: Place::Item, depth: ctx.depth + usize::from(start.is_none()), ..ctx };
    let bullet = start.is_none().then(|| bullet_at(ctx.depth));
    let mut column = div().w_full().flex().flex_col().pl(indent);
    let mut after: Option<Pixels> = None;
    for (n, item) in list.children.iter().enumerate() {
        let m = margins(item, Place::Item);
        let gap = match after {
            Some(a) => a.max(em(ITEM_GAP)).max(m.before),
            None => Pixels::ZERO,
        };
        let task = if let BlockKind::ListItem { task } = item.kind { task } else { None };
        let marks = item.marks.first().map(|first| first.start..item.marks.last().map_or(first.end, |last| last.end));
        let shown_marker = look.live.zip(marks).filter(|(live, _)| item.marks.iter().any(|m| live.shows_mark(m)));
        let body = match task {
            Some(checked) => div()
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .gap(TASK_GAP)
                .child(match &shown_marker {
                    Some((live, range)) => div().flex_none().child(live_element(range, &[], look, live, base_style(ctx, look), false)).into_any_element(),
                    None => clickable_task(item, checked, look),
                })
                .child(div().flex_1().min_w_0().child(stacked(&item.children, look, Ctx { done: ctx.done || checked, ..inner })))
                .into_any_element(),
            None => {
                let number = start.map(|s| s + n as u64);
                let slot = match &shown_marker {
                    Some((live, range)) => {
                        let line = EDITOR_FONT * BODY_LINE_HEIGHT;
                        div()
                            .absolute()
                            .top_0()
                            .left(-indent)
                            .w(indent)
                            .h(line)
                            .flex()
                            .flex_row()
                            .justify_end()
                            .text_color(t.fg_3)
                            .child(div().flex_none().child(live_element(range, &[], look, live, HighlightStyle::default(), false)))
                            .into_any_element()
                    }
                    None => marker(bullet, number, indent, t),
                };
                div().relative().w_full().child(slot).child(stacked(&item.children, look, inner)).into_any_element()
            }
        };
        column = column.child(div().w_full().pt(gap).child(body));
        after = Some(m.after);
    }
    column.into_any_element()
}

fn table_element(table: &Block, look: &Look, ctx: Ctx) -> AnyElement {
    let t = look.theme;
    let aligns = column_aligns(table);
    let head_rows = table.children.first().filter(|part| part.kind == BlockKind::TableHead).map_or(0, |part| part.children.len());
    let mut column = div().debug_selector(|| "rendered-table".into()).w_full().flex().flex_col().text_size(em(TABLE_SIZE)).border_t_1().border_l_1().border_color(t.line_2);
    for (r, cells) in table_grid(table).into_iter().enumerate() {
        let mut row = div().w_full().flex().flex_row();
        for (c, cell) in cells.into_iter().enumerate() {
            let align = aligns.get(c).copied().unwrap_or(Align::None);
            let inlines: &[Inline] = cell.map_or(&[], |b| &b.inlines);
            let mut base = base_style(ctx, look);
            if r < head_rows && inlines.iter().any(holds_tag) {
                base.background_color = Some(t.well.over(t.paper, t.well.a).into());
            }
            let text = match (look.live, cell) {
                (_, Some(cell)) if look.live.is_some() || has_shapes(inlines, &|_| false) => inline_text(cell, look, base),
                _ => text_element(drawn(inlines, look, base)),
            };
            let content = div().debug_selector(move || format!("rendered-cell-{r}-{c}")).min_w_0().child(text);
            let holder = div()
                .debug_selector(move || format!("rendered-cell-box-{r}-{c}"))
                .flex_1()
                .min_w(em(CELL_MIN))
                .flex()
                .flex_row()
                .px(CELL_PAD_X)
                .py(CELL_PAD_Y)
                .border_r_1()
                .border_b_1()
                .border_color(t.line_2);
            let (content, holder) = match align {
                Align::Right => (content.text_right(), holder.justify_end()),
                Align::Center => (content.text_center(), holder.justify_center()),
                Align::Left | Align::None => (content.text_left(), holder.justify_start()),
            };
            let holder = if r < head_rows { holder.bg(t.well).font_weight(FontWeight::SEMIBOLD) } else { holder };
            row = row.child(holder.child(content));
        }
        column = column.child(row);
    }
    column.into_any_element()
}

fn wiki_names(blocks: &[Block]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for block in blocks {
        block.walk(&mut |b| {
            for inline in &b.inlines {
                inline.walk(&mut |i| {
                    if let InlineKind::WikiLink { raw, embed: false } = &i.kind {
                        let name = wiki_link_name(raw);
                        if !names.contains(&name) {
                            names.push(name);
                        }
                    }
                });
            }
        });
    }
    names
}

pub struct RenderedNote {
    pub text: String,
    pub blocks: Vec<Block>,
    pub gaps: Vec<Pixels>,
    pub unresolved: HashSet<String>,
    pub folds: RefCell<Folds>,
}

impl RenderedNote {
    pub fn new(text: String, resolve: impl FnOnce(&[String]) -> Vec<Option<String>>) -> Self {
        let blocks = parse_with_tags(&text);
        let unresolved = unresolved_names(&blocks, resolve);
        let gaps = row_gaps(&blocks);
        let folds = RefCell::new(Folds::new(&text, &blocks));
        Self { text, blocks, gaps, unresolved, folds }
    }

    pub fn look<'a>(&'a self, theme: &'static Theme, pictures: Option<&'a Pictures>, follow: Option<&'a FollowFn>) -> Look<'a> {
        Look { theme, note: &self.text, unresolved: &self.unresolved, live: None, pictures, on_task: None, follow, math: None, code: None }
    }

    pub fn row(&self, ix: usize, theme: &'static Theme) -> AnyElement {
        block_row(&self.blocks, &self.gaps, ix, &self.look(theme, None, None))
    }
}

pub fn unresolved_names(blocks: &[Block], resolve: impl FnOnce(&[String]) -> Vec<Option<String>>) -> HashSet<String> {
    let names = wiki_names(blocks);
    let found = resolve(&names);
    names.into_iter().zip(found.into_iter().chain(std::iter::repeat(None))).filter(|(_, id)| id.is_none()).map(|(name, _)| name).collect()
}

const TOP: Ctx = Ctx { place: Place::Top, depth: 0, done: false };

pub fn block_row(blocks: &[Block], gaps: &[Pixels], ix: usize, look: &Look) -> AnyElement {
    let Some(block) = blocks.get(ix) else { return div().into_any_element() };
    row_shell(blocks, gaps, ix, block_element(block, look, TOP))
}

fn space_after(blocks: &[Block], ix: usize) -> Pixels {
    if ix + 1 == blocks.len() { blocks.get(ix).map_or(Pixels::ZERO, |block| top_margins(block).after + S5) } else { Pixels::ZERO }
}

fn row_shell(blocks: &[Block], gaps: &[Pixels], ix: usize, child: AnyElement) -> AnyElement {
    let top = if ix == 0 { S1 } else { gaps.get(ix).copied().unwrap_or(Pixels::ZERO) };
    div().debug_selector(move || format!("rendered-row-{ix}")).w_full().pt(top).pb(space_after(blocks, ix)).child(child).into_any_element()
}

pub fn folding_row(blocks: &[Block], gaps: &[Pixels], ix: usize, look: &Look, fold: Fold, toggle: &FoldFn) -> AnyElement {
    let Some(block) = blocks.get(ix) else { return div().into_any_element() };
    let shows_source = look.live.is_some_and(|live| live.shows_source(&block.range));
    let details = match fold {
        Fold::Tail if shows_source => None,
        Fold::Hidden | Fold::Tail => return div().w_full().pb(space_after(blocks, ix)).into_any_element(),
        Fold::Open | Fold::Closed if !shows_source => drawn_parts(look.note, block),
        _ => None,
    };
    match details {
        Some((summary, rest)) => row_shell(blocks, gaps, ix, details_element(block.range.start, &summary, rest.as_ref(), fold == Fold::Open, look, toggle)),
        None => block_row(blocks, gaps, ix, look),
    }
}

fn details_element(at: usize, summary: &Block, rest: Option<&Block>, open: bool, look: &Look, toggle: &FoldFn) -> AnyElement {
    let t = look.theme;
    let text = |block: &Block| {
        if let Some(live) = look.live {
            live.cover(look.note, block);
        }
        inline_text(block, look, HighlightStyle::default())
    };
    let toggle = Rc::clone(toggle);
    let arrow = div()
        .id(("details-toggle", at))
        .debug_selector(move || format!("details-toggle-{at}"))
        .role(Role::Button)
        .aria_label(if open { CLOSE_DETAILS } else { OPEN_DETAILS })
        .aria_expanded(open)
        .flex_none()
        .size(CONTROL_SM_H)
        .flex()
        .items_center()
        .justify_center()
        .rounded(R_SM)
        .cursor_pointer()
        .hover(move |style| style.bg(t.hover))
        .child(svg().path(if open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" }).size(ICON).text_color(t.fg_3))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            toggle(at, window, cx);
        });
    let line = EDITOR_FONT * BODY_LINE_HEIGHT;
    div()
        .debug_selector(|| "rendered-details".into())
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .gap(S1)
                .child(div().flex_none().h(line).flex().items_center().child(arrow))
                .child(div().debug_selector(|| "rendered-summary".into()).flex_1().min_w_0().child(text(summary))),
        )
        .children(rest.filter(|_| open).map(|rest| div().debug_selector(|| "rendered-details-text".into()).w_full().pt(em(PARAGRAPH_AFTER)).child(text(rest))))
        .into_any_element()
}

pub fn gap_row(at: usize, first: bool, look: &Look, live: &LiveLook) -> AnyElement {
    div()
        .debug_selector(|| "rendered-gap-row".into())
        .w_full()
        .pt(if first { S1 } else { em(PARAGRAPH_AFTER) })
        .child(live_element(&(at..at), &[], look, live, HighlightStyle::default(), false))
        .into_any_element()
}

pub fn rendered_list() -> ListState {
    ListState::new(0, ListAlignment::Top, LIST_OVERDRAW)
}

pub fn rendered_view(
    note: Rc<RenderedNote>,
    state: ListState,
    theme: &'static Theme,
    pictures: Option<Rc<Pictures>>,
    formulas: Option<Rc<Formulas>>,
    follow: Option<FollowFn>,
    code: Entity<CodeBlocks>,
) -> AnyElement {
    let copy: CopyCodeFn = {
        let (note, code) = (Rc::clone(&note), code.clone());
        Rc::new(move |at, _, cx| {
            if let Some(text) = code_at(&note.blocks, at) {
                code.update(cx, |code, cx| {
                    code.copy(at, &text, cx);
                });
            }
        })
    };
    let toggle: FoldFn = {
        let (note, state) = (Rc::clone(&note), state.clone());
        Rc::new(move |at, window, _| {
            note.folds.borrow_mut().flip(at);
            if let Some(rows) = note.folds.borrow().rows_of(at, &note.blocks) {
                state.splice(rows.clone(), rows.len());
            }
            window.refresh();
        })
    };
    div()
        .debug_selector(|| "rendered-view".into())
        .size_full()
        .font_family(FONT_SANS)
        .text_size(EDITOR_FONT)
        .line_height(relative(BODY_LINE_HEIGHT))
        .text_color(theme.fg)
        .child(
            list(state, move |ix: usize, window: &mut Window, cx: &mut App| {
                if let (Some(pictures), Some(block)) = (&pictures, note.blocks.get(ix)) {
                    pictures.want_block(block, window, cx);
                }
                if let (Some(formulas), Some(block)) = (&formulas, note.blocks.get(ix)) {
                    formulas.want_block(block, window, cx);
                }
                let blocks = note.blocks.get(ix).map(|block| code.update(cx, |code, cx| code.blocks_in(block, None, cx))).unwrap_or_default();
                let looked = CodeLook { blocks, copy: Rc::clone(&copy), held: code.clone() };
                let look = note.look(theme, pictures.as_deref(), follow.as_ref()).with_math(formulas.as_ref()).with_code(Some(&looked));
                let fold = note.folds.borrow().at(ix, &note.blocks);
                folding_row(&note.blocks, &note.gaps, ix, &look, fold, &toggle)
            })
            .size_full(),
        )
        .into_any_element()
}

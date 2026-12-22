use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, FontStyle, FontWeight, HighlightStyle, ListAlignment, ListState, Pixels, SharedString, StrikethroughStyle, StyledText, UnderlineStyle, Window, div, list, px,
    relative, svg,
};
use notes_core::links::{wiki_link_label, wiki_link_name};
use notes_core::markdown::{Align, Block, BlockKind, Inline, InlineKind, parse};

use crate::editor::{BODY_LINE_HEIGHT, EDITOR_FONT, caret_color, source_features};
use crate::theme::{Color, FONT_DISPLAY, FONT_MONO, FONT_SANS, Mode, R_MD, R_XS, S1, S3, S4, S5, Theme};

pub const PARAGRAPH_AFTER: f32 = 0.75;
pub const HEADING_BEFORE: f32 = 1.5;
pub const HEADING_AFTER: f32 = 0.5;
pub const HEADING_LINE_HEIGHT: f32 = 1.25;
pub const HEADING_SIZES: [f32; 3] = [1.875, 1.375, 1.125];
pub const STRONG_WEIGHT: f32 = 650.0;
pub const LIST_INDENT: f32 = 1.4;
pub const TASK_LIST_INDENT: f32 = 0.1;
pub const ITEM_GAP: f32 = 0.3;
pub const TASK_GAP: Pixels = px(10.0);
pub const TASK_BOX: Pixels = px(16.0);
pub const TASK_BOX_DROP: f32 = 0.32;
pub const TASK_CHECK: Pixels = px(12.0);
pub const TASK_STRIKE_SHARE: f32 = 0.6;
pub const BULLET: Pixels = px(6.0);
pub const BULLET_GAP: Pixels = px(8.0);
pub const NUMBER_GAP: Pixels = px(4.0);
pub const CODE_SIZE: f32 = 0.875;
pub const CODE_LINE_HEIGHT: f32 = 1.55;
pub const CODE_AFTER: f32 = 1.0;
pub const RULE_SPACE: f32 = 2.0;
pub const TABLE_SIZE: f32 = 0.9375;
pub const TABLE_AFTER: f32 = 1.0;
pub const CELL_PAD_X: Pixels = px(10.0);
pub const CELL_PAD_Y: Pixels = px(6.0);
pub const CELL_MIN: f32 = 3.0;
pub const MATH_SPACE: f32 = 0.75;
pub const LINK_UNDERLINE: Pixels = px(1.0);
pub const UNRESOLVED_UNDERLINE: Pixels = px(2.0);
pub const LIST_OVERDRAW: Pixels = px(800.0);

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
}

impl Look<'_> {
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
    let mut out = Drawn::default();
    for inline in inlines {
        draw_inline(inline, look, base, &mut out);
    }
    out
}

fn draw_inline(inline: &Inline, look: &Look, style: HighlightStyle, out: &mut Drawn) {
    let t = look.theme;
    let children = |style: HighlightStyle, out: &mut Drawn| {
        for child in &inline.children {
            draw_inline(child, look, style, out);
        }
    };
    match &inline.kind {
        InlineKind::Text { text } => out.push(text, style, false),
        InlineKind::SoftBreak | InlineKind::HardBreak => out.push("\n", style, false),
        InlineKind::Emphasis => children(over(style, HighlightStyle { font_style: Some(FontStyle::Italic), ..HighlightStyle::default() }), out),
        InlineKind::Strong => children(over(style, HighlightStyle { font_weight: Some(FontWeight(STRONG_WEIGHT)), ..HighlightStyle::default() }), out),
        InlineKind::Strike => {
            children(over(style, HighlightStyle { strikethrough: Some(StrikethroughStyle { thickness: px(1.0), color: None }), ..HighlightStyle::default() }), out)
        }
        InlineKind::Code { code } => out.push(code, over(style, HighlightStyle { background_color: Some(t.well.into()), ..HighlightStyle::default() }), true),
        InlineKind::Link { .. } => children(over(style, look.underlined(t.accent_text, LINK_UNDERLINE)), out),
        InlineKind::Image { alt, .. } => out.push(alt, over(style, look.colored(t.fg_2)), false),
        InlineKind::WikiLink { raw, embed: true } => out.push(&wiki_link_label(raw), over(style, look.colored(t.fg_2)), false),
        InlineKind::WikiLink { raw, embed: false } => {
            let link = if look.is_unresolved(raw) { look.underlined(t.fg_2, UNRESOLVED_UNDERLINE) } else { look.underlined(t.accent_text, LINK_UNDERLINE) };
            out.push(&wiki_link_label(raw), over(style, link), false);
        }
        InlineKind::Math { .. } => out.push(look.source(&inline.range), style, true),
        InlineKind::EscapedDollar => out.push("$", style, false),
        InlineKind::Html { html } => out.push(html, style, true),
    }
}

fn text_element(d: Drawn) -> AnyElement {
    let mono: Vec<(Range<usize>, SharedString)> = d.mono.into_iter().map(|r| (r, SharedString::from(FONT_MONO))).collect();
    StyledText::new(d.text).with_highlights(d.runs).with_font_family_overrides(mono).into_any_element()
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
    let zero = px(0.0);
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
    let first = block.children.first().map_or(px(0.0), |c| margins(c, inner).before);
    let last = block.children.last().map_or(px(0.0), |c| margins(c, inner).after);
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
        gaps.push(after.map_or(px(0.0), |a: Pixels| a.max(m.before)));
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
        let gap = after.map_or(px(0.0), |a| a.max(m.before));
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
            strikethrough: Some(StrikethroughStyle { thickness: px(1.0), color: Some(done_task_strike(t).into()) }),
            ..HighlightStyle::default()
        }
    } else {
        HighlightStyle::default()
    }
}

fn block_element(block: &Block, look: &Look, ctx: Ctx) -> AnyElement {
    let t = look.theme;
    match &block.kind {
        BlockKind::Paragraph => div().w_full().child(text_element(drawn(&block.inlines, look, base_style(ctx, look)))).into_any_element(),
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
                .child(text_element(drawn(&block.inlines, look, base_style(ctx, look))))
                .into_any_element()
        }
        BlockKind::Quote => div().w_full().border_l_2().border_color(t.line_2).pl(S4).text_color(t.fg_2).italic().child(stacked(&block.children, look, ctx)).into_any_element(),
        BlockKind::BulletList { .. } | BlockKind::OrderedList { .. } => list_element(block, look, ctx),
        BlockKind::ListItem { .. } => stacked(&block.children, look, Ctx { place: Place::Item, ..ctx }),
        BlockKind::CodeFence { code, .. } | BlockKind::IndentedCode { code } => code_element(code.strip_suffix('\n').unwrap_or(code), block.range.start, look),
        BlockKind::MathBlock { .. } => mono_element(look.source(&block.range)),
        BlockKind::Html { html } => mono_element(html.strip_suffix('\n').unwrap_or(html)),
        BlockKind::Rule => div().w_full().h(px(1.0)).bg(t.line_2).into_any_element(),
        BlockKind::Table => table_element(block, look, ctx),
        BlockKind::TableHead | BlockKind::TableBody | BlockKind::TableRow | BlockKind::TableCell { .. } => stacked(&block.children, look, ctx),
    }
}

fn mono_element(text: &str) -> AnyElement {
    let mut d = Drawn::default();
    d.push(text, HighlightStyle::default(), true);
    div().w_full().font_features(source_features()).child(text_element(d)).into_any_element()
}

fn code_element(code: &str, at: usize, look: &Look) -> AnyElement {
    let t = look.theme;
    div()
        .debug_selector(|| "rendered-code".into())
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
            div().id(("rendered-code", at)).w_full().overflow_x_scroll().flex().flex_row().child(div().flex_none().whitespace_nowrap().child(SharedString::from(code.to_owned()))),
        )
        .into_any_element()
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

fn marker(bullet: Option<Bullet>, number: Option<u64>, indent: Pixels, t: &Theme) -> AnyElement {
    let line = EDITOR_FONT * BODY_LINE_HEIGHT;
    let slot = div().absolute().top_0().left(-indent).h(line).flex().flex_row().items_center().justify_end().text_color(t.fg_3);
    match (bullet, number) {
        (_, Some(n)) => slot.w((indent - NUMBER_GAP).max(px(0.0))).child(SharedString::from(format!("{n}."))).into_any_element(),
        (Some(b), None) => {
            let dot = div().flex_none().size(BULLET);
            let dot = match b {
                Bullet::Disc => dot.rounded_full().bg(t.fg_3),
                Bullet::Circle => dot.rounded_full().border_1().border_color(t.fg_3),
                Bullet::Square => dot.bg(t.fg_3),
            };
            slot.w((indent - BULLET_GAP).max(px(0.0))).child(dot).into_any_element()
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
            None => px(0.0),
        };
        let task = if let BlockKind::ListItem { task } = item.kind { task } else { None };
        let body = match task {
            Some(checked) => div()
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .gap(TASK_GAP)
                .child(task_box(checked, t))
                .child(div().flex_1().min_w_0().child(stacked(&item.children, look, Ctx { done: ctx.done || checked, ..inner })))
                .into_any_element(),
            None => {
                let number = start.map(|s| s + n as u64);
                div().relative().w_full().child(marker(bullet, number, indent, t)).child(stacked(&item.children, look, inner)).into_any_element()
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
            let content = div().debug_selector(move || format!("rendered-cell-{r}-{c}")).min_w_0().child(text_element(drawn(inlines, look, base_style(ctx, look))));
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
}

impl RenderedNote {
    pub fn new(text: String, resolve: impl FnOnce(&[String]) -> Vec<Option<String>>) -> Self {
        let blocks = parse(&text);
        let names = wiki_names(&blocks);
        let found = resolve(&names);
        let unresolved = names.into_iter().zip(found.into_iter().chain(std::iter::repeat(None))).filter(|(_, id)| id.is_none()).map(|(name, _)| name).collect();
        let gaps = row_gaps(&blocks);
        Self { text, blocks, gaps, unresolved }
    }

    pub fn look(&self, theme: &'static Theme) -> Look<'_> {
        Look { theme, note: &self.text, unresolved: &self.unresolved }
    }

    pub fn row(&self, ix: usize, theme: &'static Theme) -> AnyElement {
        let Some(block) = self.blocks.get(ix) else { return div().into_any_element() };
        let look = self.look(theme);
        let top = if ix == 0 { S1 } else { self.gaps.get(ix).copied().unwrap_or(px(0.0)) };
        let bottom = if ix + 1 == self.blocks.len() { top_margins(block).after + S5 } else { px(0.0) };
        div()
            .debug_selector(move || format!("rendered-row-{ix}"))
            .w_full()
            .pt(top)
            .pb(bottom)
            .child(block_element(block, &look, Ctx { place: Place::Top, depth: 0, done: false }))
            .into_any_element()
    }
}

pub fn rendered_list() -> ListState {
    ListState::new(0, ListAlignment::Top, LIST_OVERDRAW)
}

pub fn rendered_view(note: Rc<RenderedNote>, state: ListState, theme: &'static Theme) -> AnyElement {
    div()
        .debug_selector(|| "rendered-view".into())
        .size_full()
        .font_family(FONT_SANS)
        .text_size(EDITOR_FONT)
        .line_height(relative(BODY_LINE_HEIGHT))
        .text_color(theme.fg)
        .child(list(state, move |ix: usize, _: &mut Window, _: &mut App| note.row(ix, theme)).size_full())
        .into_any_element()
}

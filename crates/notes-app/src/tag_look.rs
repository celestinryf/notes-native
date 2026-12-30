use std::ops::Range;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, HighlightStyle, Hsla, Pixels, StrikethroughStyle, UnderlineStyle, div};
use notes_core::markdown::{Inline, InlineKind, Rgba, TagStyle};

use crate::theme::{Color, FONT_SANS, HAIRLINE, HAIRLINE_GAP, KEYCAP_H, KEYCAP_MIN_W, R_SM, S1, T_XS, Theme, highlight_fill, readable_on};

pub const SMALL_SIZE: f32 = 0.85;
pub const SCRIPT_SIZE: f32 = 0.75;
pub const SUPERSCRIPT_RISE: f32 = 0.35;
pub const SUBSCRIPT_DROP: f32 = 0.15;
pub const BASELINE_SHARE: f32 = 0.355;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TagPaint {
    pub ink: Option<Color>,
    pub ground: Option<Color>,
    pub page: Option<Color>,
}

fn on_page(color: Rgba, t: &Theme) -> Color {
    let share = f32::from(color.a) / 255.0;
    Color { r: color.r, g: color.g, b: color.b, a: 1.0 }.over(t.paper, share)
}

impl TagPaint {
    pub fn inside(self, style: &TagStyle, t: &Theme) -> Self {
        match style {
            TagStyle::Highlight => Self { ground: Some(highlight_fill(t)), ..self },
            TagStyle::Colors { text, ground } => {
                Self { ink: text.map(|c| on_page(c, t)).or(self.ink), ground: ground.map(|c| readable_on(on_page(c, t), t.fg)).or(self.ground), ..self }
            }
            TagStyle::Key => Self { page: Some(t.well.over(self.page_of(t), t.well.a)), ..self },
            _ => self,
        }
    }

    fn page_of(self, t: &Theme) -> Color {
        self.page.unwrap_or(t.paper)
    }

    pub fn on(page: Option<Hsla>) -> Self {
        Self { page: page.map(Color::from), ..Self::default() }
    }

    pub fn inside_link(self) -> Self {
        Self { ink: None, ..self }
    }

    pub fn inked(self, style: HighlightStyle, t: &Theme) -> HighlightStyle {
        if self.ink.is_none() && self.ground.is_none() {
            return style;
        }
        let page = self.page_of(t);
        let ground = style.background_color.map_or(page, |c| Color::from(c).over(page, c.a));
        let ink = self.ink.unwrap_or_else(|| style.color.map_or(t.fg, Color::from));
        HighlightStyle { color: Some(readable_on(ink, ground).into()), ..style }
    }
}

pub fn line_through() -> StrikethroughStyle {
    StrikethroughStyle { thickness: HAIRLINE, color: None }
}

pub fn line_under() -> UnderlineStyle {
    UnderlineStyle { thickness: HAIRLINE, color: None, wavy: false }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shape {
    pub small: bool,
    pub lowered: bool,
    pub raised: bool,
    pub key: bool,
}

impl Shape {
    pub fn of(style: &TagStyle) -> Option<Self> {
        match style {
            TagStyle::Small => Some(Self { small: true, ..Self::default() }),
            TagStyle::Subscript => Some(Self { lowered: true, ..Self::default() }),
            TagStyle::Superscript => Some(Self { raised: true, ..Self::default() }),
            TagStyle::Key => Some(Self { key: true, ..Self::default() }),
            _ => None,
        }
    }

    fn and(self, other: Self) -> Self {
        Self { small: self.small || other.small, lowered: self.lowered || other.lowered, raised: self.raised || other.raised, key: self.key || other.key }
    }

    fn is_script(self) -> bool {
        self.lowered || self.raised
    }

    pub fn size(self) -> f32 {
        (if self.small { SMALL_SIZE } else { 1.0 }) * if self.is_script() { SCRIPT_SIZE } else { 1.0 }
    }

    pub fn drop(self) -> f32 {
        let moved = match (self.raised, self.lowered) {
            (true, _) => -SUPERSCRIPT_RISE,
            (_, true) => SUBSCRIPT_DROP,
            _ => 0.0,
        };
        BASELINE_SHARE * (1.0 - self.size()) + moved
    }
}

pub type Shaped = (Range<usize>, Shape);

pub fn has_shapes(inlines: &[Inline], shown: &impl Fn(&Inline) -> bool) -> bool {
    inlines.iter().any(|i| (!shown(i) && matches!(&i.kind, InlineKind::Tag { style } if Shape::of(style).is_some())) || has_shapes(&i.children, shown))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub range: Range<usize>,
    pub shape: Shape,
    pub glued: bool,
}

pub fn pieces(text: &str, shaped: &[Shaped], words: impl Fn(&str) -> Vec<Range<usize>>) -> Vec<Piece> {
    let shape_at = |r: &Range<usize>| shaped.iter().filter(|(s, _)| s.start <= r.start && r.end <= s.end).fold(Shape::default(), |all, (_, shape)| all.and(*shape));
    let mut keys: Vec<Range<usize>> = shaped.iter().filter(|(r, shape)| shape.key && !r.is_empty()).map(|(r, _)| r.clone()).collect();
    keys.sort_by_key(|r| (r.start, usize::MAX - r.end));
    let mut ranges = Vec::new();
    let mut at = 0;
    let plain = |ranges: &mut Vec<Range<usize>>, part: Range<usize>| {
        for word in words(&text[part.clone()]) {
            let word = part.start + word.start..part.start + word.end;
            let mut edges: Vec<usize> = shaped.iter().flat_map(|(r, _)| [r.start, r.end]).filter(|e| word.start < *e && *e < word.end).chain([word.end]).collect();
            edges.sort_unstable();
            edges.dedup();
            let mut from = word.start;
            for edge in edges {
                ranges.push(from..edge);
                from = edge;
            }
        }
    };
    for key in keys {
        if key.start < at {
            continue;
        }
        plain(&mut ranges, at..key.start);
        at = key.end;
        ranges.push(key);
    }
    plain(&mut ranges, at..text.len());
    let mut out: Vec<Piece> = Vec::with_capacity(ranges.len());
    for range in ranges {
        let shape = shape_at(&range);
        let joined = text[..range.start].ends_with(|c: char| !c.is_whitespace()) && !text[range.clone()].starts_with(char::is_whitespace);
        let glued = joined && out.last().is_some_and(|before| before.shape.is_script() || shape.is_script());
        out.push(Piece { range, shape, glued });
    }
    out
}

pub fn shaped_box(word: AnyElement, shape: Shape, after_key: bool, size: Pixels, line: Pixels, t: &'static Theme) -> AnyElement {
    if shape.key {
        let cap = div()
            .debug_selector(|| "rendered-key".into())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .min_w(KEYCAP_MIN_W)
            .h(KEYCAP_H)
            .px(S1)
            .rounded(R_SM)
            .bg(t.well)
            .font_family(FONT_SANS)
            .text_size(T_XS)
            .line_height(KEYCAP_H)
            .text_color(t.fg_2)
            .whitespace_nowrap()
            .child(word);
        let baseline = div().w(Pixels::ZERO).h(line);
        return div().flex().flex_none().when(after_key, |cap| cap.ml(HAIRLINE_GAP)).child(baseline).child(cap.mt((line - KEYCAP_H) / 2.0)).into_any_element();
    }
    div()
        .debug_selector(|| "rendered-shaped".into())
        .flex()
        .min_w_0()
        .relative()
        .top(size * shape.drop())
        .text_size(size * shape.size())
        .line_height(line)
        .child(word)
        .into_any_element()
}

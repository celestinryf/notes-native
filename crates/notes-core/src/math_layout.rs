use std::cell::RefCell;
use std::collections::HashMap;

use crate::math_engine::{MathNode, NodeKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    Main,
    Math,
    Ams,
    Caligraphic,
    Fraktur,
    SansSerif,
    Script,
    Typewriter,
    Size1,
    Size2,
    Size3,
    Size4,
    Text,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "KaTeX_Main",
            Self::Math => "KaTeX_Math",
            Self::Ams => "KaTeX_AMS",
            Self::Caligraphic => "KaTeX_Caligraphic",
            Self::Fraktur => "KaTeX_Fraktur",
            Self::SansSerif => "KaTeX_SansSerif",
            Self::Script => "KaTeX_Script",
            Self::Typewriter => "KaTeX_Typewriter",
            Self::Size1 => "KaTeX_Size1",
            Self::Size2 => "KaTeX_Size2",
            Self::Size3 => "KaTeX_Size3",
            Self::Size4 => "KaTeX_Size4",
            Self::Text => "text",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Face {
    pub family: Family,
    pub bold: bool,
    pub italic: bool,
}

impl Face {
    pub const MAIN: Self = Self { family: Family::Main, bold: false, italic: false };

    fn drawn_bolder_than_katex_measures(self) -> bool {
        self.family == Family::Fraktur && self.bold
    }

    pub fn metrics(self) -> (f64, f64) {
        match (self.family, self.bold, self.italic) {
            (Family::Main, true, true) => (0.76, 0.25),
            (Family::Main, true, false) => (0.95, 0.27),
            (Family::Main, false, true) => (0.75, 0.25),
            (Family::Main, false, false) => (0.9, 0.27),
            (Family::Math, true, _) => (0.73, 0.22),
            (Family::Math, false, _) => (0.72, 0.22),
            (Family::Ams, ..) => (1.0, 0.46),
            (Family::Caligraphic, true, _) => (0.84, 0.16),
            (Family::Caligraphic, false, _) => (0.79, 0.14),
            (Family::Fraktur, true, _) => (0.74, 0.24),
            (Family::Fraktur, false, _) => (0.74, 0.26),
            (Family::SansSerif, ..) => (0.75, 0.25),
            (Family::Script, ..) => (0.74, 0.31),
            (Family::Typewriter, ..) => (0.69, 0.23),
            (Family::Size1, ..) => (0.85, 0.35),
            (Family::Size2, ..) => (1.36, 0.86),
            (Family::Size3, ..) => (1.45, 0.95),
            (Family::Size4, ..) => (1.75, 1.25),
            (Family::Text, ..) => (0.89, 0.22),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Glyphs {
        x: f64,
        y: f64,
        width: f64,
        text: String,
        face: Face,
        size: f64,
        color: Option<String>,
    },
    Rule {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        dashed: bool,
        color: Option<String>,
    },
    Fill {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        color: String,
    },
    Path {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        view_box: Option<String>,
        aspect: Option<String>,
        path_name: Option<String>,
        alternate: Option<String>,
        data: Option<String>,
        color: Option<String>,
    },
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        thickness: f64,
        color: Option<String>,
    },
}

impl Item {
    fn shift(&mut self, dx: f64, dy: f64) {
        match self {
            Self::Glyphs { x, y, .. } | Self::Rule { x, y, .. } | Self::Fill { x, y, .. } | Self::Path { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Self::Line { x1, y1, x2, y2, .. } => {
                *x1 += dx;
                *x2 += dx;
                *y1 += dy;
                *y2 += dy;
            }
        }
    }

    pub fn bounds(&self) -> (f64, f64, f64, f64) {
        match self {
            Self::Glyphs { x, y, width, face, size, .. } => {
                let (ascent, descent) = face.metrics();
                (*x, y - ascent * size, x + width, y + descent * size)
            }
            Self::Rule { x, y, width, height, .. } | Self::Fill { x, y, width, height, .. } | Self::Path { x, y, width, height, .. } => (*x, *y, x + width, y + height),
            Self::Line { x1, y1, x2, y2, .. } => (x1.min(*x2), y1.min(*y2), x1.max(*x2), y1.max(*y2)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MathBox {
    pub width: f64,
    pub height: f64,
    pub depth: f64,
    pub items: Vec<Item>,
}

pub trait Measure {
    fn width(&self, text: &str, face: Face) -> f64;
}

pub const CLASSES: &[&str] = &[
    "angl",
    "clap",
    "colorbox",
    "katex-newline",
    "katex-smash",
    "accent-body",
    "accent-full",
    "amsrm",
    "anglpad",
    "arraycolsep",
    "boldsymbol",
    "boxpad",
    "brace-center",
    "brace-left",
    "brace-right",
    "cancel-lap",
    "cancel-pad",
    "delimsizinginner",
    "col-align-c",
    "col-align-l",
    "col-align-r",
    "delim-size1",
    "delim-size4",
    "delimcenter",
    "delimsizing",
    "fbox",
    "fcolorbox",
    "frac-line",
    "halfarrow-left",
    "halfarrow-right",
    "hide-tail",
    "katex",
    "katex-accent",
    "katex-base",
    "katex-display",
    "katex-error",
    "katex-fix",
    "katex-hdashline",
    "katex-hline",
    "katex-html",
    "katex-inner",
    "katex-overlay",
    "katex-root",
    "katex-rule",
    "katex-sizing",
    "katex-sout",
    "katex-stretchy",
    "katex-strut",
    "katex-thinbox",
    "katex-vbox",
    "large-op",
    "llap",
    "mathbb",
    "mathbf",
    "mathboldfrak",
    "mathboldsf",
    "mathcal",
    "mathfrak",
    "mathit",
    "mathitsf",
    "mathnormal",
    "mathrm",
    "mathscr",
    "mathsf",
    "mathsfit",
    "mathtt",
    "mfrac",
    "mover",
    "mspace",
    "msupsub",
    "mult",
    "munder",
    "nulldelimiter",
    "op-limits",
    "op-symbol",
    "overline-line",
    "pstrut",
    "rlap",
    "small-op",
    "sqrt",
    "svg-align",
    "textbb",
    "textbf",
    "textboldfrak",
    "textboldsf",
    "textfrak",
    "textit",
    "textitsf",
    "textrm",
    "textscr",
    "textsf",
    "texttt",
    "underline-line",
    "vertical-separator",
    "vlist",
    "vlist-r",
    "vlist-s",
    "vlist-t",
    "vlist-t2",
    "x-arrow",
    "x-arrow-pad",
];

pub const UNSTYLED_CLASSES: &[&str] =
    &["allowbreak", "katex-overline", "katex-underline", "mbin", "mclose", "minner", "mop", "mopen", "mord", "mpunct", "mrel", "mtable", "mtight", "nobreak", "text"];

pub const STYLES: &[&str] = &[
    "height",
    "verticalAlign",
    "top",
    "bottom",
    "left",
    "width",
    "minWidth",
    "margin",
    "marginLeft",
    "marginRight",
    "paddingLeft",
    "paddingRight",
    "borderWidth",
    "borderStyle",
    "borderTopWidth",
    "borderRightWidth",
    "borderBottomWidth",
    "borderLeftWidth",
    "borderTopStyle",
    "borderRightStyle",
    "borderBottomStyle",
    "borderLeftStyle",
    "borderColor",
    "backgroundColor",
    "position",
    "color",
];

pub fn knows_class(class: &str) -> bool {
    let sized = |prefix: &str| class.strip_prefix(prefix).and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| (1..=SIZES.len()).contains(&n));
    CLASSES.contains(&class) || UNSTYLED_CLASSES.contains(&class) || sized("size") || sized("reset-size")
}

pub fn knows_style(key: &str) -> bool {
    STYLES.contains(&key)
}

pub const SIZES: [f64; 11] = [0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.2, 1.44, 1.728, 2.074, 2.488];
const LINE_HEIGHT: f64 = 1.2;
const DEFAULT_PX: f64 = 1.0 / 16.0;

fn pixel(px: f64) -> f64 {
    if px.is_finite() && px > 0.0 { px } else { DEFAULT_PX }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Len {
    Em(f64),
    Percent(f64),
}

#[derive(Clone)]
struct Ctx {
    size: f64,
    face: Face,
    align: Align,
    color: Option<String>,
    block: Option<f64>,
    positioned: Option<f64>,
    parent: Vec<String>,
    grandparent: Vec<String>,
    delim_mult: bool,
}

#[derive(Debug, Clone, Default)]
struct Atom {
    width: f64,
    ascent: f64,
    descent: f64,
    items: Vec<Item>,
    flow: bool,
    bare: bool,
    floating: Vec<usize>,
}

impl Atom {
    fn shift(&mut self, dx: f64, dy: f64) {
        for (i, item) in self.items.iter_mut().enumerate() {
            item.shift(dx, if self.floating.contains(&i) { 0.0 } else { dy });
        }
    }

    fn absorb(&mut self, other: &mut Self) {
        let base = self.items.len();
        self.floating.extend(other.floating.drain(..).map(|i| i + base));
        self.items.append(&mut other.items);
    }

    fn settle(&mut self) {
        let top = -self.ascent;
        for i in std::mem::take(&mut self.floating) {
            if let Some(item) = self.items.get_mut(i) {
                item.shift(0.0, top);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Display {
    Inline,
    InlineBlock,
    Block,
    Table,
    Absolute,
    Svg,
    Column,
    Row,
}

fn has(node: &MathNode, class: &str) -> bool {
    node.classes.iter().any(|c| c == class)
}

fn has_in(classes: &[String], class: &str) -> bool {
    classes.iter().any(|c| c == class)
}

fn declared(node: &MathNode, key: &str) -> Option<String> {
    node.attributes.get("style")?.split(';').find_map(|d| d.split_once(':').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_owned())).filter(|v| !v.is_empty())
}

fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

const INLINE_BLOCKS: [&str; 12] = [
    "katex-base",
    "katex-strut",
    "frac-line",
    "mspace",
    "nulldelimiter",
    "katex-rule",
    "overline-line",
    "underline-line",
    "katex-hline",
    "katex-hdashline",
    "vertical-separator",
    "arraycolsep",
];

const FULL_WIDTH: [&str; 7] = ["frac-line", "overline-line", "underline-line", "katex-hline", "katex-hdashline", "hide-tail", "katex-stretchy"];
const MIN_ONE_PX: [&str; 6] = ["frac-line", "overline-line", "underline-line", "katex-hline", "katex-hdashline", "katex-rule"];
const CLIPPED: [&str; 8] = ["pstrut", "hide-tail", "katex-stretchy", "halfarrow-left", "halfarrow-right", "brace-left", "brace-center", "brace-right"];
const POSITIONED: [&str; 16] = [
    "katex-base",
    "katex",
    "hide-tail",
    "katex-stretchy",
    "halfarrow-left",
    "halfarrow-right",
    "brace-left",
    "brace-center",
    "brace-right",
    "op-symbol",
    "delimcenter",
    "accent-body",
    "llap",
    "rlap",
    "clap",
    "katex-rule",
];

type LineKey = (usize, usize, u64, Face, u8, Option<u64>, Option<u64>, Option<String>, bool, Vec<String>, Vec<String>);

struct Layouter<'a> {
    px: f64,
    measure: &'a dyn Measure,
    lines: RefCell<HashMap<LineKey, Atom>>,
}

pub fn layout(node: &MathNode, px: f64, measure: &dyn Measure) -> MathBox {
    let layouter = Layouter { px: pixel(px), measure, lines: RefCell::new(HashMap::new()) };
    let root = Ctx { size: 1.0, face: Face::MAIN, align: Align::Left, color: None, block: None, positioned: None, parent: Vec::new(), grandparent: Vec::new(), delim_mult: false };
    let (top, ctx) = layouter.descend(node, root);
    let ctx = if has(top, "katex-error") && !has(node, "katex") { Ctx { face: Face { family: Family::Text, ..ctx.face }, ..ctx } } else { ctx };
    let lines: Vec<Atom> = top
        .children
        .split(|c| has(c, "katex-newline"))
        .map(|group| {
            let mut line = layouter.line(group, &ctx);
            line.settle();
            line
        })
        .collect();
    let width = lines.iter().map(|l| l.width).fold(0.0, f64::max);
    let mut out = MathBox { width, ..MathBox::default() };
    let mut baseline = 0.0;
    for (i, mut line) in lines.into_iter().enumerate() {
        if i == 0 {
            out.height = line.ascent;
        } else {
            baseline += out.depth + line.ascent;
        }
        let x = if ctx.align == Align::Center { (width - line.width) / 2.0 } else { 0.0 };
        line.shift(x, baseline);
        out.depth = line.descent;
        out.items.append(&mut line.items);
    }
    out.depth += baseline;
    out
}

impl Layouter<'_> {
    fn descend<'n>(&self, node: &'n MathNode, ctx: Ctx) -> (&'n MathNode, Ctx) {
        let mut node = node;
        let mut ctx = self.enter(node, &ctx);
        loop {
            if has(node, "katex-html") || node.kind != NodeKind::Span {
                return (node, ctx);
            }
            let Some(next) = node.children.iter().find(|c| has(c, "katex") || has(c, "katex-html")) else {
                return (node, ctx);
            };
            ctx = self.enter(next, &ctx);
            node = next;
        }
    }

    fn length(&self, value: &str, size: f64) -> Option<Len> {
        let value = value.trim();
        if let Some(v) = value.strip_suffix("em") {
            return number(v).map(|v| Len::Em(v * size));
        }
        if let Some(v) = value.strip_suffix("px") {
            return number(v).map(|v| Len::Em(v * self.px));
        }
        if let Some(v) = value.strip_suffix('%') {
            return number(v).map(|v| Len::Percent(v / 100.0));
        }
        number(value).map(|v| Len::Em(v * size))
    }

    fn style_len(&self, node: &MathNode, key: &str, ctx: &Ctx) -> Option<Len> {
        node.style.get(key).and_then(|v| self.length(v, ctx.size))
    }

    fn style_em(&self, node: &MathNode, key: &str, ctx: &Ctx, of: Option<f64>) -> f64 {
        match self.style_len(node, key, ctx) {
            Some(Len::Em(v)) => v,
            Some(Len::Percent(p)) => of.map_or(0.0, |w| w * p),
            None => 0.0,
        }
    }

    fn enter(&self, node: &MathNode, ctx: &Ctx) -> Ctx {
        let mut next = ctx.clone();
        next.grandparent = std::mem::take(&mut next.parent);
        next.parent = node.classes.clone();
        let mut face = ctx.face;
        for class in &node.classes {
            match class.as_str() {
                "textbf" => face.bold = true,
                "textit" => face.italic = true,
                "textrm" => face.family = Family::Main,
                "texttt" | "mathtt" => face.family = Family::Typewriter,
                "mathnormal" => face = Face { family: Family::Math, italic: true, ..face },
                "mathit" => face = Face { family: Family::Main, italic: true, ..face },
                "mathrm" => face.italic = false,
                "mathbf" => face = Face { family: Family::Main, bold: true, ..face },
                "boldsymbol" => face = Face { family: Family::Math, bold: true, italic: true },
                "amsrm" | "mathbb" | "textbb" => face.family = Family::Ams,
                "mathcal" => face.family = Family::Caligraphic,
                "mathfrak" | "textfrak" => face.family = Family::Fraktur,
                "mathboldfrak" | "textboldfrak" => face = Face { family: Family::Fraktur, bold: true, ..face },
                "mathscr" | "textscr" => face.family = Family::Script,
                "mathsf" | "textsf" => face.family = Family::SansSerif,
                "mathboldsf" | "textboldsf" => face = Face { family: Family::SansSerif, bold: true, ..face },
                "mathsfit" | "mathitsf" | "textitsf" => face = Face { family: Family::SansSerif, italic: true, ..face },
                _ => {}
            }
        }
        if has(node, "delimsizing") {
            for (class, family) in [("size1", Family::Size1), ("size2", Family::Size2), ("size3", Family::Size3), ("size4", Family::Size4)] {
                if has(node, class) {
                    face.family = family;
                }
            }
            next.delim_mult = has(node, "mult");
        }
        if ctx.delim_mult && node.kind == NodeKind::Span {
            if has_in(&ctx.parent, "delim-size1") {
                face.family = Family::Size1;
            }
            if has_in(&ctx.parent, "delim-size4") {
                face.family = Family::Size4;
            }
        }
        if has(node, "op-symbol") {
            if has(node, "small-op") {
                face.family = Family::Size1;
            }
            if has(node, "large-op") {
                face.family = Family::Size2;
            }
        }
        next.face = face;
        if has(node, "katex-sizing") {
            let index =
                |prefix: &str| node.classes.iter().find_map(|c| c.strip_prefix(prefix).and_then(|n| n.parse::<usize>().ok())).and_then(|n| SIZES.get(n.wrapping_sub(1)).copied());
            if let (Some(from), Some(to)) = (index("reset-size"), index("size")) {
                next.size = ctx.size * to / from;
            }
        }
        if has(node, "vlist-s") {
            next.size = self.px;
        }
        for (class, align) in [
            ("msupsub", Align::Left),
            ("svg-align", Align::Left),
            ("x-arrow", Align::Center),
            ("mover", Align::Center),
            ("munder", Align::Center),
            ("katex-display", Align::Center),
        ] {
            if has(node, class) {
                next.align = align;
            }
        }
        if has(node, "vlist-t") {
            for (class, align) in
                [("op-limits", Align::Center), ("katex-accent", Align::Center), ("col-align-c", Align::Center), ("col-align-l", Align::Left), ("col-align-r", Align::Right)]
            {
                if has_in(&ctx.parent, class) {
                    next.align = align;
                }
            }
        }
        if node.kind == NodeKind::Span && has_in(&ctx.grandparent, "mfrac") {
            next.align = Align::Center;
        }
        if let Some(color) = node.style.get("color").cloned().or_else(|| declared(node, "color")) {
            next.color = Some(color);
        }
        next
    }

    fn display(&self, node: &MathNode, ctx: &Ctx) -> Display {
        match node.kind {
            NodeKind::Svg => return Display::Svg,
            NodeKind::Symbol | NodeKind::Path | NodeKind::Line | NodeKind::Img => return Display::Inline,
            _ => {}
        }
        if node.style.get("position").is_some_and(|p| p == "absolute") {
            return Display::Absolute;
        }
        if ["halfarrow-left", "halfarrow-right", "brace-left", "brace-center", "brace-right"].iter().any(|c| has(node, c)) {
            return Display::Absolute;
        }
        if has(node, "katex-inner") && ["llap", "rlap", "clap"].iter().any(|c| has_in(&ctx.parent, c)) {
            return Display::Absolute;
        }
        if has(node, "vlist-t") {
            return Display::Table;
        }
        if has(node, "katex-vbox") {
            return Display::Column;
        }
        if has(node, "katex-thinbox") {
            return Display::Row;
        }
        if ["katex-display", "katex-overlay", "katex-stretchy", "katex-newline"].iter().any(|c| has(node, c)) {
            return Display::Block;
        }
        if has_in(&ctx.parent, "vlist") {
            return Display::Block;
        }
        if INLINE_BLOCKS.iter().any(|c| has(node, c)) || has_in(&ctx.grandparent, "vlist") {
            return Display::InlineBlock;
        }
        if has(node, "katex-fix") && ["llap", "rlap", "clap"].iter().any(|c| has_in(&ctx.parent, c)) {
            return Display::InlineBlock;
        }
        Display::Inline
    }

    fn strut(&self, ctx: &Ctx) -> (f64, f64) {
        strut(ctx.face, ctx.size, self.px)
    }

    fn line(&self, children: &[MathNode], ctx: &Ctx) -> Atom {
        let key: LineKey = (
            children.as_ptr() as usize,
            children.len(),
            ctx.size.to_bits(),
            ctx.face,
            ctx.align as u8,
            ctx.block.map(f64::to_bits),
            ctx.positioned.map(f64::to_bits),
            ctx.color.clone(),
            ctx.delim_mult,
            ctx.parent.clone(),
            ctx.grandparent.clone(),
        );
        if let Some(found) = self.lines.borrow().get(&key) {
            return found.clone();
        }
        let line = self.lay_line(children, ctx);
        self.lines.borrow_mut().insert(key, line.clone());
        line
    }

    fn lay_line(&self, children: &[MathNode], ctx: &Ctx) -> Atom {
        let mut line = Atom::default();
        let mut pending = Vec::new();
        let mut after_bare = false;
        for child in children {
            let child_ctx = self.enter(child, ctx);
            match self.display(child, ctx) {
                Display::Absolute | Display::Svg => {
                    pending.push((child, child_ctx, line.width));
                    after_bare = false;
                }
                display => {
                    let mut atom = self.atom(child, &child_ctx, display);
                    atom.shift(line.width, 0.0);
                    line.width += atom.width;
                    line.ascent = line.ascent.max(atom.ascent);
                    line.descent = line.descent.max(atom.descent);
                    line.flow |= atom.flow;
                    let merged = after_bare && atom.bare && atom.floating.is_empty() && merge_glyphs(&mut line.items, &atom.items);
                    if !merged {
                        line.absorb(&mut atom);
                    }
                    after_bare = atom.bare;
                }
            }
        }
        if line.flow {
            let (ascent, descent) = self.strut(ctx);
            line.ascent = line.ascent.max(ascent);
            line.descent = line.descent.max(descent);
        }
        for (child, child_ctx, x) in pending {
            let mut atom = self.absolute(child, &child_ctx, ctx);
            atom.shift(x, 0.0);
            line.absorb(&mut atom);
        }
        line
    }

    fn atom(&self, node: &MathNode, ctx: &Ctx, display: Display) -> Atom {
        match display {
            Display::Table => self.table(node, ctx),
            Display::InlineBlock | Display::Block => self.inline_block(node, ctx, display == Display::Block),
            Display::Column | Display::Row => self.flex(node, ctx, display == Display::Column),
            _ if node.kind == NodeKind::Symbol => self.symbol(node, ctx),
            _ => self.inline(node, ctx),
        }
    }

    fn sides(&self, node: &MathNode, ctx: &Ctx) -> Sides {
        let of = ctx.block;
        let mut s = Sides {
            margin_left: self.style_em(node, "marginLeft", ctx, of),
            margin_right: self.style_em(node, "marginRight", ctx, of),
            pad_left: self.style_em(node, "paddingLeft", ctx, of),
            pad_right: self.style_em(node, "paddingRight", ctx, of),
            ..Sides::default()
        };
        if let Some(margin) = node.style.get("margin") {
            let parts: Vec<f64> = margin
                .split_whitespace()
                .map(|v| match self.length(v, ctx.size) {
                    Some(Len::Em(e)) => e,
                    _ => 0.0,
                })
                .collect();
            let right = parts.get(1).or_else(|| parts.first()).copied().unwrap_or(0.0);
            let left = parts.get(3).or_else(|| parts.get(1)).or_else(|| parts.first()).copied().unwrap_or(0.0);
            if !node.style.contains_key("marginLeft") {
                s.margin_left = left;
            }
            if !node.style.contains_key("marginRight") {
                s.margin_right = right;
            }
        }
        let pad = |class: &str, left: f64, right: f64, s: &mut Sides| {
            if has(node, class) {
                s.pad_left = s.pad_left.max(left * ctx.size);
                s.pad_right = s.pad_right.max(right * ctx.size);
            }
        };
        pad("boxpad", 0.3, 0.3, &mut s);
        pad("x-arrow-pad", 0.5, 0.5, &mut s);
        pad("cancel-pad", 0.2, 0.2, &mut s);
        pad("anglpad", 0.03889, 0.03889, &mut s);
        if has(node, "cancel-lap") {
            s.margin_left -= 0.2 * ctx.size;
            s.margin_right -= 0.2 * ctx.size;
        }
        if has(node, "vlist-t2") {
            s.margin_right -= 2.0 * self.px;
        }
        if has(node, "katex-root") && has_in(&ctx.grandparent, "sqrt") {
            s.margin_left += 0.2777777778 * ctx.size;
            s.margin_right -= 0.5555555556 * ctx.size;
        }
        if has(node, "fbox") || has(node, "fcolorbox") {
            let b = 0.04 * ctx.size;
            s.border = [b; 4];
        }
        if let Some(Len::Em(b)) = node.style.get("borderWidth").and_then(|v| self.length(v, ctx.size)) {
            s.border = [b; 4];
        }
        for (key, side) in [("borderTopWidth", 0), ("borderRightWidth", 1), ("borderBottomWidth", 2), ("borderLeftWidth", 3)] {
            if let Some(Len::Em(b)) = self.style_len(node, key, ctx) {
                s.border[side] = b;
            }
        }
        if has(node, "katex-sout") {
            s.border[2] = 0.08 * ctx.size;
        }
        if has(node, "angl") {
            s.border[0] = 0.049 * ctx.size;
            s.border[1] = 0.049 * ctx.size;
            s.margin_right += 0.03889 * ctx.size;
        }
        let dashed = |v: Option<&String>| v.is_some_and(|v| v == "dashed");
        let all = dashed(node.style.get("borderStyle"));
        for (key, side) in [("borderTopStyle", 0), ("borderRightStyle", 1), ("borderBottomStyle", 2), ("borderLeftStyle", 3)] {
            s.dashed[side] = all || dashed(node.style.get(key));
        }
        if has(node, "katex-hdashline") {
            s.dashed[2] = true;
        }
        for b in &mut s.border {
            *b = self.border(*b);
        }
        s
    }

    fn border(&self, width: f64) -> f64 {
        if width <= 0.0 { 0.0 } else { (width / self.px).floor().max(1.0) * self.px }
    }

    fn inline(&self, node: &MathNode, ctx: &Ctx) -> Atom {
        let sides = self.sides(node, ctx);
        let mut atom = self.line(&node.children, ctx);
        let left = sides.margin_left + sides.border[3] + sides.pad_left;
        atom.shift(left, 0.0);
        atom.width += left + sides.pad_right + sides.border[1] + sides.margin_right;
        if has(node, "llap") || has(node, "rlap") || has(node, "clap") {
            atom.width = 0.0;
        }
        if has(node, "katex-smash") {
            atom.ascent = 0.0;
            atom.descent = 0.0;
        }
        self.relative(node, ctx, &mut atom);
        if let Some(Len::Em(raise)) = self.style_len(node, "verticalAlign", ctx) {
            atom.shift(0.0, -raise);
            atom.ascent += raise;
            atom.descent -= raise;
        }
        atom
    }

    fn relative(&self, node: &MathNode, ctx: &Ctx, atom: &mut Atom) {
        if node.style.get("position").is_some_and(|p| p == "absolute") {
            return;
        }
        let top = self.style_em(node, "top", ctx, None);
        let bottom = self.style_em(node, "bottom", ctx, None);
        let left = self.style_em(node, "left", ctx, ctx.positioned);
        let dy = if node.style.contains_key("top") { top } else { -bottom };
        atom.shift(left, dy);
    }

    fn symbol(&self, node: &MathNode, ctx: &Ctx) -> Atom {
        let text = node.text.clone().unwrap_or_default();
        let single = text.chars().count() == 1;
        let width = match node.width {
            Some(w) if single && w > 0.0 && !ctx.face.drawn_bolder_than_katex_measures() => w * ctx.size,
            _ if text.is_empty() || text.chars().all(|c| c == '\u{200b}') => 0.0,
            _ => {
                let measured = self.measure.width(&text, ctx.face);
                if measured.is_finite() && measured > 0.0 { measured * ctx.size } else { 0.0 }
            }
        };
        let bare = node.classes.is_empty() && node.style.is_empty() && node.italic.is_none_or(|i| i <= 0.0);
        let italic = node.italic.filter(|i| *i > 0.0).map_or(0.0, |i| i * ctx.size);
        let sides = self.sides(node, ctx);
        let (ascent, descent) = self.strut(ctx);
        let x = sides.margin_left;
        let mut atom = Atom {
            width: x + width + italic + sides.margin_right,
            ascent,
            descent,
            items: if text.is_empty() { Vec::new() } else { vec![Item::Glyphs { x, y: 0.0, width, text, face: ctx.face, size: ctx.size, color: ctx.color.clone() }] },
            flow: true,
            bare,
            floating: Vec::new(),
        };
        self.relative(node, ctx, &mut atom);
        atom
    }

    fn content_width(&self, node: &MathNode, ctx: &Ctx, block: bool) -> Option<f64> {
        match self.style_len(node, "width", ctx) {
            Some(Len::Em(w)) => Some(w),
            Some(Len::Percent(p)) => ctx.block.map(|w| w * p),
            None if FULL_WIDTH.iter().any(|c| has(node, c)) || block => ctx.block,
            None if has(node, "nulldelimiter") => Some(0.12 * ctx.size),
            None if has(node, "accent-body") && !has(node, "accent-full") => Some(0.0),
            None => None,
        }
    }

    fn inline_block(&self, node: &MathNode, ctx: &Ctx, block: bool) -> Atom {
        let sides = self.sides(node, ctx);
        let mut min_width = self.style_em(node, "minWidth", ctx, ctx.block);
        if has(node, "vertical-separator") {
            min_width = min_width.max(self.px);
        }
        let inner = |width: Option<f64>| {
            let mut c = ctx.clone();
            c.block = width;
            if POSITIONED.iter().any(|p| has(node, p)) || node.style.get("position").is_some_and(|p| p == "relative") {
                c.positioned = width.map(|w| w + sides.pad_left + sides.pad_right);
            }
            c
        };
        let border_box = ["fbox", "fcolorbox", "angl"].iter().any(|c| has(node, c));
        let outside = sides.border[1] + sides.border[3] + sides.pad_left + sides.pad_right;
        let width = match self.content_width(node, ctx, block) {
            Some(w) if border_box => (w.max(min_width) - outside).max(0.0),
            Some(w) => w.max(min_width),
            None => self.line(&node.children, &inner(None)).width.max(min_width),
        };
        let content = inner(Some(width));
        let mut line = self.line(&node.children, &content);
        line.settle();
        let mut height = match self.style_len(node, "height", ctx) {
            Some(Len::Em(h)) if border_box => (h - sides.border[0] - sides.border[2]).max(0.0),
            Some(Len::Em(h)) => h,
            _ if line.flow => line.ascent + line.descent,
            _ => 0.0,
        };
        if MIN_ONE_PX.iter().any(|c| has(node, c)) {
            height = height.max(self.px);
        }
        let top = sides.border[0];
        let bottom = sides.border[2];
        let total = height + top + bottom;
        let clipped = CLIPPED.iter().any(|c| has(node, c));
        let ascent = if line.flow && !clipped { top + line.ascent } else { total };
        let shift = match content.align {
            Align::Left => 0.0,
            Align::Center => (width - line.width) / 2.0,
            Align::Right => width - line.width,
        };
        let left = sides.margin_left + sides.border[3] + sides.pad_left;
        let baseline = -ascent + top + line.ascent;
        line.shift(left + shift.max(0.0), baseline);
        let mut items = line.items;
        let box_left = sides.margin_left;
        let box_width = sides.border[3] + sides.pad_left + width + sides.pad_right + sides.border[1];
        let color = node.style.get("borderColor").cloned().or_else(|| ctx.color.clone());
        let d = sides.dashed;
        let rules = [
            (sides.border[0], Item::Rule { x: box_left, y: -ascent, width: box_width, height: sides.border[0], dashed: d[0], color: color.clone() }),
            (sides.border[2], Item::Rule { x: box_left, y: -ascent + total - sides.border[2], width: box_width, height: sides.border[2], dashed: d[2], color: color.clone() }),
            (sides.border[3], Item::Rule { x: box_left, y: -ascent, width: sides.border[3], height: total, dashed: d[3], color: color.clone() }),
            (sides.border[1], Item::Rule { x: box_left + box_width - sides.border[1], y: -ascent, width: sides.border[1], height: total, dashed: d[1], color }),
        ];
        if let Some(fill) = node.style.get("backgroundColor") {
            items.insert(0, Item::Fill { x: box_left, y: -ascent, width: box_width, height: total, color: fill.clone() });
        }
        items.extend(rules.into_iter().filter(|(b, _)| *b > 0.0).map(|(_, r)| r));
        let mut atom = Atom { width: box_left + box_width + sides.margin_right, ascent, descent: total - ascent, items, flow: true, bare: false, floating: Vec::new() };
        for child in node.children.iter().filter(|c| c.kind == NodeKind::Svg) {
            let svg_ctx = self.enter(child, &content);
            let positioned = if POSITIONED.iter().any(|p| has(node, p)) { Some(width + sides.pad_left + sides.pad_right) } else { ctx.positioned };
            atom.items.extend(self.svg(child, &svg_ctx, left, -atom.ascent + top, positioned.unwrap_or(width), height));
        }
        if let Some(Len::Em(raise)) = self.style_len(node, "verticalAlign", ctx) {
            atom.shift(0.0, -raise);
            atom.ascent += raise;
            atom.descent -= raise;
        }
        self.relative(node, ctx, &mut atom);
        atom
    }

    fn absolute(&self, node: &MathNode, ctx: &Ctx, parent: &Ctx) -> Atom {
        if node.kind == NodeKind::Svg {
            return Atom::default();
        }
        let of = parent.positioned.or(parent.block);
        let width = match self.style_len(node, "width", ctx) {
            Some(Len::Em(w)) => Some(w),
            Some(Len::Percent(p)) => of.map(|w| w * p),
            None => ["halfarrow-left", "halfarrow-right"].iter().any(|c| has(node, c)).then(|| of.map(|w| w * 0.502)).flatten().or_else(|| {
                if has(node, "brace-left") || has(node, "brace-right") {
                    of.map(|w| w * 0.251)
                } else if has(node, "brace-center") {
                    of.map(|w| w * 0.5)
                } else {
                    None
                }
            }),
        };
        let mut c = ctx.clone();
        c.block = width;
        c.positioned = width;
        let mut line = self.line(&node.children, &c);
        line.settle();
        let w = width.unwrap_or(line.width);
        let height = match self.style_len(node, "height", ctx) {
            Some(Len::Em(h)) => h,
            _ => line.ascent + line.descent,
        };
        let x = if has(node, "halfarrow-right") || has(node, "brace-right") {
            of.map_or(0.0, |o| o - w)
        } else if has(node, "brace-center") {
            of.map_or(0.0, |o| o * 0.25)
        } else if has(node, "katex-inner") && has_in(&parent.parent, "llap") {
            -w
        } else if has(node, "katex-inner") && has_in(&parent.parent, "clap") {
            -w / 2.0
        } else {
            0.0
        };
        let mut items = std::mem::take(&mut line.items);
        let baseline = if has(node, "katex-inner") { self.strut(&c).0 } else { line.ascent };
        for item in &mut items {
            item.shift(0.0, baseline);
        }
        for child in node.children.iter().filter(|c| c.kind == NodeKind::Svg) {
            let svg_ctx = self.enter(child, &c);
            items.extend(self.svg(child, &svg_ctx, 0.0, 0.0, w, height));
        }
        let inner = has(node, "katex-inner");
        let floating = if inner { (0..items.len()).collect() } else { Vec::new() };
        let mut atom = Atom { items, floating, ..Atom::default() };
        atom.shift(x, 0.0);
        atom
    }

    fn svg(&self, node: &MathNode, ctx: &Ctx, x: f64, y: f64, width: f64, height: f64) -> Vec<Item> {
        let attr = |k: &str| node.attributes.get(k).cloned();
        let inline = |key: &str| {
            node.attributes.get("style").and_then(|style| {
                style.split(';').find_map(|d| {
                    d.split_once(':').filter(|(k, _)| k.trim() == key).and_then(|(_, v)| match self.length(v, ctx.size) {
                        Some(Len::Em(v)) => Some(v),
                        _ => None,
                    })
                })
            })
        };
        let width = inline("width").unwrap_or(width);
        let height = inline("height").unwrap_or(height);
        let mut out = Vec::new();
        for child in &node.children {
            match child.kind {
                NodeKind::Path => out.push(Item::Path {
                    x,
                    y,
                    width,
                    height,
                    view_box: attr("viewBox"),
                    aspect: attr("preserveAspectRatio"),
                    path_name: child.path_name.clone(),
                    alternate: child.alternate.clone(),
                    data: child.data.clone(),
                    color: ctx.color.clone(),
                }),
                NodeKind::Line => {
                    let at = |k: &str, whole: f64| match child.attributes.get(k).and_then(|v| self.length(v, ctx.size)) {
                        Some(Len::Percent(p)) => p * whole,
                        Some(Len::Em(v)) => v,
                        None => 0.0,
                    };
                    let thickness = match child.attributes.get("stroke-width").and_then(|v| self.length(v, ctx.size)) {
                        Some(Len::Em(v)) => v,
                        _ => self.px,
                    };
                    out.push(Item::Line {
                        x1: x + at("x1", width),
                        y1: y + at("y1", height),
                        x2: x + at("x2", width),
                        y2: y + at("y2", height),
                        thickness,
                        color: ctx.color.clone(),
                    });
                }
                _ => {}
            }
        }
        out
    }

    fn flex(&self, node: &MathNode, ctx: &Ctx, column: bool) -> Atom {
        let mut atom = Atom { flow: true, ..Atom::default() };
        let mut y = 0.0;
        let mut first: Option<f64> = None;
        for child in &node.children {
            let child_ctx = self.enter(child, ctx);
            let display = match self.display(child, ctx) {
                Display::Inline => Display::InlineBlock,
                d => d,
            };
            let mut a = self.atom(child, &child_ctx, display);
            if column {
                let baseline = y + a.ascent;
                first.get_or_insert(baseline);
                a.shift(0.0, baseline);
                atom.width = atom.width.max(a.width);
                y += a.ascent + a.descent;
            } else {
                a.shift(atom.width, 0.0);
                atom.width += a.width;
                atom.ascent = atom.ascent.max(a.ascent);
                atom.descent = atom.descent.max(a.descent);
            }
            atom.items.append(&mut a.items);
        }
        if column {
            let baseline = first.unwrap_or(0.0);
            atom.shift(0.0, -baseline);
            atom.ascent = baseline;
            atom.descent = y - baseline;
        } else {
            atom.width = 0.0;
        }
        atom
    }

    fn table(&self, node: &MathNode, ctx: &Ctx) -> Atom {
        let sides = self.sides(node, ctx);
        let rows: Vec<(&MathNode, Ctx)> = node.children.iter().map(|r| (r, self.enter(r, ctx))).collect();
        let mut columns: Vec<f64> = Vec::new();
        for (row, row_ctx) in &rows {
            for (i, cell) in row.children.iter().enumerate() {
                let cell_ctx = self.enter(cell, row_ctx);
                let w = self.cell_width(cell, &cell_ctx);
                if columns.len() <= i {
                    columns.push(0.0);
                }
                columns[i] = columns[i].max(w);
            }
        }
        let mut heights = Vec::new();
        for (row, row_ctx) in &rows {
            let mut h: f64 = 0.0;
            for cell in &row.children {
                let cell_ctx = self.enter(cell, row_ctx);
                h = h.max(self.cell_height(cell, &cell_ctx));
            }
            heights.push(h);
        }
        let ascent = heights.first().copied().unwrap_or(0.0);
        let mut atom = Atom { width: 0.0, ascent, descent: heights.iter().skip(1).sum(), items: Vec::new(), flow: true, bare: false, floating: Vec::new() };
        let mut row_top = 0.0;
        for ((row, row_ctx), h) in rows.iter().zip(&heights) {
            let row_bottom = row_top + h;
            let mut x = sides.margin_left;
            for (i, cell) in row.children.iter().enumerate() {
                let cell_ctx = self.enter(cell, row_ctx);
                let w = columns.get(i).copied().unwrap_or(0.0);
                let mut items = self.cell(cell, &cell_ctx, w, row_bottom - ascent);
                items.iter_mut().for_each(|it| it.shift(x, 0.0));
                atom.items.append(&mut items);
                x += w;
            }
            row_top = row_bottom;
        }
        atom.width = sides.margin_left + columns.iter().sum::<f64>() + sides.margin_right;
        self.relative(node, ctx, &mut atom);
        atom
    }

    fn cell_width(&self, cell: &MathNode, ctx: &Ctx) -> f64 {
        if has(cell, "vlist-s") {
            return 2.0 * self.px;
        }
        let mut w: f64 = 0.0;
        for block in &cell.children {
            let block_ctx = self.enter(block, ctx);
            let sides = self.sides(block, &block_ctx);
            let mut c = block_ctx.clone();
            c.block = None;
            w = w.max(self.line(&block.children, &c).width + sides.margin_left + sides.margin_right);
        }
        w.max(self.style_em(cell, "width", ctx, None)).max(self.style_em(cell, "minWidth", ctx, None))
    }

    fn cell_height(&self, cell: &MathNode, ctx: &Ctx) -> f64 {
        let style = self.style_em(cell, "height", ctx, None);
        if has(cell, "vlist-s") {
            return style.max(LINE_HEIGHT * ctx.size);
        }
        style
    }

    fn cell(&self, cell: &MathNode, ctx: &Ctx, width: f64, bottom: f64) -> Vec<Item> {
        let height = self.cell_height(cell, ctx);
        let top = bottom - height;
        if has(cell, "vlist-s") {
            let line = self.line(&cell.children, ctx);
            let shift = match ctx.align {
                Align::Left => 0.0,
                Align::Center => (width - line.width) / 2.0,
                Align::Right => width - line.width,
            }
            .max(0.0);
            let mut items = line.items;
            items.iter_mut().for_each(|i| i.shift(shift, top + line.ascent));
            return items;
        }
        let content: f64 = cell.children.iter().map(|b| self.style_em(b, "height", &self.enter(b, ctx), None)).sum();
        let top = bottom - content;
        let mut out = Vec::new();
        for block in &cell.children {
            let block_ctx = self.enter(block, ctx);
            let sides = self.sides(block, &block_ctx);
            let inner = width - sides.margin_left - sides.margin_right;
            let mut c = block_ctx.clone();
            c.block = Some(inner);
            c.positioned = Some(inner);
            let mut line = self.line(&block.children, &c);
            line.settle();
            let shift = match c.align {
                Align::Left => 0.0,
                Align::Center => (inner - line.width) / 2.0,
                Align::Right => inner - line.width,
            }
            .max(0.0);
            let mut atom = Atom { items: std::mem::take(&mut line.items), ..Atom::default() };
            atom.shift(sides.margin_left + shift, top + line.ascent);
            for child in block.children.iter().filter(|c| c.kind == NodeKind::Svg) {
                let svg_ctx = self.enter(child, &c);
                atom.items.extend(self.svg(child, &svg_ctx, sides.margin_left, top, inner, 0.0));
            }
            self.relative(block, &block_ctx, &mut atom);
            out.append(&mut atom.items);
        }
        out
    }
}

fn merge_glyphs(items: &mut [Item], next: &[Item]) -> bool {
    let (Some(Item::Glyphs { text, width, face, size, .. }), [Item::Glyphs { text: more, width: extra, face: next_face, size: next_size, .. }]) = (items.last_mut(), next) else {
        return false;
    };
    if face != next_face || size != next_size {
        return false;
    }
    text.push_str(more);
    *width += extra;
    true
}

pub fn strut(face: Face, size: f64, px: f64) -> (f64, f64) {
    let (ascent, descent) = face.metrics();
    let font_px = size / pixel(px);
    let px = pixel(px);
    let line = LINE_HEIGHT * font_px;
    let above = (ascent * font_px).round();
    let below = (descent * font_px).round();
    let up = above + ((line - above - below) / 2.0).floor();
    (up * px, (line - up) * px)
}

#[derive(Debug, Clone, Copy, Default)]
struct Sides {
    margin_left: f64,
    margin_right: f64,
    pad_left: f64,
    pad_right: f64,
    border: [f64; 4],
    dashed: [bool; 4],
}

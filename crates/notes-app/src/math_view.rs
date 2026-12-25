use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gpui_kit::{
    App, AppContext, Bounds, ContentMask, Element, ElementId, Font, FontStyle, FontWeight, Global, GlobalElementId, Hsla, InspectorElementId, LayoutId, Length, PathBuilder,
    Pixels, Point, SharedString, Style, TextAlign, TextRun, UnderlineStyle, Window, WindowTextSystem, fill, font, point, px, size,
};
use notes_core::markdown::{Block, BlockKind, Inline, InlineKind};
use notes_core::math_engine::{MathEngine, MathNode};
use notes_core::math_layout::{Face, Family, Item, MathBox, Measure, layout};
use notes_core::math_paths::{Segment, outline};

use crate::theme::{Color, HAIRLINE, HAIRLINE_GAP, Theme};

pub const MATH_SIZE: f32 = 1.1;
pub const INLINE_PAD: Pixels = HAIRLINE_GAP;
pub const DISPLAY_SPACE: f32 = 1.0;
pub const EMPTY_SIZE: f32 = 0.875;
pub const EMPTY_INLINE: &str = "Empty";
pub const EMPTY_DISPLAY: &str = "Empty formula";
pub const ERROR_UNDERLINE: Pixels = HAIRLINE;
const DANGER: &str = "var(--danger)";
const TRANSPARENT: &str = "transparent";
const ZERO_WIDTH: [char; 4] = ['\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}'];
const MEASURE_SIZE: f32 = 100.0;
const DASH: f32 = 3.0;

pub type Engine = Arc<dyn Fn(&str, bool) -> Result<Arc<MathNode>, String> + Send + Sync>;

#[derive(Debug, Clone)]
pub enum Formula {
    Waiting,
    Ready(Arc<MathNode>),
    Failed(String),
}

type Key = (String, bool);
type BoxKey = (Key, u32, SharedString);

pub const KEPT_FORMULAS: usize = 2_000;

pub struct Formulas {
    slots: RefCell<HashMap<Key, Formula>>,
    order: RefCell<VecDeque<Key>>,
    boxes: RefCell<HashMap<BoxKey, Rc<MathBox>>>,
    engine: Engine,
}

impl Default for Formulas {
    fn default() -> Self {
        Self::with_engine(Arc::new(|tex: &str, display: bool| MathEngine::shared().layout(tex, display)))
    }
}

pub fn source_of(tex: &str) -> &str {
    tex.trim()
}

impl Formulas {
    pub fn with_engine(engine: Engine) -> Self {
        Self { slots: RefCell::new(HashMap::new()), order: RefCell::new(VecDeque::new()), boxes: RefCell::new(HashMap::new()), engine }
    }

    pub fn formula(&self, tex: &str, display: bool) -> Option<Formula> {
        self.slots.borrow().get(&(source_of(tex).to_owned(), display)).cloned()
    }

    pub fn kept(&self) -> usize {
        self.slots.borrow().len()
    }

    fn keep(&self, key: Key) {
        let mut order = self.order.borrow_mut();
        order.push_back(key);
        while order.len() > KEPT_FORMULAS {
            let Some(old) = order.pop_front() else { break };
            self.slots.borrow_mut().remove(&old);
            self.boxes.borrow_mut().retain(|(k, _, _), _| *k != old);
        }
    }

    pub fn want_block(self: &Rc<Self>, block: &Block, window: &mut Window, cx: &mut App) {
        let mut found = Vec::new();
        block.walk(&mut |b| {
            if let BlockKind::MathBlock { latex } = &b.kind {
                found.push((latex.clone(), true));
            }
            collect(&b.inlines, &mut found);
        });
        for (tex, display) in found {
            self.want(&tex, display, window, cx);
        }
    }

    fn want(self: &Rc<Self>, tex: &str, display: bool, window: &mut Window, cx: &mut App) {
        let key = (source_of(tex).to_owned(), display);
        if key.0.is_empty() || self.slots.borrow().contains_key(&key) {
            return;
        }
        self.slots.borrow_mut().insert(key.clone(), Formula::Waiting);
        self.keep(key.clone());
        let engine = Arc::clone(&self.engine);
        let this: Weak<Self> = Rc::downgrade(self);
        let handle = window.window_handle();
        let (tex, display) = key.clone();
        cx.spawn(async move |cx| {
            let laid = cx.background_executor().spawn(async move { engine(&tex, display) }).await;
            let Some(this) = this.upgrade() else { return };
            let mut slots = this.slots.borrow_mut();
            let Some(slot) = slots.get_mut(&key) else { return };
            *slot = laid.map_or_else(Formula::Failed, Formula::Ready);
            drop(slots);
            let _ = cx.update_window(handle, |_, window, _| window.refresh());
        })
        .detach();
    }

    fn laid(&self, tex: &str, display: bool, tree: &MathNode, em: Pixels, family: &SharedString, measure: &dyn Measure) -> Rc<MathBox> {
        let key = ((source_of(tex).to_owned(), display), f32::from(em).to_bits(), family.clone());
        if let Some(found) = self.boxes.borrow().get(&key) {
            return Rc::clone(found);
        }
        let laid = Rc::new(layout(tree, 1.0 / f64::from(f32::from(em)), measure));
        self.boxes.borrow_mut().insert(key, Rc::clone(&laid));
        laid
    }
}

pub struct MathSource(pub Engine);

impl Global for MathSource {}

pub fn formulas_for(cx: &App) -> Formulas {
    match cx.try_global::<MathSource>() {
        Some(source) => Formulas::with_engine(Arc::clone(&source.0)),
        None => Formulas::default(),
    }
}

fn collect(inlines: &[Inline], out: &mut Vec<(String, bool)>) {
    for inline in inlines {
        if let InlineKind::Math { latex, display } = &inline.kind {
            out.push((latex.clone(), *display));
        }
        collect(&inline.children, out);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MathColors {
    pub text: Hsla,
    pub danger: Hsla,
    pub family: SharedString,
}

impl MathColors {
    pub fn of(theme: &Theme, family: &str) -> Self {
        Self { text: theme.fg.into(), danger: theme.danger.into(), family: SharedString::from(family.to_owned()) }
    }
}

const NAMED: [(&str, u32); 148] = [
    ("aliceblue", 0xf0f8ff),
    ("antiquewhite", 0xfaebd7),
    ("aqua", 0x00ffff),
    ("aquamarine", 0x7fffd4),
    ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc),
    ("bisque", 0xffe4c4),
    ("black", 0x000000),
    ("blanchedalmond", 0xffebcd),
    ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2),
    ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887),
    ("cadetblue", 0x5f9ea0),
    ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e),
    ("coral", 0xff7f50),
    ("cornflowerblue", 0x6495ed),
    ("cornsilk", 0xfff8dc),
    ("crimson", 0xdc143c),
    ("cyan", 0x00ffff),
    ("darkblue", 0x00008b),
    ("darkcyan", 0x008b8b),
    ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xa9a9a9),
    ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00),
    ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a),
    ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f),
    ("darkslategrey", 0x2f4f4f),
    ("darkturquoise", 0x00ced1),
    ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222),
    ("floralwhite", 0xfffaf0),
    ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff),
    ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff),
    ("gold", 0xffd700),
    ("goldenrod", 0xdaa520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xadff2f),
    ("grey", 0x808080),
    ("honeydew", 0xf0fff0),
    ("hotpink", 0xff69b4),
    ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082),
    ("ivory", 0xfffff0),
    ("khaki", 0xf0e68c),
    ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00),
    ("lemonchiffon", 0xfffacd),
    ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff),
    ("lightgoldenrodyellow", 0xfafad2),
    ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90),
    ("lightgrey", 0xd3d3d3),
    ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a),
    ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0),
    ("lime", 0x00ff00),
    ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6),
    ("magenta", 0xff00ff),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa),
    ("mediumblue", 0x0000cd),
    ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db),
    ("mediumseagreen", 0x3cb371),
    ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a),
    ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead),
    ("navy", 0x000080),
    ("oldlace", 0xfdf5e6),
    ("olive", 0x808000),
    ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500),
    ("orangered", 0xff4500),
    ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa),
    ("palegreen", 0x98fb98),
    ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5),
    ("peachpuff", 0xffdab9),
    ("peru", 0xcd853f),
    ("pink", 0xffc0cb),
    ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xff0000),
    ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1),
    ("saddlebrown", 0x8b4513),
    ("salmon", 0xfa8072),
    ("sandybrown", 0xf4a460),
    ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee),
    ("sienna", 0xa0522d),
    ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb),
    ("slateblue", 0x6a5acd),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f),
    ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c),
    ("teal", 0x008080),
    ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347),
    ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee),
    ("wheat", 0xf5deb3),
    ("white", 0xffffff),
    ("whitesmoke", 0xf5f5f5),
    ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

fn hex_digits(digits: &str) -> Option<Color> {
    let full: String = match digits.len() {
        3 | 4 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => digits.to_owned(),
        _ => return None,
    };
    let byte = |at: usize| full.get(at..at + 2).and_then(|h| u8::from_str_radix(h, 16).ok());
    let a = if full.len() == 8 { f32::from(byte(6)?) / 255.0 } else { 1.0 };
    Some(Color { r: byte(0)?, g: byte(2)?, b: byte(4)?, a })
}

fn rgb_function(text: &str) -> Option<Color> {
    let inner = text.strip_prefix("rgba(").or_else(|| text.strip_prefix("rgb("))?.strip_suffix(')')?;
    let parts: Vec<f32> = inner.split(',').map(|p| p.trim().parse::<f32>().ok()).collect::<Option<_>>()?;
    let channel = |v: f32| v.clamp(0.0, 255.0).round() as u8;
    match parts[..] {
        [r, g, b] => Some(Color { r: channel(r), g: channel(g), b: channel(b), a: 1.0 }),
        [r, g, b, a] => Some(Color { r: channel(r), g: channel(g), b: channel(b), a: a.clamp(0.0, 1.0) }),
        _ => None,
    }
}

pub fn css_color(text: Option<&str>, colors: &MathColors) -> Hsla {
    let Some(text) = text.map(|t| t.trim().to_ascii_lowercase()) else { return colors.text };
    if text == DANGER {
        return colors.danger;
    }
    if text == TRANSPARENT {
        return Hsla::transparent_black();
    }
    let found = match text.strip_prefix('#') {
        Some(digits) => hex_digits(digits),
        None => rgb_function(&text).or_else(|| NAMED.binary_search_by(|(name, _)| (*name).cmp(text.as_str())).ok().map(|at| Color::hex(NAMED[at].1))),
    };
    found.map_or(colors.text, Hsla::from)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    Text { text: SharedString, baseline: Point<Pixels>, font: Font, size: Pixels, color: Hsla, wavy: bool },
    Quad { bounds: Bounds<Pixels>, color: Hsla },
    Stroke { from: Point<Pixels>, to: Point<Pixels>, width: Pixels, color: Hsla, dashed: bool },
    Outline { segments: Vec<Segment>, clip: Bounds<Pixels>, color: Hsla },
}

pub fn face_font(face: Face, family: &SharedString) -> Font {
    let name = if face.family == Family::Text { family.clone() } else { SharedString::from(face.family.name()) };
    Font { weight: if face.bold { FontWeight::BOLD } else { FontWeight::NORMAL }, style: if face.italic { FontStyle::Italic } else { FontStyle::Normal }, ..font(name) }
}

fn scaled(at: Point<Pixels>, em: Pixels, x: f64, y: f64) -> Point<Pixels> {
    point(at.x + em * x as f32, at.y + em * y as f32)
}

pub fn marks(laid: &MathBox, at: Point<Pixels>, em: Pixels, colors: &MathColors) -> Vec<Mark> {
    let mut out = Vec::with_capacity(laid.items.len());
    for item in &laid.items {
        match item {
            Item::Glyphs { x, y, text, face, size: share, color, .. } => out.push(Mark::Text {
                text: SharedString::from(text.clone()),
                baseline: scaled(at, em, *x, *y),
                font: face_font(*face, &colors.family),
                size: em * *share as f32,
                color: css_color(color.as_deref(), colors),
                wavy: color.as_deref().is_some_and(|c| c.trim().eq_ignore_ascii_case(DANGER)),
            }),
            Item::Rule { x, y, width, height, dashed: false, color } => out.push(Mark::Quad {
                bounds: Bounds { origin: scaled(at, em, *x, *y), size: size(em * *width as f32, em * *height as f32) },
                color: css_color(color.as_deref(), colors),
            }),
            Item::Rule { x, y, width, height, dashed: true, color } => {
                let (from, to, thickness) =
                    if width >= height { ((*x, y + height / 2.0), (x + width, y + height / 2.0), *height) } else { ((x + width / 2.0, *y), (x + width / 2.0, y + height), *width) };
                out.push(Mark::Stroke {
                    from: scaled(at, em, from.0, from.1),
                    to: scaled(at, em, to.0, to.1),
                    width: em * thickness as f32,
                    color: css_color(color.as_deref(), colors),
                    dashed: true,
                });
            }
            Item::Fill { x, y, width, height, color } => out
                .push(Mark::Quad { bounds: Bounds { origin: scaled(at, em, *x, *y), size: size(em * *width as f32, em * *height as f32) }, color: css_color(Some(color), colors) }),
            Item::Line { x1, y1, x2, y2, thickness, color } => out.push(Mark::Stroke {
                from: scaled(at, em, *x1, *y1),
                to: scaled(at, em, *x2, *y2),
                width: em * *thickness as f32,
                color: css_color(color.as_deref(), colors),
                dashed: false,
            }),
            Item::Path { x, y, width, height, view_box, aspect, data: Some(data), color, .. } => {
                let em_px = f64::from(f32::from(em));
                let (ox, oy) = (f64::from(f32::from(at.x)) + x * em_px, f64::from(f32::from(at.y)) + y * em_px);
                let place = |px_: f64, py: f64| (ox + px_ * em_px, oy + py * em_px);
                let segments = outline(data, view_box.as_deref(), aspect.as_deref(), *width, *height, 1.0 / em_px)
                    .into_iter()
                    .map(|s| match s {
                        Segment::Move { x, y } => {
                            let (x, y) = place(x, y);
                            Segment::Move { x, y }
                        }
                        Segment::Line { x, y } => {
                            let (x, y) = place(x, y);
                            Segment::Line { x, y }
                        }
                        Segment::Quad { cx, cy, x, y } => {
                            let ((cx, cy), (x, y)) = (place(cx, cy), place(x, y));
                            Segment::Quad { cx, cy, x, y }
                        }
                        Segment::Cubic { c1x, c1y, c2x, c2y, x, y } => {
                            let ((c1x, c1y), (c2x, c2y), (x, y)) = (place(c1x, c1y), place(c2x, c2y), place(x, y));
                            Segment::Cubic { c1x, c1y, c2x, c2y, x, y }
                        }
                        Segment::Close => Segment::Close,
                    })
                    .collect();
                out.push(Mark::Outline {
                    segments,
                    clip: Bounds { origin: scaled(at, em, *x, *y), size: size(em * *width as f32, em * *height as f32) },
                    color: css_color(color.as_deref(), colors),
                });
            }
            Item::Path { data: None, .. } => {}
        }
    }
    out
}

fn pixel(x: f64, y: f64) -> Point<Pixels> {
    point(px(x as f32), px(y as f32))
}

fn paint_mark(mark: Mark, window: &mut Window, cx: &mut App) {
    match mark {
        Mark::Text { text, baseline, font, size: font_size, color, wavy } => {
            let shown: String = text.chars().filter(|c| !ZERO_WIDTH.contains(c)).collect();
            if shown.is_empty() || color.a == 0.0 {
                return;
            }
            let text = SharedString::from(shown);
            let underline = wavy.then_some(UnderlineStyle { thickness: ERROR_UNDERLINE, color: Some(color), wavy: true });
            let run = TextRun { len: text.len(), font, color, background_color: None, underline, strikethrough: None };
            let shaped = window.text_system().shape_line(text, font_size, &[run], None);
            let origin = point(baseline.x, baseline.y - shaped.ascent);
            let height = shaped.ascent + shaped.descent;
            let _ = shaped.paint(origin, height, TextAlign::Left, None, window, cx);
        }
        Mark::Quad { color, .. } | Mark::Stroke { color, .. } | Mark::Outline { color, .. } if color.a == 0.0 => {}
        Mark::Quad { bounds, color } => window.paint_quad(fill(bounds, color)),
        Mark::Stroke { from, to, width, color, dashed } => {
            let mut builder = PathBuilder::stroke(width);
            if dashed {
                builder = builder.dash_array(&[width * DASH, width * DASH]);
            }
            builder.move_to(from);
            builder.line_to(to);
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
        Mark::Outline { segments, clip, color } => {
            let mut builder = PathBuilder::fill();
            for segment in segments {
                match segment {
                    Segment::Move { x, y } => builder.move_to(pixel(x, y)),
                    Segment::Line { x, y } => builder.line_to(pixel(x, y)),
                    Segment::Quad { cx, cy, x, y } => builder.curve_to(pixel(x, y), pixel(cx, cy)),
                    Segment::Cubic { c1x, c1y, c2x, c2y, x, y } => builder.cubic_bezier_to(pixel(x, y), pixel(c1x, c1y), pixel(c2x, c2y)),
                    Segment::Close => builder.close(),
                }
            }
            if let Ok(path) = builder.build() {
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| window.paint_path(path, color));
            }
        }
    }
}

struct TextWidths<'a> {
    text: &'a WindowTextSystem,
    family: &'a SharedString,
}

impl Measure for TextWidths<'_> {
    fn width(&self, text: &str, face: Face) -> f64 {
        if text.is_empty() || text.contains('\n') {
            return 0.0;
        }
        let run = TextRun { len: text.len(), font: face_font(face, self.family), color: Hsla::default(), background_color: None, underline: None, strikethrough: None };
        let shaped = self.text.shape_line(SharedString::from(text.to_owned()), px(MEASURE_SIZE), &[run], None);
        f64::from(f32::from(shaped.width) / MEASURE_SIZE)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Inline,
    Display,
}

pub struct MathElement {
    formulas: Rc<Formulas>,
    tex: String,
    display: bool,
    tree: Arc<MathNode>,
    placement: Placement,
    colors: MathColors,
}

pub struct Placed {
    laid: Rc<MathBox>,
    em: Pixels,
    left: Pixels,
    baseline: Pixels,
}

impl MathElement {
    pub fn new(formulas: Rc<Formulas>, tex: &str, display: bool, tree: Arc<MathNode>, placement: Placement, colors: MathColors) -> Self {
        Self { formulas, tex: tex.to_owned(), display, tree, placement, colors }
    }
}

pub fn inline_extent(line: Pixels, text_baseline: Pixels, ascent: Pixels, depth: Pixels) -> (Pixels, Pixels, Pixels) {
    let below = (line - text_baseline).max(Pixels::ZERO);
    let top = text_baseline.max(ascent);
    (top, top + below, (depth - below).max(Pixels::ZERO))
}

impl Element for MathElement {
    type RequestLayoutState = Placed;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Placed) {
        let text = window.text_style();
        self.colors.family = text.font_family.clone();
        let rem = window.rem_size();
        let font_size = text.font_size.to_pixels(rem);
        let em = font_size * MATH_SIZE;
        let laid = {
            let widths = TextWidths { text: window.text_system(), family: &self.colors.family };
            self.formulas.laid(&self.tex, self.display, &self.tree, em, &self.colors.family, &widths)
        };
        let width = em * laid.width as f32;
        let ascent = em * laid.height as f32;
        let depth = em * laid.depth as f32;
        let mut style = Style { flex_shrink: 0.0, ..Style::default() };
        let placed = match self.placement {
            Placement::Inline => {
                let line = text.line_height_in_pixels(rem);
                let id = window.text_system().resolve_font(&text.font());
                let (a, d) = (window.text_system().ascent(id, font_size).abs(), window.text_system().descent(id, font_size).abs());
                let text_baseline = (line - a - d) / 2.0 + a;
                let (top, height, below) = inline_extent(line, text_baseline, ascent, depth);
                style.size = size(Length::from(width + INLINE_PAD * 2.0), Length::from(height));
                style.margin.bottom = Length::from(below);
                Placed { laid, em, left: INLINE_PAD, baseline: top }
            }
            Placement::Display => {
                style.size = size(Length::from(width), Length::from(ascent + depth));
                Placed { laid, em, left: Pixels::ZERO, baseline: ascent }
            }
        };
        (window.request_layout(style, [], cx), placed)
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut Placed, _: &mut Window, _: &mut App) {}

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, placed: &mut Placed, _: &mut (), window: &mut Window, cx: &mut App) {
        let at = point(bounds.origin.x + placed.left, bounds.origin.y + placed.baseline);
        for mark in marks(&placed.laid, at, placed.em, &self.colors) {
            paint_mark(mark, window, cx);
        }
    }
}

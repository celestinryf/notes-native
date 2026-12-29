use std::sync::Mutex;

use gpui_kit::{BoxShadow, Fill, Hsla, Pixels, Rgba, WindowAppearance, point, px};
use notes_core::model::Settings;
use notes_core::themes::{self, LIGHT_FLOAT_SHADOW, Tokens};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Color {
    pub const fn hex(rgb: u32) -> Self {
        Self::alpha(rgb, 1.0)
    }

    pub const fn alpha(rgb: u32, a: f32) -> Self {
        Self { r: (rgb >> 16) as u8, g: (rgb >> 8) as u8, b: rgb as u8, a }
    }

    pub const fn over(self, under: Color, share: f32) -> Self {
        const fn mix(top: u8, bottom: u8, share: f32) -> u8 {
            (top as f32 * share + bottom as f32 * (1.0 - share) + 0.5) as u8
        }
        Self { r: mix(self.r, under.r, share), g: mix(self.g, under.g, share), b: mix(self.b, under.b, share), a: 1.0 }
    }
}

pub const OK_FILL_SHARE: f32 = 0.16;
pub const OK_FILL_STEP: f32 = 0.02;
pub const OK_FILL_CONTRAST: f64 = 4.5;

pub fn ok_fill(ok: Color, surface: Color) -> Color {
    let mut share = OK_FILL_SHARE;
    loop {
        let fill = ok.over(surface, share);
        if share <= 0.0 || contrast(ok, fill) >= OK_FILL_CONTRAST {
            return fill;
        }
        share = (share - OK_FILL_STEP).max(0.0);
    }
}

pub const HIGHLIGHT_SHARE: f32 = 0.22;
pub const HIGHLIGHT_STEP: f32 = 0.02;

pub fn highlight_fill(t: &Theme) -> Color {
    let mut share = HIGHLIGHT_SHARE;
    loop {
        let fill = t.accent.over(t.paper, share);
        if share <= 0.0 || contrast(t.fg, fill) >= themes::READABLE {
            return fill;
        }
        share = (share - HIGHLIGHT_STEP).max(0.0);
    }
}

pub fn readable_on(color: Color, ground: Color) -> Color {
    let [r, g, b] = themes::readable([color.r, color.g, color.b], [ground.r, ground.g, ground.b]);
    Color { r, g, b, a: 1.0 }
}

impl From<Hsla> for Color {
    fn from(c: Hsla) -> Self {
        let c = Rgba::from(c);
        let byte = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
        Self { r: byte(c.r), g: byte(c.g), b: byte(c.b), a: c.a }
    }
}

impl From<Color> for Rgba {
    fn from(c: Color) -> Self {
        Rgba { r: f32::from(c.r) / 255.0, g: f32::from(c.g) / 255.0, b: f32::from(c.b) / 255.0, a: c.a }
    }
}

impl From<Color> for Hsla {
    fn from(c: Color) -> Self {
        Rgba::from(c).into()
    }
}

impl From<Color> for Fill {
    fn from(c: Color) -> Self {
        Hsla::from(c).into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowLayer {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub color: Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    pub fn of(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Light,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
        }
    }

    pub fn chosen(theme: &str, appearance: WindowAppearance) -> Self {
        match theme {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::of(appearance),
        }
    }

    fn scheme_mode(self) -> themes::Mode {
        match self {
            Self::Light => themes::Mode::Light,
            Self::Dark => themes::Mode::Dark,
        }
    }
}

pub fn css_color(text: &str) -> Option<Color> {
    if text == "transparent" {
        return Some(Color::alpha(0x000000, 0.0));
    }
    if themes::is_hex(text) {
        return u32::from_str_radix(&text[1..], 16).ok().map(Color::hex);
    }
    let inner = text.strip_prefix("rgba(")?.strip_suffix(')')?;
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    let [r, g, b, a] = parts.as_slice() else { return None };
    Some(Color { r: r.parse().ok()?, g: g.parse().ok()?, b: b.parse().ok()?, a: a.parse().ok()? })
}

pub fn forced_appearance(theme: &str) -> Option<WindowAppearance> {
    match theme {
        "light" => Some(WindowAppearance::Light),
        "dark" => Some(WindowAppearance::Dark),
        _ => None,
    }
}

static DERIVED: Mutex<Vec<(Mode, Tokens, &'static Theme)>> = Mutex::new(Vec::new());

pub fn for_settings(settings: &Settings, appearance: WindowAppearance) -> &'static Theme {
    let mode = Mode::chosen(&settings.theme, appearance);
    let Some(tokens) = themes::resolve(settings, mode.scheme_mode()) else { return Theme::of(mode) };
    let mut derived = DERIVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, _, theme)) = derived.iter().find(|(m, t, _)| *m == mode && *t == tokens) {
        return theme;
    }
    let theme: &'static Theme = Box::leak(Box::new(Theme::derived(&tokens, mode)));
    derived.push((mode, tokens, theme));
    theme
}

#[derive(Debug, PartialEq)]
pub struct Theme {
    pub mode: Mode,
    pub chrome: Color,
    pub base: Color,
    pub paper: Color,
    pub raised: Color,
    pub fg: Color,
    pub fg_2: Color,
    pub fg_3: Color,
    pub hover: Color,
    pub pressed: Color,
    pub selected: Color,
    pub selected_fg: Color,
    pub well: Color,
    pub line: Color,
    pub line_2: Color,
    pub field: Color,
    pub field_bg: Color,
    pub float_line: Color,
    pub scroll_thumb: Color,
    pub accent: Color,
    pub accent_fg: Color,
    pub accent_hover: Color,
    pub accent_text: Color,
    pub focus: Color,
    pub danger: Color,
    pub ok: Color,
    pub ok_fill: Color,
    pub document_bg: Color,
    pub syn_keyword: Color,
    pub syn_string: Color,
    pub syn_atom: Color,
    pub syn_comment: Color,
    pub syn_punct: Color,
    pub cream: Color,
    pub peach: Color,
    pub tangerine: Color,
    pub ember: Color,
    pub leaf: Color,
    pub ink: Color,
    pub diff_add: Color,
    pub diff_del: Color,
    pub float_shadow: &'static [ShadowLayer],
    pub backdrop: Color,
}

impl Theme {
    pub fn of(mode: Mode) -> &'static Self {
        match mode {
            Mode::Light => &LIGHT,
            Mode::Dark => &DARK,
        }
    }

    pub fn derived(tokens: &Tokens, mode: Mode) -> Self {
        let base = Self::of(mode);
        let color = |name: &str, fallback: Color| tokens.get(name).and_then(css_color).unwrap_or(fallback);
        let ok = color("ok", base.ok);
        let danger = color("danger", base.danger);
        let raised = color("raised", base.raised);
        Self {
            mode,
            chrome: color("chrome", base.chrome),
            base: color("base", base.base),
            paper: color("paper", base.paper),
            raised,
            fg: color("fg", base.fg),
            fg_2: color("fg-2", base.fg_2),
            fg_3: color("fg-3", base.fg_3),
            hover: color("hover", base.hover),
            pressed: color("pressed", base.pressed),
            selected: color("selected", base.selected),
            selected_fg: color("selected-fg", base.selected_fg),
            well: color("well", base.well),
            line: color("line", base.line),
            line_2: color("line-2", base.line_2),
            field: color("field", base.field),
            field_bg: color("field-bg", base.field_bg),
            float_line: color("float-line", base.float_line),
            scroll_thumb: color("scroll-thumb", base.scroll_thumb),
            accent: color("accent", base.accent),
            accent_fg: color("accent-fg", base.accent_fg),
            accent_hover: color("accent-hover", base.accent_hover),
            accent_text: color("accent-text", base.accent_text),
            focus: color("focus", base.focus),
            danger,
            ok,
            ok_fill: ok_fill(ok, raised),
            document_bg: color("document-bg", base.document_bg),
            syn_keyword: color("syn-keyword", base.syn_keyword),
            syn_string: color("syn-string", base.syn_string),
            syn_atom: color("syn-atom", base.syn_atom),
            syn_comment: color("syn-comment", base.syn_comment),
            syn_punct: color("syn-punct", base.syn_punct),
            cream: color("cream", base.cream),
            peach: color("peach", base.peach),
            tangerine: color("tangerine", base.tangerine),
            ember: color("ember", base.ember),
            leaf: color("leaf", base.leaf),
            ink: color("ink", base.ink),
            diff_add: Color { a: 0.24, ..ok },
            diff_del: Color { a: 0.22, ..danger },
            float_shadow: if tokens.get("float-shadow") == Some(LIGHT_FLOAT_SHADOW) { LIGHT.float_shadow } else { &[] },
            backdrop: base.backdrop,
        }
    }

    pub fn float_shadows(&self) -> Vec<BoxShadow> {
        self.float_shadow
            .iter()
            .map(|s| BoxShadow { color: s.color.into(), offset: point(px(s.x), px(s.y)), blur_radius: px(s.blur), spread_radius: px(0.0), inset: false })
            .collect()
    }

    pub fn colors(&self) -> [(&'static str, Color); 39] {
        [
            ("chrome", self.chrome),
            ("base", self.base),
            ("paper", self.paper),
            ("raised", self.raised),
            ("fg", self.fg),
            ("fg-2", self.fg_2),
            ("fg-3", self.fg_3),
            ("hover", self.hover),
            ("pressed", self.pressed),
            ("selected", self.selected),
            ("selected-fg", self.selected_fg),
            ("well", self.well),
            ("line", self.line),
            ("line-2", self.line_2),
            ("field", self.field),
            ("field-bg", self.field_bg),
            ("float-line", self.float_line),
            ("scroll-thumb", self.scroll_thumb),
            ("accent", self.accent),
            ("accent-fg", self.accent_fg),
            ("accent-hover", self.accent_hover),
            ("accent-text", self.accent_text),
            ("focus", self.focus),
            ("danger", self.danger),
            ("ok", self.ok),
            ("document-bg", self.document_bg),
            ("syn-keyword", self.syn_keyword),
            ("syn-string", self.syn_string),
            ("syn-atom", self.syn_atom),
            ("syn-comment", self.syn_comment),
            ("syn-punct", self.syn_punct),
            ("cream", self.cream),
            ("peach", self.peach),
            ("tangerine", self.tangerine),
            ("ember", self.ember),
            ("leaf", self.leaf),
            ("ink", self.ink),
            ("diff-add", self.diff_add),
            ("diff-del", self.diff_del),
        ]
    }
}

pub const LIGHT: Theme = Theme {
    mode: Mode::Light,
    chrome: Color::hex(0xf3e4d1),
    base: Color::hex(0xf8ecdc),
    paper: Color::hex(0xfffaf3),
    raised: Color::hex(0xfffcf8),
    fg: Color::hex(0x2a1a12),
    fg_2: Color::hex(0x5e4335),
    fg_3: Color::hex(0x6f5444),
    hover: Color::alpha(0x2a1a12, 0.06),
    pressed: Color::alpha(0x2a1a12, 0.1),
    selected: Color::hex(0xf6dcc3),
    selected_fg: Color::hex(0x2a1a12),
    well: Color::alpha(0x2a1a12, 0.05),
    line: Color::alpha(0x2a1a12, 0.1),
    line_2: Color::alpha(0x2a1a12, 0.16),
    field: Color::alpha(0x2a1a12, 0.45),
    field_bg: Color::hex(0xfffcf8),
    float_line: Color::alpha(0x2a1a12, 0.16),
    scroll_thumb: Color::alpha(0x2a1a12, 0.2),
    accent: Color::hex(0xf47b3e),
    accent_fg: Color::hex(0x2a1a12),
    accent_hover: Color::hex(0xf68a52),
    accent_text: Color::hex(0xa83a0f),
    focus: Color::hex(0xc9481a),
    danger: Color::hex(0xa8340c),
    ok: Color::hex(0x3f6a2c),
    ok_fill: Color::hex(0x3f6a2c).over(Color::hex(0xfffcf8), OK_FILL_SHARE),
    document_bg: Color::hex(0xe6e0d6),
    syn_keyword: Color::hex(0xa83a0f),
    syn_string: Color::hex(0x8a5200),
    syn_atom: Color::hex(0x3f6a2c),
    syn_comment: Color::hex(0x6f5444),
    syn_punct: Color::hex(0x5e4335),
    cream: Color::hex(0xfbf1e4),
    peach: Color::hex(0xf6dcc3),
    tangerine: Color::hex(0xf47b3e),
    ember: Color::hex(0xc9481a),
    leaf: Color::hex(0x4f7a3a),
    ink: Color::hex(0x2a1a12),
    diff_add: Color::alpha(0x3f6a2c, 0.24),
    diff_del: Color::alpha(0xa8340c, 0.22),
    float_shadow: &[ShadowLayer { x: 0.0, y: 0.0, blur: 2.0, color: Color::alpha(0x000000, 0.12) }, ShadowLayer { x: 0.0, y: 4.0, blur: 8.0, color: Color::alpha(0x000000, 0.14) }],
    backdrop: Color::alpha(0x2a1a12, 0.16),
};

pub const DARK: Theme = Theme {
    mode: Mode::Dark,
    chrome: Color::hex(0x150e0a),
    base: Color::hex(0x1a120d),
    paper: Color::hex(0x211710),
    raised: Color::hex(0x33261c),
    fg: Color::hex(0xf6eadb),
    fg_2: Color::hex(0xd3b9a4),
    fg_3: Color::hex(0xbea592),
    hover: Color::alpha(0xfbf1e4, 0.06),
    pressed: Color::alpha(0xfbf1e4, 0.1),
    selected: Color::alpha(0xf47b3e, 0.22),
    selected_fg: Color::hex(0xfff3e6),
    well: Color::alpha(0xfbf1e4, 0.06),
    line: Color::alpha(0x000000, 0.42),
    line_2: Color::alpha(0x000000, 0.55),
    field: Color::alpha(0x000000, 0.6),
    field_bg: Color::hex(0x160f0b),
    float_line: Color::alpha(0x000000, 0.0),
    scroll_thumb: Color::alpha(0xfbf1e4, 0.16),
    accent: Color::hex(0xf47b3e),
    accent_fg: Color::hex(0x1b120d),
    accent_hover: Color::hex(0xff925c),
    accent_text: Color::hex(0xffa070),
    focus: Color::hex(0xffa070),
    danger: Color::hex(0xff8a66),
    ok: Color::hex(0x9ccf80),
    ok_fill: Color::hex(0x9ccf80).over(Color::hex(0x33261c), OK_FILL_SHARE),
    document_bg: Color::hex(0x120c08),
    syn_keyword: Color::hex(0xffa070),
    syn_string: Color::hex(0xe8b860),
    syn_atom: Color::hex(0x9ccf80),
    syn_comment: Color::hex(0xbea592),
    syn_punct: Color::hex(0xd3b9a4),
    cream: Color::hex(0xfbf1e4),
    peach: Color::hex(0xf6dcc3),
    tangerine: Color::hex(0xf47b3e),
    ember: Color::hex(0xc9481a),
    leaf: Color::hex(0x4f7a3a),
    ink: Color::hex(0x2a1a12),
    diff_add: Color::alpha(0x9ccf80, 0.24),
    diff_del: Color::alpha(0xff8a66, 0.22),
    float_shadow: &[],
    backdrop: Color::alpha(0x000000, 0.45),
};

pub const FONT_SANS: &str = "Geist";
pub const FONT_MONO: &str = "Geist Mono";
pub const FONT_DISPLAY: &str = "Fraunces 9pt";

pub const T_XS: Pixels = px(12.0);
pub const T_SM: Pixels = px(13.0);
pub const T_MD: Pixels = px(14.0);
pub const T_LG: Pixels = px(20.0);
pub const T_XL: Pixels = px(30.0);

pub const S1: Pixels = px(4.0);
pub const S2: Pixels = px(8.0);
pub const S3: Pixels = px(12.0);
pub const S4: Pixels = px(16.0);
pub const S5: Pixels = px(24.0);
pub const S6: Pixels = px(32.0);
pub const S7: Pixels = px(48.0);

pub const R_XS: Pixels = px(4.0);
pub const R_SM: Pixels = px(6.0);
pub const R_MD: Pixels = px(8.0);

pub const HAIRLINE: Pixels = px(1.0);
pub const HAIRLINE_GAP: Pixels = px(2.0);
pub const FOCUS_RING: Pixels = px(2.0);
pub const FOCUS_HALO: Pixels = px(3.0);

pub const CONTROL_SM_H: Pixels = px(24.0);
pub const CONTROL_H: Pixels = px(28.0);
pub const ROW_H: Pixels = px(32.0);
pub const ICON: Pixels = px(16.0);
pub const ICON_SM: Pixels = px(14.0);
pub const GLYPH: Pixels = px(12.0);
pub const T_FIELD: Pixels = px(16.0);

pub const DIALOG_SM_W: Pixels = px(420.0);
pub const DIALOG_MD_W: Pixels = px(520.0);
pub const DIALOG_LG_W: Pixels = px(860.0);
pub const DIALOG_LIST_W: Pixels = px(240.0);
pub const DIALOG_BODY_H: Pixels = px(420.0);
pub const DIALOG_TEXT_MAX_W: Pixels = px(480.0);
pub const SETTINGS_W: Pixels = px(780.0);
pub const SETTINGS_H: Pixels = px(640.0);
pub const SETTINGS_NAV_W: Pixels = px(180.0);
pub const PALETTE_W: Pixels = px(620.0);
pub const PALETTE_MAX_H: Pixels = px(520.0);
pub const PALETTE_FIELD_H: Pixels = px(53.0);
pub const MENU_MIN_W: Pixels = px(240.0);
pub const MENU_MAX_W: Pixels = px(340.0);
pub const MENU_MAX_H: Pixels = px(240.0);
pub const POPOVER_W: Pixels = px(340.0);
pub const TOAST_MAX_W: Pixels = px(560.0);
pub const TIP_MAX_W: Pixels = px(320.0);
pub const KEYCAP_H: Pixels = px(18.0);
pub const KEYCAP_MIN_W: Pixels = px(20.0);
pub const SELECT_MIN_W: Pixels = px(160.0);
pub const FIELD_SM_W: Pixels = px(96.0);
pub const FIELD_MAX_W: Pixels = px(260.0);
pub const SWATCH_H: Pixels = px(48.0);
pub const SWATCH_ACCENT_W: Pixels = px(24.0);
pub const SWATCH_ACCENT_H: Pixels = px(8.0);
pub const SLIDER_H: Pixels = px(20.0);
pub const SLIDER_TRACK_H: Pixels = px(4.0);
pub const SLIDER_THUMB: Pixels = px(16.0);
pub const SECTION_ACTIVE_WHEN: Pixels = px(80.0);
pub const SETTINGS_ROOM: Pixels = px(40.0);
pub const CHANGE_ROW_MIN_H: Pixels = px(40.0);
pub const MATH_SOURCE_MIN_H: Pixels = px(32.0);
pub const BOT_PROMPT_MIN_H: Pixels = px(44.0);
pub const BOT_OUTPUT_MIN_H: Pixels = px(60.0);
pub const BOT_OUTPUT_MAX_H: Pixels = px(240.0);
pub const CHECK_BOX: Pixels = px(16.0);
pub const RESIZER_HIT_W: Pixels = px(8.0);
pub const EDGE_TOLERANCE: Pixels = px(1.0);
pub const SCROLL_END_SLACK: Pixels = px(4.0);
pub const TAB_MAX: Pixels = px(200.0);
pub const DETAILS_MAX_H: Pixels = px(120.0);
pub const CODE_SPACING: Pixels = px(2.4);
pub const TAB_MIN: Pixels = px(120.0);
pub const T_NOTE: Pixels = px(16.0);
pub const T_SOURCE: Pixels = px(15.0);
pub const T_NARROW_TITLE: Pixels = px(24.0);
pub const NARROW_EDITOR_W: Pixels = px(600.0);
pub const COLUMN_PAD_MAX: Pixels = px(72.0);
pub const ICON_TEXT_INSET: Pixels = px(28.0);
pub const EMPTY_STATE_W: Pixels = px(360.0);
pub const BULLET_DOT: Pixels = px(6.0);
pub const UNDERLINE_STRONG: Pixels = px(2.0);
pub const CARET_W: Pixels = px(2.0);
pub const CARD_SM_W: Pixels = px(160.0);
pub const CARD_MD_W: Pixels = px(220.0);
pub const CARD_LG_W: Pixels = px(300.0);
pub const TILE_ICON: Pixels = px(40.0);
pub const PAGE_OVERDRAW: Pixels = px(200.0);
pub const LIST_OVERDRAW: Pixels = px(800.0);
pub const OFF_LINE_REACH: Pixels = px(1000.0);
pub const BAND_H: Pixels = px(40.0);
pub const BAND_BUTTON_W: Pixels = px(32.0);
pub const BAND_CONTROL_H: Pixels = px(27.0);

fn linear(channel: u8) -> f64 {
    let c = f64::from(channel) / 255.0;
    if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance(c: Color) -> f64 {
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

pub fn contrast(a: Color, b: Color) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    let (hi, lo) = if x >= y { (x, y) } else { (y, x) };
    (hi + 0.05) / (lo + 0.05)
}

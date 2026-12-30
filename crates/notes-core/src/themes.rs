use std::sync::LazyLock;

use serde_json::Value;

use crate::model::{self, BUILT_IN_SCHEME, CUSTOM_SCHEME, ColorSeed, CustomColors, Settings};

pub const BUILT_IN: &str = BUILT_IN_SCHEME;
pub const CUSTOM: &str = CUSTOM_SCHEME;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    pub fn named(name: &str) -> Self {
        if name == "dark" { Self::Dark } else { Self::Light }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seed {
    pub background: &'static str,
    pub text: &'static str,
    pub accent: &'static str,
}

impl Seed {
    pub fn owned(self) -> ColorSeed {
        ColorSeed { background: self.background.to_owned(), text: self.text.to_owned(), accent: self.accent.to_owned() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scheme {
    pub id: &'static str,
    pub name: &'static str,
    pub seeds: Option<(Seed, Seed)>,
}

impl Scheme {
    pub fn seed(&self, mode: Mode) -> Option<Seed> {
        self.seeds.map(|(light, dark)| if mode == Mode::Dark { dark } else { light })
    }
}

const fn seed(background: &'static str, text: &'static str, accent: &'static str) -> Seed {
    Seed { background, text, accent }
}

pub const SCHEMES: [Scheme; 7] = [
    Scheme { id: "notes", name: "Notes", seeds: None },
    Scheme { id: "paper", name: "Paper", seeds: Some((seed("#fafafa", "#1f1f1f", "#3c6fd1"), seed("#1c1c1e", "#ebebeb", "#7aa2f7"))) },
    Scheme { id: "slate", name: "Slate", seeds: Some((seed("#f3f5f8", "#1d2430", "#2f6fd6"), seed("#1b2028", "#e3e8ef", "#8ab4f8"))) },
    Scheme { id: "forest", name: "Forest", seeds: Some((seed("#f3f6ee", "#1f2a1a", "#3f7a3a"), seed("#1a2219", "#e3ebdc", "#8cc46e"))) },
    Scheme { id: "ocean", name: "Ocean", seeds: Some((seed("#eef5f8", "#14262e", "#1c7a9c"), seed("#15222a", "#dde9ef", "#5fc0dc"))) },
    Scheme { id: "rose", name: "Rose", seeds: Some((seed("#fbf3f4", "#2c1a1f", "#c2375a"), seed("#241a1e", "#f3e6ea", "#e8809a"))) },
    Scheme { id: "sepia", name: "Sepia", seeds: Some((seed("#f4ecd8", "#3b2f1e", "#8a5a2b"), seed("#2a2318", "#ead9bd", "#d19a5a"))) },
];

pub fn built_in_seed(mode: Mode) -> Seed {
    match mode {
        Mode::Light => seed("#fffaf3", "#2a1a12", "#f47b3e"),
        Mode::Dark => seed("#211710", "#f6eadb", "#f47b3e"),
    }
}

pub const TOKENS: [&str; 38] = [
    "chrome",
    "base",
    "paper",
    "raised",
    "fg",
    "fg-2",
    "fg-3",
    "hover",
    "pressed",
    "selected",
    "selected-fg",
    "well",
    "line",
    "line-2",
    "field",
    "field-bg",
    "float-line",
    "float-shadow",
    "scroll-thumb",
    "accent",
    "accent-fg",
    "accent-hover",
    "accent-text",
    "focus",
    "danger",
    "ok",
    "document-bg",
    "syn-keyword",
    "syn-string",
    "syn-atom",
    "syn-comment",
    "syn-punct",
    "cream",
    "peach",
    "tangerine",
    "ember",
    "leaf",
    "ink",
];

pub const LIGHT_FLOAT_SHADOW: &str = "0 0 2px rgba(0, 0, 0, 0.12), 0 4px 8px rgba(0, 0, 0, 0.14)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowColors {
    pub background: String,
    pub foreground: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swatch {
    pub paper: String,
    pub text: String,
    pub accent: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tokens(Vec<(&'static str, String)>);

impl Tokens {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.0.iter().map(|(n, v)| (*n, v.as_str()))
    }

    fn at(&self, name: &str) -> String {
        self.get(name).unwrap_or_default().to_owned()
    }
}

type Rgb = [f64; 3];

pub fn is_hex(v: &str) -> bool {
    v.len() == 7 && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse(hex: &str) -> Rgb {
    let channel = |i: usize| hex.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).map_or(0.0, f64::from);
    [channel(1), channel(3), channel(5)]
}

fn to_hex(rgb: Rgb) -> String {
    let channel = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", channel(rgb[0]), channel(rgb[1]), channel(rgb[2]))
}

fn mix(a: &str, b: &str, t: f64) -> String {
    let (x, y) = (parse(a), parse(b));
    to_hex([0, 1, 2].map(|i| x[i] + (y[i] - x[i]) * t))
}

fn rgba(hex: &str, alpha: f64) -> String {
    let [r, g, b] = parse(hex);
    format!("rgba({r}, {g}, {b}, {alpha})")
}

fn over(hex: &str, alpha: f64, bg: &str) -> String {
    mix(bg, hex, alpha)
}

fn luminance(hex: &str) -> f64 {
    luminance_of(parse(hex))
}

fn linear(v: f64) -> f64 {
    let c = v / 255.0;
    if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance_of(rgb: Rgb) -> f64 {
    weighed(rgb.map(linear))
}

fn byte_luminance(rgb: [u8; 3]) -> f64 {
    static LINEAR: LazyLock<[f64; 256]> = LazyLock::new(|| std::array::from_fn(|v| linear(v as f64)));
    weighed(rgb.map(|v| LINEAR[usize::from(v)]))
}

fn weighed([r, g, b]: [f64; 3]) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn contrast(a: &str, b: &str) -> f64 {
    ratio(luminance(a), luminance(b))
}

fn ratio(x: f64, y: f64) -> f64 {
    let (hi, lo) = if x >= y { (x, y) } else { (y, x) };
    (hi + 0.05) / (lo + 0.05)
}

pub const READABLE: f64 = 4.5;
const LIGHTNESS_STEPS: u32 = 200;

fn to_hsl(rgb: Rgb) -> [f64; 3] {
    let [r, g, b] = rgb.map(|v| v / 255.0);
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let (light, spread) = ((high + low) / 2.0, high - low);
    if spread == 0.0 {
        return [0.0, 0.0, light];
    }
    let hue = if high == r {
        ((g - b) / spread).rem_euclid(6.0)
    } else if high == g {
        (b - r) / spread + 2.0
    } else {
        (r - g) / spread + 4.0
    };
    [hue, spread / (1.0 - (2.0 * light - 1.0).abs()), light]
}

fn from_hsl([hue, saturation, light]: [f64; 3]) -> [u8; 3] {
    let spread = (1.0 - (2.0 * light - 1.0).abs()) * saturation;
    let middle = spread * (1.0 - (hue.rem_euclid(2.0) - 1.0).abs());
    let rgb = match hue as u8 {
        0 => [spread, middle, 0.0],
        1 => [middle, spread, 0.0],
        2 => [0.0, spread, middle],
        3 => [0.0, middle, spread],
        4 => [middle, 0.0, spread],
        _ => [spread, 0.0, middle],
    };
    rgb.map(|v| ((v + light - spread / 2.0) * 255.0).round().clamp(0.0, 255.0) as u8)
}

pub fn readable(color: [u8; 3], ground: [u8; 3]) -> [u8; 3] {
    let under = byte_luminance(ground);
    let reads = |c: [u8; 3]| ratio(byte_luminance(c), under) >= READABLE;
    if reads(color) {
        return color;
    }
    let [hue, saturation, light] = to_hsl(color.map(f64::from));
    let away = if under > 0.179 { -1.0 } else { 1.0 };
    (1..=LIGHTNESS_STEPS)
        .flat_map(|step| [away, -away].map(|way| light + way * f64::from(step) / f64::from(LIGHTNESS_STEPS)))
        .map(|light| from_hsl([hue, saturation, light.clamp(0.0, 1.0)]))
        .find(|c| reads(*c))
        .unwrap_or(if away < 0.0 { [0; 3] } else { [255; 3] })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextColor {
    pub id: &'static str,
    pub name: &'static str,
    pub rgb: [u8; 3],
}

impl TextColor {
    pub fn hex(&self) -> String {
        to_hex(self.rgb.map(f64::from))
    }
}

pub const TEXT_COLORS: [TextColor; 6] = [
    TextColor { id: "color-red", name: "Red", rgb: [0xc6, 0x28, 0x28] },
    TextColor { id: "color-orange", name: "Orange", rgb: [0xb4, 0x54, 0x09] },
    TextColor { id: "color-green", name: "Green", rgb: [0x2e, 0x7d, 0x32] },
    TextColor { id: "color-blue", name: "Blue", rgb: [0x1d, 0x65, 0xc1] },
    TextColor { id: "color-purple", name: "Purple", rgb: [0x7b, 0x3f, 0xb5] },
    TextColor { id: "color-grey", name: "Grey", rgb: [0x6b, 0x6b, 0x6b] },
];

fn worst_contrast(color: &str, surfaces: &[String]) -> f64 {
    surfaces.iter().map(|s| contrast(color, s)).fold(f64::INFINITY, f64::min)
}

fn legible(color: &str, surfaces: &[String], min: f64, toward_dark: bool) -> String {
    let end = if toward_dark { "#000000" } else { "#ffffff" };
    let mut t = 0.0_f64;
    while t <= 1.0001 {
        let c = mix(color, end, t.min(1.0));
        if worst_contrast(&c, surfaces) >= min {
            return c;
        }
        t += 0.04;
    }
    end.to_owned()
}

fn readable_background(bg: &str) -> String {
    let light = luminance(bg) > 0.179;
    let (end, ink) = if light { ("#ffffff", "#000000") } else { ("#000000", "#ffffff") };
    let mut t = 0.0_f64;
    while t <= 1.0001 {
        let c = mix(bg, end, t.min(1.0));
        if contrast(&c, ink) >= 8.0 {
            return c;
        }
        t += 0.02;
    }
    end.to_owned()
}

pub fn derive(seed: &ColorSeed) -> Tokens {
    let bg = readable_background(&seed.background);
    let light = luminance(&bg) > 0.179;
    let toward_dark = light;
    let paper = bg.clone();
    let base = if light { mix(&bg, &seed.text, 0.04) } else { mix(&bg, "#000000", 0.22) };
    let chrome = if light { mix(&bg, &seed.text, 0.07) } else { mix(&bg, "#000000", 0.36) };
    let raised = if light { mix(&bg, "#ffffff", 0.5) } else { mix(&bg, &seed.text, 0.1) };
    let surfaces = vec![chrome.clone(), base.clone(), paper.clone(), raised.clone()];

    let fg = legible(&seed.text, &surfaces, 7.0, toward_dark);
    let grounds: Vec<String> = surfaces.iter().cloned().chain(surfaces.iter().map(|s| over(&fg, 0.1, s))).collect();
    let fg_2 = legible(&mix(&fg, &bg, 0.25), &grounds, 4.5, toward_dark);
    let fg_3 = legible(&mix(&fg, &bg, 0.38), &grounds, 4.5, toward_dark);

    let accent = seed.accent.clone();
    let accent_text = legible(&accent, &grounds, 4.5, toward_dark);
    let on_accent = if contrast(&bg, &accent) > contrast(&fg, &accent) { &bg } else { &fg };
    let accent_fg = legible(on_accent, std::slice::from_ref(&accent), 4.5, luminance(&accent) > 0.179);

    let selected = if light { mix(&bg, &accent, 0.28) } else { over(&accent, 0.22, &paper) };
    let selected_fg = legible(&fg, std::slice::from_ref(&selected), 4.5, luminance(&selected) > 0.179);
    let ok = legible(if light { "#3f6a2c" } else { "#9ccf80" }, &grounds, 4.5, toward_dark);
    let danger = legible(if light { "#a8340c" } else { "#ff8a66" }, &grounds, 4.5, toward_dark);
    let syn_string = legible(if light { "#8a5200" } else { "#e8b860" }, &grounds, 4.5, toward_dark);
    let syn_atom = legible(if light { "#3f6a2c" } else { "#9ccf80" }, &grounds, 4.5, toward_dark);
    let pick = |on_light: String, on_dark: &str| if light { on_light } else { on_dark.to_owned() };

    Tokens(vec![
        ("chrome", chrome),
        ("base", base),
        ("paper", paper.clone()),
        ("raised", raised.clone()),
        ("fg", fg.clone()),
        ("fg-2", fg_2.clone()),
        ("fg-3", fg_3.clone()),
        ("hover", rgba(&fg, 0.06)),
        ("pressed", rgba(&fg, 0.1)),
        ("selected", selected.clone()),
        ("selected-fg", selected_fg),
        ("well", rgba(&fg, if light { 0.05 } else { 0.06 })),
        ("line", pick(rgba(&fg, 0.1), "rgba(0, 0, 0, 0.42)")),
        ("line-2", pick(rgba(&fg, 0.16), "rgba(0, 0, 0, 0.55)")),
        ("field", pick(rgba(&fg, 0.45), "rgba(0, 0, 0, 0.6)")),
        ("field-bg", if light { raised } else { mix(&bg, "#000000", 0.35) }),
        ("float-line", pick(rgba(&fg, 0.16), "transparent")),
        ("float-shadow", pick(LIGHT_FLOAT_SHADOW.to_owned(), "none")),
        ("scroll-thumb", rgba(&fg, if light { 0.2 } else { 0.16 })),
        ("accent", accent.clone()),
        ("accent-fg", accent_fg),
        ("accent-hover", mix(&accent, "#ffffff", 0.12)),
        ("accent-text", accent_text.clone()),
        ("focus", accent_text.clone()),
        ("danger", danger),
        ("ok", ok.clone()),
        ("document-bg", if light { mix(&bg, &fg, 0.1) } else { mix(&bg, "#000000", 0.45) }),
        ("syn-keyword", accent_text.clone()),
        ("syn-string", syn_string),
        ("syn-atom", syn_atom),
        ("syn-comment", fg_3),
        ("syn-punct", fg_2),
        ("cream", paper),
        ("peach", selected),
        ("tangerine", accent),
        ("ember", accent_text),
        ("leaf", ok),
        ("ink", fg),
    ])
}

pub fn clean_custom(input: &Value) -> Option<CustomColors> {
    model::clean_custom_colors(input)
}

pub fn clean_scheme_id(id: &Value, custom: Option<&CustomColors>) -> String {
    model::clean_scheme_id(id, custom)
}

pub fn scheme(id: &str) -> Option<&'static Scheme> {
    SCHEMES.iter().find(|s| s.id == id)
}

fn custom_seed(custom: Option<&CustomColors>, mode: Mode) -> Option<&ColorSeed> {
    let custom = custom?;
    if mode == Mode::Dark { custom.dark.as_ref() } else { custom.light.as_ref() }
}

fn seed_for(settings: &Settings, mode: Mode) -> Option<ColorSeed> {
    if settings.color_scheme == CUSTOM {
        return custom_seed(settings.custom_colors.as_ref(), mode).cloned();
    }
    scheme(&settings.color_scheme).and_then(|s| s.seed(mode)).map(Seed::owned)
}

pub fn resolve(settings: &Settings, mode: Mode) -> Option<Tokens> {
    seed_for(settings, mode).map(|seed| derive(&seed))
}

pub fn window_colors(settings: &Settings, mode: Mode) -> WindowColors {
    match resolve(settings, mode) {
        Some(tokens) => WindowColors { background: tokens.at("paper"), foreground: tokens.at("fg") },
        None => {
            let seed = built_in_seed(mode);
            WindowColors { background: seed.background.to_owned(), foreground: seed.text.to_owned() }
        }
    }
}

pub fn seeds_of(id: &str, custom: Option<&CustomColors>, mode: &str) -> ColorSeed {
    let mode = Mode::named(mode);
    let found = if id == CUSTOM { custom_seed(custom, mode).cloned() } else { scheme(id).and_then(|s| s.seed(mode)).map(Seed::owned) };
    found.unwrap_or_else(|| built_in_seed(mode).owned())
}

pub fn swatch(id: &str, custom: Option<&CustomColors>, mode: &str) -> Swatch {
    let seed = seeds_of(id, custom, mode);
    let premade = scheme(id).is_some_and(|s| s.seeds.is_some());
    if id == BUILT_IN || (id != CUSTOM && !premade) {
        return Swatch { paper: seed.background, text: seed.text, accent: seed.accent };
    }
    let tokens = derive(&seed);
    Swatch { paper: tokens.at("paper"), text: tokens.at("fg"), accent: tokens.at("accent") }
}

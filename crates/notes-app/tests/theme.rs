use gpui_kit::WindowAppearance;
use notes_app::theme::{self, Color, DARK, LIGHT, Mode, Theme, contrast};
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/theme.json")).expect("the theme fixture parses")
}

fn css_color(c: Color) -> String {
    format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, c.a)
}

fn css_shadow(theme: &Theme) -> String {
    if theme.float_shadow.is_empty() {
        return "none".to_owned();
    }
    let len = |v: f32| if v == 0.0 { "0".to_owned() } else { format!("{v}px") };
    theme.float_shadow.iter().map(|s| format!("{} {} {} {}", len(s.x), len(s.y), len(s.blur), css_color(s.color))).collect::<Vec<_>>().join(", ")
}

fn assert_matches_styles_css(theme: &Theme, expected: &Value) {
    let colors = expected["colors"].as_object().expect("colours");
    let ours = theme.colors();
    let names: Vec<&str> = ours.iter().map(|(name, _)| *name).collect();
    let theirs: Vec<&str> = colors.keys().map(String::as_str).collect();
    assert_eq!(names, theirs, "{:?}: the same tokens in the same order as styles.css", theme.mode);
    for (name, color) in ours {
        let want = colors[name].as_array().expect("an rgba array");
        let channel = |i: usize| want[i].as_u64().and_then(|v| u8::try_from(v).ok()).expect("a channel");
        let alpha = want[3].as_f64().expect("an alpha") as f32;
        assert_eq!(color, Color { r: channel(0), g: channel(1), b: channel(2), a: alpha }, "{:?} --{name}", theme.mode);
    }
    assert_eq!(css_shadow(theme), expected["floatShadow"].as_str().expect("a shadow"), "{:?} --float-shadow", theme.mode);
}

#[test]
fn both_themes_hold_every_token_of_styles_css_with_its_exact_value() {
    let f = fixture();
    let tokens: Vec<&str> = f["tokens"].as_array().expect("tokens").iter().filter_map(Value::as_str).collect();
    for token in &tokens {
        let named = *token == "float-shadow" || LIGHT.colors().iter().any(|(name, _)| name == token);
        assert!(named, "themes.mts names --{token}, which the theme lacks");
    }
    assert_matches_styles_css(&LIGHT, &f["light"]);
    assert_matches_styles_css(&DARK, &f["dark"]);
}

#[test]
fn the_size_tokens_match_styles_css_and_the_band_matches_the_title_bar() {
    let f = fixture();
    let sizes = [
        ("t-xs", theme::T_XS),
        ("t-sm", theme::T_SM),
        ("t-md", theme::T_MD),
        ("t-lg", theme::T_LG),
        ("t-xl", theme::T_XL),
        ("s1", theme::S1),
        ("s2", theme::S2),
        ("s3", theme::S3),
        ("s4", theme::S4),
        ("s5", theme::S5),
        ("s6", theme::S6),
        ("s7", theme::S7),
        ("r-xs", theme::R_XS),
        ("r-sm", theme::R_SM),
        ("r-md", theme::R_MD),
        ("control-h", theme::CONTROL_H),
        ("row-h", theme::ROW_H),
        ("tab-min", theme::TAB_MIN),
    ];
    let expected = f["sizes"].as_object().expect("sizes");
    assert_eq!(expected.len(), sizes.len());
    for (name, size) in sizes {
        assert_eq!(f64::from(f32::from(size)), expected[name].as_f64().expect("a size"), "--{name}");
    }
    assert_eq!(f64::from(f32::from(theme::BAND_H)), f["band"].as_f64().expect("the band"));
}

#[test]
fn contrast_matches_notes_app_on_seeded_colour_pairs() {
    let f = fixture();
    let pairs = f["contrast"].as_array().expect("pairs");
    assert!(pairs.len() > 400);
    let hex = |v: &Value| Color::hex(u32::from_str_radix(v.as_str().and_then(|s| s.strip_prefix('#')).expect("a hex colour"), 16).expect("hex digits"));
    for pair in pairs {
        let (a, b, want) = (hex(&pair[0]), hex(&pair[1]), pair[2].as_f64().expect("a ratio"));
        let got = contrast(a, b);
        assert!((got - want).abs() <= want * 1e-12, "{pair}: got {got}");
        assert_eq!(got, contrast(b, a), "contrast is symmetric");
    }
}

#[test]
fn contrast_runs_from_one_for_equal_colours_to_twenty_one_for_black_on_white() {
    assert_eq!(contrast(Color::hex(0x777777), Color::hex(0x777777)), 1.0);
    assert!((contrast(Color::hex(0x000000), Color::hex(0xffffff)) - 21.0).abs() < 1e-9);
}

#[test]
fn the_three_text_greys_pass_four_and_a_half_to_one_on_every_surface_in_both_themes() {
    for theme in [&LIGHT, &DARK] {
        for (grey, text) in [("fg", theme.fg), ("fg-2", theme.fg_2), ("fg-3", theme.fg_3)] {
            for (surface, fill) in [("chrome", theme.chrome), ("base", theme.base), ("paper", theme.paper), ("raised", theme.raised)] {
                let ratio = contrast(text, fill);
                assert!(ratio >= 4.5, "{:?}: {grey} on {surface} is {ratio:.2}:1", theme.mode);
            }
        }
    }
}

#[test]
fn every_appearance_picks_its_theme() {
    assert_eq!(Mode::of(WindowAppearance::Light), Mode::Light);
    assert_eq!(Mode::of(WindowAppearance::VibrantLight), Mode::Light);
    assert_eq!(Mode::of(WindowAppearance::Dark), Mode::Dark);
    assert_eq!(Mode::of(WindowAppearance::VibrantDark), Mode::Dark);
    assert_eq!(Theme::of(Mode::Light), &LIGHT);
    assert_eq!(Theme::of(Mode::Dark), &DARK);
    assert_eq!(LIGHT.mode, Mode::Light);
    assert_eq!(DARK.mode, Mode::Dark);
}

#[test]
fn css_colours_read_as_themes_mts_writes_them() {
    assert_eq!(theme::css_color("#f47b3e"), Some(Color::hex(0xf47b3e)));
    assert_eq!(theme::css_color("#F47B3E"), Some(Color::hex(0xf47b3e)));
    assert_eq!(theme::css_color("rgba(42, 26, 18, 0.06)"), Some(Color::alpha(0x2a1a12, 0.06)));
    assert_eq!(theme::css_color("transparent"), Some(Color::alpha(0x000000, 0.0)));
    for bad in ["", "#fff", "rgb(1, 2, 3)", "rgba(1, 2, 3)", "rgba(300, 2, 3, 1)", "red"] {
        assert_eq!(theme::css_color(bad), None, "{bad}");
    }
}

#[test]
fn a_derived_theme_takes_every_token_and_keeps_the_built_in_shadow_and_backdrop_rules() {
    use notes_core::model::ColorSeed;
    use notes_core::themes::{TOKENS, derive};
    for (mode, seed) in [
        (Mode::Light, ColorSeed { background: "#f2f5f7".into(), text: "#1b2530".into(), accent: "#2b6cb0".into() }),
        (Mode::Dark, ColorSeed { background: "#141a21".into(), text: "#e3e9ef".into(), accent: "#5b9bd5".into() }),
    ] {
        let tokens = derive(&seed);
        let theme = Theme::derived(&tokens, mode);
        let ours = theme.colors();
        for name in TOKENS.iter().filter(|n| **n != "float-shadow") {
            let want = tokens.get(name).and_then(theme::css_color).unwrap_or_else(|| panic!("{name} reads"));
            let got = ours.iter().find(|(n, _)| n == name).map(|(_, c)| *c).unwrap_or_else(|| panic!("{name} is in the theme"));
            assert_eq!(got, want, "{mode:?} --{name}");
        }
        assert_eq!(theme.diff_add, Color { a: 0.24, ..theme.ok }, "diff-add is ok at 24%, as styles.css mixes it");
        assert_eq!(theme.diff_del, Color { a: 0.22, ..theme.danger });
        let built_in = Theme::of(mode);
        assert_eq!(theme.backdrop, built_in.backdrop);
        assert_eq!(theme.float_shadow, built_in.float_shadow, "{mode:?}: the lift in light, none in dark");
    }
}

#[test]
fn every_token_themes_mts_derives_reads_as_a_colour() {
    let f: Value = serde_json::from_str(include_str!("../../notes-core/tests/fixtures/themes.json")).expect("the themes fixture parses");
    for case in f["derived"].as_array().expect("derived") {
        for (name, value) in case["tokens"].as_object().expect("tokens") {
            if name != "float-shadow" {
                let text = value.as_str().expect("a string");
                assert!(theme::css_color(text).is_some(), "--{name}: {text}");
            }
        }
    }
}

#[test]
fn equal_settings_share_one_derived_theme_and_the_dark_tree_guide_stays_the_stylesheet_one() {
    use notes_core::model::Settings;
    let slate = Settings { color_scheme: "slate".into(), ..Settings::default() };
    let first = theme::for_settings(&slate, WindowAppearance::Dark);
    let again = theme::for_settings(&slate.clone(), WindowAppearance::Dark);
    assert!(std::ptr::eq(first, again), "one theme per set of colours");
    assert_eq!(theme::for_settings(&Settings::default(), WindowAppearance::Dark), &DARK);
    use notes_app::sidebar::guide_color;
    assert_eq!(guide_color(first, false), guide_color(&DARK, false), "the dark guide is a fixed colour in styles.css");
    let light = theme::for_settings(&slate, WindowAppearance::Light);
    assert_eq!(guide_color(light, false), light.line_2, "the light guide follows the scheme's line-2");
}

#[test]
fn the_theme_setting_picks_the_native_appearance_and_system_follows_the_os() {
    assert_eq!(theme::forced_appearance("light"), Some(WindowAppearance::Light));
    assert_eq!(theme::forced_appearance("dark"), Some(WindowAppearance::Dark));
    assert_eq!(theme::forced_appearance("system"), None);
    assert_eq!(theme::forced_appearance("sideways"), None);
}

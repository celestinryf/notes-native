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

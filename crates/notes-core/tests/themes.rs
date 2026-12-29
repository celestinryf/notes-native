use notes_core::model::{ColorSeed, CustomColors, Settings};
use notes_core::themes::{
    self, BUILT_IN, CUSTOM, Mode, SCHEMES, TEXT_COLORS, TOKENS, Tokens, built_in_seed, clean_custom, clean_scheme_id, contrast, derive, is_hex, readable, resolve, seeds_of,
    swatch, window_colors,
};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/themes.json")).expect("the themes fixture parses")
}

fn text(v: &Value) -> String {
    v.as_str().expect("a string").to_owned()
}

fn seed_of(v: &Value) -> ColorSeed {
    ColorSeed { background: text(&v["background"]), text: text(&v["text"]), accent: text(&v["accent"]) }
}

fn custom_of(v: &Value) -> Option<CustomColors> {
    v.as_object()?;
    Some(CustomColors { light: v.get("light").map(seed_of), dark: v.get("dark").map(seed_of) })
}

fn seed_json(seed: &ColorSeed) -> Value {
    json!({ "background": seed.background, "text": seed.text, "accent": seed.accent })
}

fn tokens_json(tokens: &Tokens) -> Value {
    Value::Object(tokens.iter().map(|(name, value)| (name.to_owned(), Value::String(value.to_owned()))).collect())
}

fn settings(id: &str, custom: Option<CustomColors>) -> Settings {
    Settings { color_scheme: id.to_owned(), custom_colors: custom, ..Settings::default() }
}

fn premade() -> Vec<&'static themes::Scheme> {
    SCHEMES.iter().filter(|s| s.seeds.is_some()).collect()
}

fn seed(background: &str, text: &str, accent: &str) -> ColorSeed {
    ColorSeed { background: background.to_owned(), text: text.to_owned(), accent: accent.to_owned() }
}

fn token<'a>(tokens: &'a Tokens, name: &str) -> &'a str {
    tokens.get(name).unwrap_or_else(|| panic!("token {name} is set"))
}

fn assert_readable(tokens: &Tokens, label: &str, body_min: f64) {
    let surfaces: Vec<&str> = ["chrome", "base", "paper", "raised"].iter().map(|k| token(tokens, k)).collect();
    for s in &surfaces {
        assert!(is_hex(s) && s.bytes().all(|b| !b.is_ascii_uppercase()), "{label} surface {s}");
    }
    for k in ["fg", "fg-2", "fg-3", "accent-text", "danger", "ok", "syn-string", "syn-atom"] {
        for s in &surfaces {
            let c = contrast(token(tokens, k), s);
            assert!(c >= 4.5, "{label}: {k} {} on {s} is {c:.2}", token(tokens, k));
        }
    }
    for s in &surfaces {
        assert!(contrast(token(tokens, "fg"), s) >= body_min, "{label}: body text {body_min}:1 on {s}");
    }
    assert!(contrast(token(tokens, "accent-fg"), token(tokens, "accent")) >= 4.5, "{label}: text on the accent");
    assert!(contrast(token(tokens, "selected-fg"), token(tokens, "selected")) >= 4.5, "{label}: text on the selection");
    for name in TOKENS {
        assert!(tokens.get(name).is_some(), "{label}: token {name} is set");
    }
}

fn rng(seed: u32) -> impl FnMut() -> f64 {
    let mut s = seed;
    move || {
        s = s.wrapping_add(0x6D2B_79F5);
        let mut t = s;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

#[test]
fn every_premade_scheme_has_a_light_and_a_dark_seed_and_reads_in_both() {
    assert!(premade().len() >= 5, "there are premade schemes");
    for scheme in premade() {
        assert!(!scheme.name.is_empty(), "{} has a name", scheme.id);
        for mode in [Mode::Light, Mode::Dark] {
            let s = scheme.seed(mode).expect("a seed").owned();
            assert!(is_hex(&s.background) && is_hex(&s.text) && is_hex(&s.accent), "{} {mode:?} seed", scheme.id);
            assert_readable(&derive(&s), &format!("{} {mode:?}", scheme.id), 7.0);
        }
    }
}

#[test]
fn the_built_in_scheme_sets_nothing_and_a_premade_one_and_custom_colours_set_the_whole_token_list() {
    assert_eq!(resolve(&settings("notes", None), Mode::Light), None);
    assert_eq!(resolve(&settings("custom", None), Mode::Light), None, "custom with no colours is nothing");
    let slate_light = themes::scheme("slate").and_then(|s| s.seed(Mode::Light)).expect("slate").owned();
    let light_only = CustomColors { light: Some(slate_light), dark: None };
    assert_eq!(resolve(&settings("custom", Some(light_only)), Mode::Dark), None, "no dark colours picked: the stylesheet");
    let slate = resolve(&settings("slate", None), Mode::Dark).expect("slate dark derived");
    assert!(slate.get("paper").is_some());
    assert_readable(&slate, "slate via resolve", 7.0);
}

#[test]
fn random_seeds_never_produce_unreadable_text() {
    let mut rand = rng(12345);
    let mut hex = || format!("#{:06x}", (rand() * f64::from(0x0100_0000)).floor() as u32);
    for _ in 0..400 {
        let s = seed(&hex(), &hex(), &hex());
        assert_readable(&derive(&s), &format!("{s:?}"), 4.5);
    }
}

#[test]
fn seeds_of_gives_the_built_in_colours_a_premade_seed_the_custom_colours_and_the_fallbacks() {
    assert_eq!(seeds_of("notes", None, "light"), built_in_seed(Mode::Light).owned());
    assert_eq!(seeds_of("notes", None, "dark"), built_in_seed(Mode::Dark).owned());
    let forest = themes::scheme("forest").expect("forest");
    assert_eq!(seeds_of("forest", None, "dark"), forest.seed(Mode::Dark).expect("dark").owned());
    let custom = CustomColors { light: Some(seed("#ffffff", "#000000", "#ff0000")), dark: None };
    assert_eq!(seeds_of("custom", Some(&custom), "light"), seed("#ffffff", "#000000", "#ff0000"));
    assert_eq!(seeds_of("custom", Some(&custom), "dark"), built_in_seed(Mode::Dark).owned(), "no dark colours yet: start from the built-in ones");
    assert_eq!(seeds_of("custom", None, "light"), built_in_seed(Mode::Light).owned());
    assert_eq!(seeds_of("no-such-scheme", None, "light"), built_in_seed(Mode::Light).owned(), "an unknown id is the built-in scheme");
    assert_eq!(seeds_of("forest", None, "sideways"), forest.seed(Mode::Light).expect("light").owned(), "an unknown mode is light");
}

#[test]
fn swatch_shows_the_stylesheet_colours_for_the_built_in_scheme_and_the_derived_page_colours_for_others() {
    let notes = swatch("notes", None, "light");
    assert_eq!((notes.paper.as_str(), notes.text.as_str(), notes.accent.as_str()), ("#fffaf3", "#2a1a12", "#f47b3e"));
    let slate = swatch("slate", None, "dark");
    let derived = derive(&themes::scheme("slate").and_then(|s| s.seed(Mode::Dark)).expect("slate").owned());
    assert_eq!((slate.paper.as_str(), slate.text.as_str(), slate.accent.as_str()), (token(&derived, "paper"), token(&derived, "fg"), token(&derived, "accent")));
    assert!(contrast(&slate.text, &slate.paper) >= 7.0, "the sample reads like the page");
    let custom = CustomColors { light: None, dark: Some(seed("#101010", "#808080", "#202020")) };
    let sw = swatch("custom", Some(&custom), "dark");
    assert!(contrast(&sw.text, &sw.paper) >= 7.0, "a custom sample shows the readable text, not the raw pick");
    assert_eq!(swatch("custom", None, "light"), swatch("notes", None, "light"), "custom with nothing picked looks like the built-in scheme");
    assert_eq!(swatch("bogus", None, "light"), swatch("notes", None, "light"));
}

#[test]
fn scheme_ids_are_validated_and_unknown_ones_and_custom_without_colours_fall_back() {
    for scheme in premade() {
        assert_eq!(clean_scheme_id(&json!(scheme.id), None), scheme.id);
    }
    let rose = CustomColors { light: themes::scheme("rose").and_then(|s| s.seed(Mode::Light)).map(themes::Seed::owned), dark: None };
    assert_eq!(clean_scheme_id(&json!("custom"), None), BUILT_IN);
    assert_eq!(clean_scheme_id(&json!("custom"), Some(&rose)), CUSTOM);
    assert_eq!(clean_scheme_id(&json!("dracula"), None), BUILT_IN);
    assert_eq!(clean_scheme_id(&Value::Null, None), BUILT_IN);
    assert_eq!(clean_scheme_id(&json!("__proto__"), None), BUILT_IN);
}

#[test]
fn custom_colours_are_cleaned_with_case_folded_a_half_seed_dropped_and_nothing_left_as_none() {
    let cleaned = clean_custom(&json!({ "light": { "background": "#FFFFFF", "text": "#000000", "accent": "#FF0000" }, "dark": { "background": "#000" } }));
    assert_eq!(cleaned, Some(CustomColors { light: Some(seed("#ffffff", "#000000", "#ff0000")), dark: None }));
    assert_eq!(clean_custom(&json!({ "dark": { "background": "#000" } })), None);
    assert_eq!(clean_custom(&json!("nope")), None);
    assert_eq!(clean_custom(&Value::Null), None);
}

#[test]
fn window_colors_follow_the_scheme_in_use() {
    let built_in = window_colors(&settings("notes", None), Mode::Dark);
    assert_eq!((built_in.background.as_str(), built_in.foreground.as_str()), ("#211710", "#f6eadb"));
    let w = window_colors(&settings("ocean", None), Mode::Light);
    let d = derive(&themes::scheme("ocean").and_then(|s| s.seed(Mode::Light)).expect("ocean").owned());
    assert_eq!((w.background.as_str(), w.foreground.as_str()), (token(&d, "paper"), token(&d, "fg")));
}

#[test]
fn the_tables_match_themes_mts() {
    let f = fixture();
    assert_eq!(f["builtIn"], json!(BUILT_IN));
    assert_eq!(f["custom"], json!(CUSTOM));
    assert_eq!(f["tokens"], json!(TOKENS.to_vec()));
    for mode in ["light", "dark"] {
        assert_eq!(f["builtInSeeds"][mode], seed_json(&built_in_seed(Mode::named(mode)).owned()), "built-in {mode} seed");
    }
    let theirs = f["schemes"].as_array().expect("schemes");
    assert_eq!(theirs.len(), SCHEMES.len());
    for (scheme, want) in SCHEMES.iter().zip(theirs) {
        assert_eq!(want["id"], json!(scheme.id));
        assert_eq!(want["name"], json!(scheme.name));
        match scheme.seeds {
            None => assert_eq!(want["builtIn"], json!(true), "{}", scheme.id),
            Some((light, dark)) => {
                assert_eq!(want["light"], seed_json(&light.owned()), "{} light", scheme.id);
                assert_eq!(want["dark"], seed_json(&dark.owned()), "{} dark", scheme.id);
            }
        }
    }
}

#[test]
fn derive_matches_themes_mts_token_for_token() {
    let f = fixture();
    let cases = f["derived"].as_array().expect("derived");
    assert!(cases.len() > 300);
    for case in cases {
        let got = derive(&seed_of(&case["seed"]));
        assert_eq!(got.iter().map(|(n, _)| n).collect::<Vec<_>>(), TOKENS, "the token order");
        assert_eq!(tokens_json(&got), case["tokens"], "derive({})", case["seed"]);
    }
}

#[test]
fn resolve_and_window_colors_match_themes_mts() {
    let f = fixture();
    for case in f["resolved"].as_array().expect("resolved") {
        let s = settings(&text(&case["settings"]["colorScheme"]), custom_of(&case["settings"]["customColors"]));
        let got = resolve(&s, Mode::named(&text(&case["mode"])));
        assert_eq!(got.as_ref().map_or(Value::Null, tokens_json), case["tokens"], "resolve({}, {})", case["settings"], case["mode"]);
    }
    for case in f["windows"].as_array().expect("windows") {
        let s = settings(&text(&case["settings"]["colorScheme"]), custom_of(&case["settings"]["customColors"]));
        let got = window_colors(&s, Mode::named(&text(&case["mode"])));
        assert_eq!(json!({ "background": got.background, "foreground": got.foreground }), case["colors"], "windowColors({})", case["settings"]);
    }
}

#[test]
fn seeds_of_and_swatch_match_themes_mts() {
    let f = fixture();
    for case in f["seeds"].as_array().expect("seeds") {
        let custom = custom_of(&case["customColors"]);
        let got = seeds_of(&text(&case["id"]), custom.as_ref(), &text(&case["mode"]));
        assert_eq!(seed_json(&got), case["seed"], "seedsOf({}, {}, {})", case["id"], case["customColors"], case["mode"]);
    }
    for case in f["swatches"].as_array().expect("swatches") {
        let custom = custom_of(&case["customColors"]);
        let got = swatch(&text(&case["id"]), custom.as_ref(), &text(&case["mode"]));
        assert_eq!(json!({ "paper": got.paper, "text": got.text, "accent": got.accent }), case["swatch"], "swatch({}, {})", case["id"], case["mode"]);
    }
}

#[test]
fn cleaning_matches_themes_mts() {
    let f = fixture();
    for case in f["cleaned"].as_array().expect("cleaned") {
        let got = clean_custom(&case["input"]).map_or(Value::Null, |c| serde_json::to_value(c).expect("json"));
        assert_eq!(got, case["output"], "cleanCustom({})", case["input"]);
    }
    let custom = custom_of(&f["customs"][1]).expect("custom colours");
    for case in f["schemeIds"].as_array().expect("scheme ids") {
        let id = &case[0];
        assert_eq!(json!(clean_scheme_id(id, None)), case[1], "cleanSchemeId({id}, null)");
        assert_eq!(json!(clean_scheme_id(id, Some(&custom))), case[2], "cleanSchemeId({id}, custom)");
    }
}

fn bytes(hex: &str) -> [u8; 3] {
    [1, 3, 5].map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("a hex colour"))
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn pages() -> Vec<(String, [u8; 3])> {
    let mut out = Vec::new();
    for scheme in &SCHEMES {
        for mode in [Mode::Light, Mode::Dark] {
            let paper = resolve(&settings(scheme.id, None), mode).map_or_else(|| built_in_seed(mode).background.to_owned(), |t| t.get("paper").unwrap_or_default().to_owned());
            out.push((format!("{} {mode:?}", scheme.id), bytes(&paper)));
        }
    }
    out
}

#[test]
fn every_colour_name_reads_on_the_page_of_every_scheme_and_keeps_its_own_hue() {
    let pages = pages();
    assert_eq!(pages.len(), 14);
    for (name, paper) in pages {
        let drawn: Vec<[u8; 3]> = TEXT_COLORS.iter().map(|c| readable(c.rgb, paper)).collect();
        for (color, got) in TEXT_COLORS.iter().zip(&drawn) {
            assert!(contrast(&hex(*got), &hex(paper)) >= 4.5, "{} on {name} is {}", color.name, hex(*got));
        }
        for (i, a) in drawn.iter().enumerate() {
            for b in &drawn[i + 1..] {
                let apart: i32 = a.iter().zip(b).map(|(x, y)| (i32::from(*x) - i32::from(*y)).abs()).sum();
                assert!(apart > 60, "{} and {} look alike on {name}", hex(*a), hex(*b));
            }
        }
    }
}

#[test]
fn a_colour_that_reads_is_left_alone_and_one_that_does_not_moves_the_least_it_can() {
    let white = [255; 3];
    assert_eq!(readable([0xc6, 0x28, 0x28], white), [0xc6, 0x28, 0x28]);
    let yellow = readable([255, 255, 0], white);
    assert_eq!(yellow[2], 0, "still yellow: {yellow:?}");
    assert!(yellow[0] == yellow[1] && yellow[0] > 100, "only as dark as it must be: {yellow:?}");
    let navy = readable([0, 0, 128], [0x21, 0x17, 0x10]);
    assert!(navy[2] > navy[0] && navy[0] == navy[1], "a lighter blue: {navy:?}");
    assert!(contrast(&hex(readable([128; 3], [118; 3])), &hex([118; 3])) >= 4.5, "a grey page has an answer too");
}

proptest! {
    #![proptest_config(Config { cases: 3000, rng_seed: RngSeed::Fixed(20261230), ..Config::default() })]
    #[test]
    fn any_colour_can_be_read_on_any_page(color in any::<[u8; 3]>(), page in any::<[u8; 3]>()) {
        let got = readable(color, page);
        prop_assert!(contrast(&hex(got), &hex(page)) >= 4.5, "{} for {} on {}", hex(got), hex(color), hex(page));
        prop_assert_eq!(readable(got, page), got, "asking again changes nothing");
    }
}

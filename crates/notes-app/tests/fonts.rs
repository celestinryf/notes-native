use std::sync::Arc;

use gpui_kit::{FontStyle, FontWeight, HeadlessAppContext, font};
use notes_app::assets::{Assets, load_fonts};
#[cfg(windows)]
use notes_app::band::{Caption, SEGOE_FLUENT_ICONS, SEGOE_GLYPH_SIZE, SEGOE_MDL2_ASSETS, segoe_caption_font};
use notes_app::theme::{FONT_DISPLAY, FONT_MONO, FONT_SANS};

fn main() {
    after_start_the_text_system_knows_the_three_families_and_their_weights();
    each_katex_face_resolves_to_its_own_bundled_font();
    println!("fonts: each of KaTeX's 20 faces resolves to its own font");
    println!("fonts: the text system knows {FONT_SANS} 400 500 600, {FONT_MONO} 400 600 700 400 italic and {FONT_DISPLAY} 400 600");
    #[cfg(windows)]
    {
        let family = the_caption_glyphs_come_from_a_segoe_icon_font();
        println!("fonts: the caption glyphs come from {family}");
    }
}

#[cfg(windows)]
fn the_caption_glyphs_come_from_a_segoe_icon_font() -> String {
    let cx = HeadlessAppContext::new(gpui_kit::platform::current_platform(false).text_system());
    let text = cx.text_system();
    let segoe = [SEGOE_FLUENT_ICONS, SEGOE_MDL2_ASSETS];
    let names = text.all_font_names();
    assert!(names.iter().any(|n| segoe.contains(&n.as_str())), "neither Segoe icon font is installed: {names:?}");
    let id = text.resolve_font(&segoe_caption_font());
    let family = text.get_font_for_id(id).expect("the resolved font").family.to_string();
    assert!(segoe.contains(&family.as_str()), "the caption font resolved to {family}");
    for caption in Caption::ALL {
        for maximized in [false, true] {
            let glyph = caption.segoe_glyph(maximized);
            let advance = text.advance(id, SEGOE_GLYPH_SIZE, glyph).unwrap_or_else(|err| panic!("{family} has no U+{:04X}: {err}", u32::from(glyph)));
            assert!(advance.width > gpui_kit::px(0.0), "{family} draws U+{:04X} with no width", u32::from(glyph));
        }
    }
    family
}

const WINDOWS_HEADLESS_PLATFORM_HAS_NO_TEXT_SYSTEM: bool = cfg!(windows);

fn after_start_the_text_system_knows_the_three_families_and_their_weights() {
    let platform = gpui_kit::platform::current_platform(!WINDOWS_HEADLESS_PLATFORM_HAS_NO_TEXT_SYSTEM);
    let mut cx = HeadlessAppContext::with_asset_source(platform.text_system(), Arc::new(Assets));
    cx.update(|cx| load_fonts(cx)).expect("the bundled fonts load");
    let names = cx.update(|cx| cx.text_system().all_font_names());
    for family in [FONT_SANS, FONT_MONO, FONT_DISPLAY] {
        assert!(names.iter().any(|n| n == family), "{family} is missing from {names:?}");
    }
    let mut faces = |family: &'static str, weights: &[FontWeight]| {
        cx.update(|cx| weights.iter().map(|weight| cx.text_system().resolve_font(&gpui_kit::Font { weight: *weight, ..font(family) })).collect::<Vec<_>>())
    };
    let sans = faces(FONT_SANS, &[FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD]);
    let display = faces(FONT_DISPLAY, &[FontWeight::NORMAL, FontWeight::SEMIBOLD]);
    let mono = faces(FONT_MONO, &[FontWeight::NORMAL, FontWeight::SEMIBOLD, FontWeight::BOLD]);
    let italic = cx.update(|cx| cx.text_system().resolve_font(&gpui_kit::Font { style: FontStyle::Italic, ..font(FONT_MONO) }));
    let mut all = [sans.clone(), display.clone(), mono.clone(), vec![italic]].concat();
    all.sort_unstable_by_key(|id| id.0);
    all.dedup();
    assert_eq!(all.len(), 9, "each bundled weight resolves to its own face: sans {sans:?}, display {display:?}, mono {mono:?}, mono italic {italic:?}");
}

const KATEX_FACES: [(&str, FontWeight, FontStyle); 20] = [
    ("KaTeX_AMS", FontWeight::NORMAL, FontStyle::Normal),
    ("KaTeX_Caligraphic", FontWeight::BOLD, FontStyle::Normal),
    ("KaTeX_Caligraphic", FontWeight::NORMAL, FontStyle::Normal),
    ("KaTeX_Fraktur", FontWeight::BOLD, FontStyle::Normal),
    ("KaTeX_Fraktur", FontWeight::NORMAL, FontStyle::Normal),
    ("KaTeX_Main", FontWeight::BOLD, FontStyle::Normal),
    ("KaTeX_Main", FontWeight::BOLD, FontStyle::Italic),
    ("KaTeX_Main", FontWeight::NORMAL, FontStyle::Italic),
    ("KaTeX_Main", FontWeight::NORMAL, FontStyle::Normal),
    ("KaTeX_Math", FontWeight::BOLD, FontStyle::Italic),
    ("KaTeX_Math", FontWeight::NORMAL, FontStyle::Italic),
    ("KaTeX_SansSerif", FontWeight::BOLD, FontStyle::Normal),
    ("KaTeX_SansSerif", FontWeight::NORMAL, FontStyle::Italic),
    ("KaTeX_SansSerif", FontWeight::NORMAL, FontStyle::Normal),
    ("KaTeX_Script", FontWeight::NORMAL, FontStyle::Normal),
    ("KaTeX_Size1", FontWeight::NORMAL, FontStyle::Normal),
    ("KaTeX_Size2", FontWeight::NORMAL, FontStyle::Normal),
    ("KaTeX_Size3", FontWeight::NORMAL, FontStyle::Normal),
    ("KaTeX_Size4", FontWeight::NORMAL, FontStyle::Normal),
    ("KaTeX_Typewriter", FontWeight::NORMAL, FontStyle::Normal),
];

fn each_katex_face_resolves_to_its_own_bundled_font() {
    let platform = gpui_kit::platform::current_platform(!WINDOWS_HEADLESS_PLATFORM_HAS_NO_TEXT_SYSTEM);
    let mut cx = HeadlessAppContext::with_asset_source(platform.text_system(), Arc::new(Assets));
    cx.update(|cx| load_fonts(cx)).expect("the bundled fonts load");
    let names = cx.update(|cx| cx.text_system().all_font_names());
    let mut ids = cx.update(|cx| {
        KATEX_FACES
            .iter()
            .map(|(family, weight, style)| {
                assert!(names.iter().any(|n| n == family), "{family} is missing from {names:?}");
                cx.text_system().resolve_font(&gpui_kit::Font { weight: *weight, style: *style, ..font(*family) })
            })
            .collect::<Vec<_>>()
    });
    ids.sort_unstable_by_key(|id| id.0);
    ids.dedup();
    assert_eq!(ids.len(), KATEX_FACES.len(), "each KaTeX face resolves to its own font, upright and italic apart");
}

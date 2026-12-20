use std::sync::Arc;

use gpui_kit::{FontWeight, HeadlessAppContext, font};
use notes_app::assets::{Assets, load_fonts};
use notes_app::theme::{FONT_DISPLAY, FONT_MONO, FONT_SANS};

fn main() {
    after_start_the_text_system_knows_the_three_families_and_their_weights();
    println!("fonts: the text system knows {FONT_SANS} 400 500 600, {FONT_MONO} 400 and {FONT_DISPLAY} 400 600");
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
    let mono = faces(FONT_MONO, &[FontWeight::NORMAL]);
    let mut all = [sans.clone(), display.clone(), mono.clone()].concat();
    all.sort_unstable_by_key(|id| id.0);
    all.dedup();
    assert_eq!(all.len(), 6, "each bundled weight resolves to its own face: sans {sans:?}, display {display:?}, mono {mono:?}");
}

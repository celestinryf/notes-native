use std::fs;
use std::path::Path;
use std::sync::Arc;

use gpui_kit::{AssetSource as _, FontWeight, HeadlessAppContext, font};
use notes_app::assets::{Assets, ICON_NAMES, load_fonts};
use notes_app::theme::{FONT_DISPLAY, FONT_MONO, FONT_SANS};

fn icons_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("icons")
}

#[test]
fn every_bundled_icon_is_served_by_its_path() {
    for name in ICON_NAMES {
        let served = Assets.load(&format!("icons/{name}.svg")).expect("loads").expect("served");
        assert_eq!(served.as_ref(), fs::read(icons_dir().join(format!("{name}.svg"))).expect("the file").as_slice(), "{name}");
        let svg = std::str::from_utf8(&served).expect("utf-8");
        assert!(svg.starts_with("<svg ") && svg.contains("stroke-width=\"1.75\""), "{name}");
    }
}

#[test]
fn the_icon_list_and_the_icons_folder_hold_the_same_names() {
    let mut files: Vec<String> = fs::read_dir(icons_dir())
        .expect("the icons folder")
        .map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned())
        .filter_map(|name| name.strip_suffix(".svg").map(str::to_owned))
        .collect();
    files.sort();
    let mut listed: Vec<&str> = ICON_NAMES.to_vec();
    listed.sort_unstable();
    assert_eq!(files, listed);
    assert!(icons_dir().join("LICENSE").is_file(), "Lucide's licence sits beside the icons");
}

#[test]
fn an_unknown_asset_is_not_served() {
    assert!(Assets.load("icons/no-such-icon.svg").expect("no error").is_none());
    assert!(Assets.load("").expect("no error").is_none());
    assert!(Assets.load("icons/panel-left").expect("no error").is_none());
}

#[test]
fn listing_assets_filters_by_prefix() {
    assert_eq!(Assets.list("icons/").expect("lists").len(), ICON_NAMES.len());
    let panels = Assets.list("icons/panel-").expect("lists");
    assert!(!panels.is_empty() && panels.iter().all(|p| p.starts_with("icons/panel-")));
    assert!(Assets.list("fonts/").expect("lists").is_empty());
}

#[test]
fn after_start_the_text_system_knows_the_three_families_and_their_weights() {
    let mut cx = HeadlessAppContext::with_asset_source(gpui_kit::platform::current_platform(true).text_system(), Arc::new(Assets));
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

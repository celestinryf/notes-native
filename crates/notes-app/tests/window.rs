use std::fs;

use gpui_kit::{Modifiers, TestAppContext, VisualTestContext, WindowAppearance, px, size};
use notes_app::library::{LIBRARY_FILE, open_read_only, write_sample_library};
use notes_app::read_only::Write;
use notes_app::theme::{DARK, LIGHT};
use notes_app::window::{self, MIN_SIZE, NotesWindow, TITLE, window_options};

#[path = "support/folder.rs"]
mod folder;

const NOW: i64 = 1_797_724_800_000;

fn sample() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write_sample_library(dir.path(), NOW).expect("written");
    dir
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

#[gpui_kit::test]
fn the_band_and_panes_take_their_sizes_at_the_default_window_size(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = sample();
    let (_view, cx) = cx.add_window_view(|window, cx| NotesWindow::new(open_read_only(dir.path()), window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    let band = bounds(cx, "band");
    assert_eq!(band.size.height, px(40.0));
    assert_eq!(band.size.width, px(1100.0));
    assert_eq!(band.origin.y, px(0.0));
    let sidebar = bounds(cx, "sidebar");
    let list = bounds(cx, "note-list");
    let editor = bounds(cx, "editor");
    assert_eq!(sidebar.size.width, px(232.0));
    assert_eq!(list.size.width, px(300.0));
    assert_eq!(editor.size.width, px(1100.0 - 232.0 - 300.0));
    for pane in [sidebar, list, editor] {
        assert_eq!(pane.origin.y, px(40.0));
        assert_eq!(pane.size.height, px(680.0));
    }
    assert_eq!(sidebar.origin.x, px(0.0));
    assert_eq!(list.origin.x, px(232.0));
    assert_eq!(editor.origin.x, px(532.0));
}

#[gpui_kit::test]
fn the_window_opens_titled_at_its_default_size_and_cannot_be_made_smaller_than_760_by_480(cx: &mut TestAppContext) {
    let options = cx.update(|cx| window_options(cx));
    assert_eq!(options.window_min_size, Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))));
    assert_eq!(options.window_min_size, Some(size(px(760.0), px(480.0))));
    assert_eq!(options.titlebar.and_then(|t| t.title).as_deref(), Some(TITLE));
    assert_eq!(TITLE, "Notes");
    match options.window_bounds {
        Some(gpui_kit::WindowBounds::Windowed(b)) => assert_eq!(b.size, size(px(1100.0), px(720.0))),
        other => panic!("a windowed default, not {other:?}"),
    }
}

#[gpui_kit::test]
fn at_the_minimum_size_every_pane_still_fits(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = sample();
    let (_view, cx) = cx.add_window_view(|window, cx| NotesWindow::new(open_read_only(dir.path()), window, cx));
    cx.simulate_resize(size(px(760.0), px(480.0)));
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("sidebar"), None, "under 1000px the sidebar floats, and it is away until called");
    assert_eq!(bounds(cx, "note-list").size.width, px(300.0));
    let editor = bounds(cx, "editor");
    assert_eq!(editor.size.width, px(760.0 - 300.0));
    assert_eq!(editor.size.height, px(440.0));
    assert_eq!(bounds(cx, "band").size.height, px(40.0));
}

#[gpui_kit::test]
fn switching_the_appearance_swaps_the_theme(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = sample();
    let (view, cx) = cx.add_window_view(|window, cx| NotesWindow::new(open_read_only(dir.path()), window, cx));
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &LIGHT, "the test window starts light");
    view.update(cx, |v, cx| v.follow_appearance(WindowAppearance::Dark, cx));
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &DARK);
    view.update(cx, |v, cx| v.follow_appearance(WindowAppearance::VibrantLight, cx));
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &LIGHT);
    view.update(cx, |v, cx| v.follow_appearance(WindowAppearance::VibrantDark, cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &DARK);
    assert_eq!(bounds(cx, "band").size.height, px(40.0), "the window still draws after the switch");
}

#[gpui_kit::test]
async fn the_window_never_writes_to_the_library_it_opens(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = sample();
    let before = folder::snapshot(dir.path());
    let opening = cx.update(|cx| {
        let options = window_options(cx);
        window::open(open_read_only(dir.path()), options, cx)
    });
    let (handle, view) = opening.await.expect("the window opens");
    let cx = &mut VisualTestContext::from_window(handle, cx);
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    for pane in ["band", "sidebar", "note-list", "editor"] {
        let at = bounds(cx, pane).center();
        cx.simulate_click(at, Modifiers::default());
        cx.simulate_mouse_move(at, None, Modifiers::default());
    }
    cx.simulate_keystrokes("a enter backspace");
    view.update(cx, |v, cx| v.follow_appearance(WindowAppearance::Dark, cx));
    cx.simulate_resize(size(px(760.0), px(480.0)));
    cx.run_until_parked();
    assert_eq!(folder::snapshot(dir.path()), before, "every file keeps its bytes and modified time, and nothing was added");
    let refused = view.read_with(cx, |v, _| v.library().disk.as_ref().expect("a read-only disk").refused());
    let folder = (Write::CreateDirAll, dir.path().to_path_buf());
    assert_eq!(refused, [folder.clone(), folder], "the load makes sure of the folder, then the save that upgrades the sample's old schema starts the same way");
    assert_eq!(view.read_with(cx, |v, _| v.library().store.library.notes.len()), 12);
    let names: Vec<_> = fs::read_dir(dir.path()).expect("lists").map(|e| e.expect("an entry").file_name()).collect();
    assert_eq!(names, [LIBRARY_FILE]);
}

fn with_settings(settings: serde_json::Value) -> tempfile::TempDir {
    let dir = sample();
    notes_core::store::Store::new(dir.path()).load().set_settings(&settings).expect("settings saved");
    dir
}

#[gpui_kit::test]
fn the_theme_setting_overrides_the_system_appearance(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dark = with_settings(serde_json::json!({ "theme": "dark" }));
    let (view, cx) = cx.add_window_view(|window, cx| NotesWindow::new(open_read_only(dark.path()), window, cx));
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &DARK, "dark is picked though the system is light");
    view.update(cx, |v, cx| v.follow_appearance(WindowAppearance::Light, cx));
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &DARK);
    let light = with_settings(serde_json::json!({ "theme": "light" }));
    let (view, cx) = cx.add_window_view(|window, cx| NotesWindow::new(open_read_only(light.path()), window, cx));
    view.update(cx, |v, cx| v.follow_appearance(WindowAppearance::Dark, cx));
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &LIGHT, "light stays light when the system turns dark");
}

#[gpui_kit::test]
fn a_colour_scheme_paints_the_window_and_follows_the_appearance(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = with_settings(serde_json::json!({ "colorScheme": "slate" }));
    let (view, cx) = cx.add_window_view(|window, cx| NotesWindow::new(open_read_only(dir.path()), window, cx));
    let settings = view.read_with(cx, |v, _| v.library().store.settings().clone());
    let slate_light = notes_core::themes::resolve(&settings, notes_core::themes::Mode::Light).expect("slate light");
    let theme = view.read_with(cx, |v, _| v.theme());
    assert_eq!(theme.mode, notes_app::theme::Mode::Light);
    assert_eq!(Some(theme.paper), slate_light.get("paper").and_then(notes_app::theme::css_color));
    assert_ne!(theme, &LIGHT);
    view.update(cx, |v, cx| v.follow_appearance(WindowAppearance::Dark, cx));
    cx.run_until_parked();
    let theme = view.read_with(cx, |v, _| v.theme());
    let slate_dark = notes_core::themes::resolve(&settings, notes_core::themes::Mode::Dark).expect("slate dark");
    assert_eq!(theme.mode, notes_app::theme::Mode::Dark);
    assert_eq!(Some(theme.paper), slate_dark.get("paper").and_then(notes_app::theme::css_color));
    assert!(theme.float_shadow.is_empty(), "no lift in dark");
    assert_eq!(bounds(cx, "band").size.height, px(40.0), "the window still draws");
}

#[gpui_kit::test]
fn damaged_custom_colours_fall_back_to_the_built_in_scheme(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = with_settings(serde_json::json!({ "colorScheme": "custom", "customColors": { "light": { "background": "#fff" }, "dark": "nope" } }));
    let (view, cx) = cx.add_window_view(|window, cx| NotesWindow::new(open_read_only(dir.path()), window, cx));
    assert_eq!(view.read_with(cx, |v, _| v.library().store.settings().color_scheme.clone()), "notes");
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &LIGHT);
    let half = with_settings(serde_json::json!({ "colorScheme": "custom", "customColors": { "light": { "background": "#f2f5f7", "text": "#1b2530", "accent": "#2b6cb0" } } }));
    let (view, cx) = cx.add_window_view(|window, cx| NotesWindow::new(open_read_only(half.path()), window, cx));
    assert_ne!(view.read_with(cx, |v, _| v.theme()), &LIGHT, "the light pick is used");
    view.update(cx, |v, cx| v.follow_appearance(WindowAppearance::Dark, cx));
    assert_eq!(view.read_with(cx, |v, _| v.theme()), &DARK, "with no dark pick, dark is the built-in dark");
}

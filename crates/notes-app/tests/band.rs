use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestQueryExt as _;
use gpui_kit::{
    Bounds, Decorations, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, Role, TestAppContext, Tiling, VisualTestContext, WindowControlArea, point, px, size,
};
use notes_app::band::{CAPTION_CELL_W, CAPTION_H, Caption, LINE_H, Os, SEGOE_FLUENT_ICONS, SEGOE_MDL2_ASSETS, TRAFFIC_LIGHTS, TRAFFIC_LIGHTS_ROOM, WindowCall, segoe_caption_font};
use notes_app::library::{LIBRARY_FILE, open_read_only, write_sample_library};
use notes_app::theme::{BAND_BUTTON_W, BAND_CONTROL_H, BAND_H};
use notes_app::window::{MIN_SIZE, NotesWindow, window_options};

const NOW: i64 = 1_797_724_800_000;
const WIDTH: f32 = 1100.0;
const HEIGHT: f32 = 720.0;

type Calls = Rc<RefCell<Vec<WindowCall>>>;

#[derive(Clone, Copy, Debug)]
enum Decorated {
    ByTheSystem,
    ByTheApp,
}

fn open(cx: &mut TestAppContext, os: Os, decorated: Decorated) -> (&mut VisualTestContext, Calls, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write_sample_library(dir.path(), NOW).expect("written");
    let calls = Calls::default();
    let record = calls.clone();
    let library = open_read_only(dir.path());
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(library, window, cx).for_os(os).with_window_calls(move |call, _| record.borrow_mut().push(call)));
    if let Decorated::ByTheApp = decorated {
        let handle = cx.update(|window, _| window.window_handle());
        cx.simulate_window_decorations_change(handle, Decorations::Client { tiling: Tiling::default() });
    }
    cx.simulate_resize(size(px(WIDTH), px(HEIGHT)));
    view.update_in(cx, |w, window, cx| w.close_dashboard(window, cx));
    cx.run_until_parked();
    (cx, calls, dir)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn cells(cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    Caption::ALL.iter().map(|caption| bounds(cx, caption.id())).collect()
}

fn overlaps(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

const DRAWN_CAPTIONS: [(Os, Decorated); 2] = [(Os::Windows, Decorated::ByTheSystem), (Os::Linux, Decorated::ByTheApp)];

#[gpui_kit::test]
fn the_three_caption_cells_are_46_by_39_flush_with_the_top_right_in_the_order_minimize_maximize_close(cx: &mut TestAppContext) {
    for (os, decorated) in DRAWN_CAPTIONS {
        let (cx, _, _dir) = open(cx, os, decorated);
        let cells = cells(cx);
        for cell in &cells {
            assert_eq!(cell.size, size(CAPTION_CELL_W, CAPTION_H), "{os:?}");
            assert_eq!(cell.size, size(px(46.0), px(39.0)), "{os:?}");
            assert_eq!(cell.origin.y, px(0.0), "{os:?}");
        }
        assert_eq!(cells[2].right(), px(WIDTH), "{os:?}: Close is flush with the window's right edge");
        assert_eq!(cells[1].right(), cells[2].left(), "{os:?}: Maximize sits against Close");
        assert_eq!(cells[0].right(), cells[1].left(), "{os:?}: Minimize sits against Maximize");
        for part in ["band-sidebar", "band-list", "band-drag", "band-line", "sidebar", "note-list", "editor"] {
            let part_bounds = bounds(cx, part);
            for (cell, caption) in cells.iter().zip(Caption::ALL) {
                assert!(!overlaps(*cell, part_bounds), "{os:?}: {part} {part_bounds:?} overlaps {caption:?} {cell:?}");
            }
        }
        assert_eq!(bounds(cx, "band-drag").right(), cells[0].left(), "{os:?}: the band's empty part ends where the cells start");
    }
}

#[gpui_kit::test]
fn the_cells_keep_their_size_at_the_smallest_window(cx: &mut TestAppContext) {
    for (os, decorated) in DRAWN_CAPTIONS {
        let (cx, _, _dir) = open(cx, os, decorated);
        cx.simulate_resize(size(px(MIN_SIZE.0), px(MIN_SIZE.1)));
        cx.run_until_parked();
        let cells = cells(cx);
        assert!(cells.iter().all(|cell| cell.size == size(px(46.0), px(39.0))), "{os:?}: {cells:?}");
        assert_eq!(cells[2].right(), px(MIN_SIZE.0), "{os:?}");
        assert!(cells[0].left() >= bounds(cx, "band-editor").left(), "{os:?}: the cells stay inside the editor's band");
    }
}

#[gpui_kit::test]
fn macos_and_a_system_decorated_linux_window_draw_no_caption_cells(cx: &mut TestAppContext) {
    for os in [Os::MacOs, Os::Linux] {
        let (cx, _, _dir) = open(cx, os, Decorated::ByTheSystem);
        for caption in Caption::ALL {
            assert_eq!(cx.debug_bounds(caption.id()), None, "{os:?}: {caption:?}");
        }
        assert_eq!(bounds(cx, "band-drag").right(), px(WIDTH), "{os:?}: the empty band runs to the window's edge");
    }
}

#[gpui_kit::test]
fn on_macos_the_sidebar_header_keeps_the_traffic_lights_room_and_elsewhere_it_keeps_none(cx: &mut TestAppContext) {
    let (mac, _, _dir) = open(cx, Os::MacOs, Decorated::ByTheSystem);
    let lights = bounds(mac, "traffic-lights");
    assert_eq!(lights.origin, point(px(0.0), px(0.0)));
    assert_eq!(lights.size, size(TRAFFIC_LIGHTS_ROOM, BAND_H));
    assert!(lights.right() <= bounds(mac, "band-sidebar").right());
    for (os, decorated) in DRAWN_CAPTIONS {
        let (cx, _, _dir) = open(cx, os, decorated);
        assert_eq!(cx.debug_bounds("traffic-lights"), None, "{os:?}");
    }
}

#[gpui_kit::test]
fn the_band_is_40_high_in_all_three_panes_and_its_line_runs_under_the_cells_to_the_window_edge(cx: &mut TestAppContext) {
    for (os, decorated) in [(Os::Windows, Decorated::ByTheSystem), (Os::Linux, Decorated::ByTheApp), (Os::Linux, Decorated::ByTheSystem), (Os::MacOs, Decorated::ByTheSystem)] {
        let (cx, _, _dir) = open(cx, os, decorated);
        let band = bounds(cx, "band");
        assert_eq!(band.size, size(px(WIDTH), px(40.0)), "{os:?}");
        for pane in ["band-sidebar", "band-list", "band-editor"] {
            let pane_bounds = bounds(cx, pane);
            assert_eq!(pane_bounds.origin.y, px(0.0), "{os:?}: {pane}");
            assert_eq!(pane_bounds.size.height, BAND_H, "{os:?}: {pane}");
        }
        assert_eq!(bounds(cx, "band-sidebar").left(), px(0.0), "{os:?}");
        assert_eq!(bounds(cx, "band-editor").right(), px(WIDTH), "{os:?}");
        let line = bounds(cx, "band-line");
        let editor = bounds(cx, "band-editor");
        assert_eq!(line.origin, point(editor.left(), px(39.0)), "{os:?}");
        assert_eq!(line.size, size(editor.size.width, LINE_H), "{os:?}");
        assert_eq!(line.right(), px(WIDTH), "{os:?}: the line reaches the window's right edge");
        assert_eq!(line.bottom(), bounds(cx, "editor").top(), "{os:?}: the editor starts under the line");
        if let Some(close) = cx.debug_bounds(Caption::Close.id()) {
            assert_eq!(close.bottom(), line.top(), "{os:?}: the line runs under the cells");
        }
    }
}

#[gpui_kit::test]
fn the_caption_cells_are_buttons_labelled_minimize_maximize_and_close(cx: &mut TestAppContext) {
    for (os, decorated) in DRAWN_CAPTIONS {
        let (cx, _, _dir) = open(cx, os, decorated);
        let cells = cells(cx);
        for (caption, cell) in Caption::ALL.iter().zip(cells) {
            let label = caption.label(false);
            let found = cx.update(|window, _| window.find_by_label(label));
            assert_eq!(found.role(), Some(Role::Button), "{os:?}: {label}");
            assert_eq!(found.bounds(), cell, "{os:?}: {label}");
        }
        assert!(cx.update(|window, _| window.try_find_by_label("Restore")).is_none(), "{os:?}: a restored window offers Maximize");
    }
}

#[test]
fn maximizing_swaps_the_maximize_cell_for_restore_and_back() {
    assert_eq!(Caption::Maximize.label(false), "Maximize");
    assert_eq!(Caption::Maximize.label(true), "Restore");
    assert_eq!(Caption::Maximize.segoe_glyph(false), '\u{E922}');
    assert_eq!(Caption::Maximize.segoe_glyph(true), '\u{E923}');
    for maximized in [false, true] {
        assert_eq!(Caption::Minimize.label(maximized), "Minimize");
        assert_eq!(Caption::Close.label(maximized), "Close");
        assert_eq!(Caption::Minimize.segoe_glyph(maximized), '\u{E921}');
        assert_eq!(Caption::Close.segoe_glyph(maximized), '\u{E8BB}');
    }
}

#[test]
fn each_cell_is_the_windows_caption_button_it_draws() {
    assert_eq!(Caption::ALL.map(Caption::area), [WindowControlArea::Min, WindowControlArea::Max, WindowControlArea::Close]);
    assert_eq!(Caption::ALL.map(Caption::call), [WindowCall::Minimize, WindowCall::Zoom, WindowCall::Close]);
    assert_eq!(Caption::ALL.map(Caption::lucide_icon), ["icons/minus.svg", "icons/square.svg", "icons/x.svg"]);
}

#[test]
fn the_caption_glyphs_use_segoe_fluent_icons_then_segoe_mdl2_assets() {
    let font = segoe_caption_font();
    assert_eq!(font.family.as_ref(), SEGOE_FLUENT_ICONS);
    assert_eq!(font.fallbacks.map(|f| f.fallback_list().to_vec()), Some(vec![SEGOE_MDL2_ASSETS.to_owned()]));
}

#[gpui_kit::test]
fn on_linux_clicking_a_cell_minimizes_maximizes_or_closes_the_window_and_never_moves_it(cx: &mut TestAppContext) {
    for caption in Caption::ALL {
        let (cx, calls, _dir) = open(cx, Os::Linux, Decorated::ByTheApp);
        let at = bounds(cx, caption.id()).center();
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(point(at.x + px(1.0), at.y), Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(point(at.x + px(1.0), at.y), MouseButton::Left, Modifiers::default());
        assert_eq!(*calls.borrow(), [caption.call()], "{caption:?}");
    }
}

#[gpui_kit::test]
fn on_windows_clicking_a_cell_is_left_to_windows_itself(cx: &mut TestAppContext) {
    let (cx, calls, _dir) = open(cx, Os::Windows, Decorated::ByTheSystem);
    for caption in Caption::ALL {
        let at = bounds(cx, caption.id()).center();
        cx.simulate_click(at, Modifiers::default());
    }
    assert!(calls.borrow().is_empty());
}

fn double_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    for click_count in [1, 2] {
        cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count, first_mouse: false });
        cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count });
    }
}

fn drag(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(point(at.x + px(8.0), at.y), Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_move(point(at.x + px(16.0), at.y), Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(point(at.x + px(16.0), at.y), MouseButton::Left, Modifiers::default());
}

const EMPTY_BAND: [&str; 4] = ["band-sidebar", "list-head-drag", "band-drag", "band-line"];

#[gpui_kit::test]
fn on_an_app_decorated_linux_window_the_empty_band_moves_maximizes_and_opens_the_window_menu(cx: &mut TestAppContext) {
    for part in EMPTY_BAND {
        let (cx, calls, _dir) = open(cx, Os::Linux, Decorated::ByTheApp);
        let at = bounds(cx, part).center();
        drag(cx, at);
        assert_eq!(*calls.borrow(), [WindowCall::Move], "{part}: one drag starts one move");
        calls.borrow_mut().clear();
        double_click(cx, at);
        assert_eq!(*calls.borrow(), [WindowCall::Zoom], "{part}");
        calls.borrow_mut().clear();
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        assert_eq!(*calls.borrow(), [WindowCall::Menu(at)], "{part}");
    }
}

#[gpui_kit::test]
fn the_filter_field_in_the_band_takes_presses_without_moving_the_window(cx: &mut TestAppContext) {
    let (cx, calls, _dir) = open(cx, Os::Linux, Decorated::ByTheApp);
    let at = bounds(cx, "list-filter").center();
    drag(cx, at);
    double_click(cx, at);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    assert!(calls.borrow().is_empty());
}

#[gpui_kit::test]
fn a_press_that_moves_off_a_cell_does_not_move_the_window(cx: &mut TestAppContext) {
    let (cx, calls, _dir) = open(cx, Os::Linux, Decorated::ByTheApp);
    let at = bounds(cx, Caption::Minimize.id()).center();
    drag(cx, at);
    assert!(!calls.borrow().contains(&WindowCall::Move), "{:?}", calls.borrow());
}

#[gpui_kit::test]
fn below_the_band_and_on_system_drawn_bands_nothing_calls_the_window(cx: &mut TestAppContext) {
    for (os, decorated) in [(Os::Windows, Decorated::ByTheSystem), (Os::MacOs, Decorated::ByTheSystem), (Os::Linux, Decorated::ByTheSystem)] {
        let (cx, calls, _dir) = open(cx, os, decorated);
        for part in EMPTY_BAND {
            let at = bounds(cx, part).center();
            drag(cx, at);
            double_click(cx, at);
            cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        }
        assert!(calls.borrow().is_empty(), "{os:?}: {:?}", calls.borrow());
    }
    let (cx, calls, _dir) = open(cx, Os::Linux, Decorated::ByTheApp);
    for pane in ["sidebar", "note-list", "editor"] {
        let at = bounds(cx, pane).center();
        drag(cx, at);
        double_click(cx, at);
    }
    assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
}

#[gpui_kit::test]
fn the_window_hides_the_system_title_bar_and_centres_the_traffic_lights_in_the_band(cx: &mut TestAppContext) {
    let options = cx.update(|cx| window_options(cx));
    let titlebar = options.titlebar.expect("title bar options");
    assert!(titlebar.appears_transparent);
    assert_eq!(titlebar.traffic_light_position, Some(TRAFFIC_LIGHTS));
    assert_eq!(TRAFFIC_LIGHTS, point(px(9.0), px(12.0)));
    assert_eq!(TRAFFIC_LIGHTS_ROOM, px(80.0));
    assert_eq!(Os::MacOs.traffic_lights_room(), TRAFFIC_LIGHTS_ROOM);
    assert_eq!(Os::Windows.traffic_lights_room(), px(0.0));
    assert_eq!(Os::Linux.traffic_lights_room(), px(0.0));
}

#[test]
fn only_windows_and_an_app_decorated_linux_window_draw_caption_cells() {
    let app = Decorations::Client { tiling: Tiling::default() };
    let tiled = Decorations::Client { tiling: Tiling::tiled() };
    assert!(Os::Windows.draws_captions(Decorations::Server));
    assert!(Os::Windows.draws_captions(app));
    assert!(Os::Linux.draws_captions(app));
    assert!(Os::Linux.draws_captions(tiled));
    assert!(!Os::Linux.draws_captions(Decorations::Server));
    assert!(!Os::MacOs.draws_captions(Decorations::Server));
    assert!(!Os::MacOs.draws_captions(app));
    let current = if cfg!(target_os = "windows") {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::MacOs
    } else {
        Os::Linux
    };
    assert_eq!(Os::CURRENT, current);
}

#[gpui_kit::test]
fn on_an_app_decorated_linux_window_the_tab_bar_never_moves_maximizes_or_opens_the_window_menu(cx: &mut TestAppContext) {
    let (cx, calls, _dir) = open(cx, Os::Linux, Decorated::ByTheApp);
    let plus = bounds(cx, "tab-add").center();
    cx.simulate_click(plus, Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("tab-0").is_some(), "the + opens an empty tab");
    for part in ["tab-add", "tab-0"] {
        let at = bounds(cx, part).center();
        drag(cx, at);
        double_click(cx, at);
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        assert!(calls.borrow().is_empty(), "{part}: {:?}", calls.borrow());
    }
}

#[gpui_kit::test]
fn the_new_tab_button_is_a_rounded_32_by_27_button_on_every_system(cx: &mut TestAppContext) {
    for (os, decorated) in [(Os::Windows, Decorated::ByTheSystem), (Os::Linux, Decorated::ByTheApp), (Os::Linux, Decorated::ByTheSystem), (Os::MacOs, Decorated::ByTheSystem)] {
        let (cx, _calls, _dir) = open(cx, os, decorated);
        let plus = bounds(cx, "tab-add");
        assert_eq!((plus.size.width, plus.size.height), (BAND_BUTTON_W, BAND_CONTROL_H), "{os:?} {decorated:?}");
        assert_eq!(plus.top(), px(6.0), "{os:?} {decorated:?}");
    }
}

fn open_view(cx: &mut TestAppContext, os: Os, decorated: Decorated, width: f32) -> (&mut VisualTestContext, gpui_kit::Entity<NotesWindow>, Calls, tempfile::TempDir) {
    open_view_of(cx, os, decorated, width, |dir| write_sample_library(dir, NOW).expect("written"))
}

fn twenty_notes(dir: &std::path::Path) {
    let notes: Vec<serde_json::Value> =
        (0..20).map(|i| serde_json::json!({ "id": format!("n-{i}"), "title": format!("Note {i}"), "body": "", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW })).collect();
    std::fs::write(dir.join(LIBRARY_FILE), serde_json::json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes }).to_string()).expect("written");
}

fn open_view_of(
    cx: &mut TestAppContext,
    os: Os,
    decorated: Decorated,
    width: f32,
    write: impl FnOnce(&std::path::Path),
) -> (&mut VisualTestContext, gpui_kit::Entity<NotesWindow>, Calls, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path());
    let calls = Calls::default();
    let record = calls.clone();
    let library = open_read_only(dir.path());
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(library, window, cx).for_os(os).with_window_calls(move |call, _| record.borrow_mut().push(call)));
    if let Decorated::ByTheApp = decorated {
        let handle = cx.update(|window, _| window.window_handle());
        cx.simulate_window_decorations_change(handle, Decorations::Client { tiling: Tiling::default() });
    }
    cx.simulate_resize(size(px(width), px(HEIGHT)));
    cx.run_until_parked();
    (cx, view, calls, dir)
}

fn open_tabs(cx: &mut VisualTestContext, view: &gpui_kit::Entity<NotesWindow>, ids: &[&str]) {
    for (i, id) in ids.iter().enumerate() {
        view.update_in(cx, |w, window, cx| w.open_note(id, i > 0, window, cx));
        cx.run_until_parked();
    }
}

const BAND_BUTTONS: [&str; 7] = ["toggle-sidebar", "toggle-list", "hide-list", "tab-add", "source-button", "bot-button", "more-button"];

#[gpui_kit::test]
fn every_band_button_is_32_by_27_with_6_above_and_below_in_the_row(cx: &mut TestAppContext) {
    for (os, decorated) in [(Os::Windows, Decorated::ByTheSystem), (Os::Linux, Decorated::ByTheApp), (Os::MacOs, Decorated::ByTheSystem)] {
        let (cx, view, _calls, _dir) = open_view(cx, os, decorated, WIDTH);
        open_tabs(cx, &view, &["n-plan", "n-ideas"]);
        for button in BAND_BUTTONS {
            let b = bounds(cx, button);
            assert_eq!((b.size.width, b.size.height), (BAND_BUTTON_W, BAND_CONTROL_H), "{os:?} {button}");
            assert_eq!((b.top(), CAPTION_H - b.bottom()), (px(6.0), px(6.0)), "{os:?} {button}");
        }
        for tab in ["tab-0", "tab-1"] {
            let b = bounds(cx, tab);
            assert_eq!((b.size.height, b.top(), CAPTION_H - b.bottom()), (BAND_CONTROL_H, px(6.0), px(6.0)), "{os:?} {tab}");
        }
        assert_eq!(bounds(cx, "toggle-list").left() - bounds(cx, "toggle-sidebar").right(), px(4.0), "{os:?}: the pane toggles sit 4 apart");
        assert!(bounds(cx, "sidebar-head-drag").size.width >= px(32.0), "{os:?}");
        assert_eq!(bounds(cx, "list-filter").top(), px(6.0), "{os:?}: the filter field lines up with the buttons");
    }
}

#[gpui_kit::test]
fn with_drawn_captions_the_toolbar_ends_8_before_minimize(cx: &mut TestAppContext) {
    for (os, decorated) in DRAWN_CAPTIONS {
        let (cx, view, _calls, _dir) = open_view(cx, os, decorated, WIDTH);
        open_tabs(cx, &view, &["n-plan"]);
        assert_eq!(bounds(cx, "caption-minimize").left() - bounds(cx, "more-button").right(), px(8.0), "{os:?}");
    }
}

#[gpui_kit::test]
fn twenty_open_tabs_in_a_narrow_window_leave_a_drag_gap_of_at_least_32(cx: &mut TestAppContext) {
    for (os, decorated) in [(Os::Windows, Decorated::ByTheSystem), (Os::Linux, Decorated::ByTheApp), (Os::MacOs, Decorated::ByTheSystem)] {
        let (cx, view, _calls, _dir) = open_view_of(cx, os, decorated, MIN_SIZE.0, twenty_notes);
        let ids: Vec<String> = (0..20).map(|i| format!("n-{i}")).collect();
        open_tabs(cx, &view, &ids.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(view.read_with(cx, |w, _| w.tab_title(19).is_some() && w.tab_title(20).is_none()), "{os:?}: twenty tabs are open");
        assert!(bounds(cx, "band-drag").size.width >= px(32.0), "{os:?}: {:?}", bounds(cx, "band-drag"));
        assert!(cx.debug_bounds("sidebar-head-drag").is_none_or(|b| b.size.width >= px(32.0)), "{os:?}");
    }
}

#[gpui_kit::test]
fn a_press_just_outside_a_band_button_drags_the_window_and_one_on_it_does_not(cx: &mut TestAppContext) {
    let (cx, view, calls, _dir) = open_view(cx, Os::Linux, Decorated::ByTheApp, WIDTH);
    open_tabs(cx, &view, &["n-plan", "n-ideas"]);
    for button in BAND_BUTTONS {
        let b = bounds(cx, button);
        for at in [point(b.center().x, b.top() - px(2.0)), point(b.center().x, b.bottom() + px(2.0)), point(b.right() + px(2.0), b.center().y)] {
            drag(cx, at);
            assert_eq!(*calls.borrow(), [WindowCall::Move], "{button}: a drag 2px outside at {at:?} moves the window");
            calls.borrow_mut().clear();
        }
        drag(cx, b.center());
        assert!(!calls.borrow().contains(&WindowCall::Move), "{button}: a drag on the button never moves the window");
        calls.borrow_mut().clear();
    }
}

#[gpui_kit::test]
fn on_macos_a_160_wide_sidebar_keeps_its_band_line_at_its_edge(cx: &mut TestAppContext) {
    let (cx, _view, _calls, _dir) = open_view_of(cx, Os::MacOs, Decorated::ByTheSystem, WIDTH, |dir| {
        write_sample_library(dir, NOW).expect("written");
        let file = dir.join(LIBRARY_FILE);
        let mut library: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("read")).expect("json");
        library["settings"]["sidebarWidth"] = serde_json::json!(160);
        std::fs::write(&file, library.to_string()).expect("written");
    });
    let sidebar = bounds(cx, "band-sidebar");
    assert_eq!(sidebar.size.width, px(160.0));
    assert_eq!(bounds(cx, "band-sidebar-line").right(), sidebar.right(), "the line stays at the sidebar's edge");
    assert!(bounds(cx, "toggle-list").right() <= sidebar.right(), "the toggles fit");
}

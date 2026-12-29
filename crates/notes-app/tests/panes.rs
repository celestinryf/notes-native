use std::time::Duration;

use gpui_kit::{Bounds, Decorations, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext, Tiling, VisualTestContext, point, px, size};
use notes_app::band::{Os, WindowCall};
use notes_app::library::sample_library;
use notes_app::panes::{EDITOR_MIN, LEAVE_DELAY, NARROW_W, PEEK_DELAY, PEEK_EDGE_PX, Panes, Peek, Resize, SidebarLayout, Widths, fit, is_narrow, near_edge, pane_budget};
use notes_app::theme::{CONTROL_H, S1, S2, S3, S4, S5};
use notes_app::toast::Action;
use notes_app::window::{FLOAT_LINE, NotesWindow};
use notes_core::model::Settings;
use notes_core::panes::Pane;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const WIDE: (f32, f32) = (1280.0, 800.0);
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

const SIDEBAR_PARTS: [&str; 16] = [
    "sidebar",
    "band-sidebar",
    "bar-toggles",
    "toggle-sidebar",
    "toggle-list",
    "traffic-lights",
    "views",
    "view-all",
    "view-pinned",
    "view-reminders",
    "view-trash",
    "folders-heading",
    "folder-tree",
    "tags-fold",
    "sidebar-float",
    "resizer-sidebar",
];

fn settings(sidebar_collapsed: bool, list_collapsed: bool, sidebar_width: i64, list_width: i64) -> Settings {
    Settings { sidebar_collapsed, list_collapsed, sidebar_width, list_width, ..Settings::default() }
}

fn defaults() -> Panes {
    Panes::new(&Settings::default())
}

fn with_settings(mut library: Value, patch: Value) -> Value {
    if let (Some(settings), Some(patch)) = (library.get_mut("settings").and_then(Value::as_object_mut), patch.as_object()) {
        for (key, value) in patch {
            settings.insert(key.clone(), value.clone());
        }
    }
    library
}

fn open_library(cx: &mut TestAppContext, library: Value, (w, h): (f32, f32)) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library);
    let opened = open_at(dir.path(), NOW);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx).for_os(Os::Linux));
    cx.simulate_resize(size(px(w), px(h)));
    cx.run_until_parked();
    (cx, view, dir)
}

fn open(cx: &mut TestAppContext, at: (f32, f32)) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    open_library(cx, sample_library(NOW), at)
}

fn close_home(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) {
    window.update_in(cx, |w, window, cx| w.close_dashboard(window, cx));
    cx.run_until_parked();
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.to_owned().leak())
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    drawn(cx, selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn keys(cx: &mut VisualTestContext, chord: &str) {
    cx.simulate_keystrokes(&chord.replace("primary", PRIMARY));
    cx.run_until_parked();
}

fn point_at(cx: &mut VisualTestContext, x: f32, y: f32) {
    cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
    cx.run_until_parked();
}

fn wait(cx: &mut VisualTestContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

fn click_at(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let at = bounds(cx, selector).center();
    click_at(cx, at);
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to_x: f32) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(point(px(to_x), from.y), Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(point(px(to_x), from.y), MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

fn double_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    for click_count in [1, 2] {
        cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count, first_mouse: false });
        cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count });
    }
    cx.run_until_parked();
}

fn panes(cx: &mut VisualTestContext, view: &Entity<NotesWindow>) -> Panes {
    view.read_with(cx, |v, _| v.panes().clone())
}

fn floating(cx: &mut VisualTestContext) -> bool {
    drawn(cx, "sidebar-float").is_some()
}

fn width(cx: &mut VisualTestContext, selector: &str) -> f32 {
    f32::from(bounds(cx, selector).size.width)
}

fn nothing_of_the_sidebar_is_on_screen(cx: &mut VisualTestContext, window: Bounds<Pixels>) {
    for part in SIDEBAR_PARTS {
        if let Some(part_bounds) = drawn(cx, part) {
            assert!(part_bounds.intersect(&window).size.width <= px(0.0) || part_bounds.intersect(&window).size.height <= px(0.0), "{part} {part_bounds:?} is inside the window");
        }
    }
}

fn open_q4_planning(cx: &mut VisualTestContext, view: &Entity<NotesWindow>) {
    view.update_in(cx, |v, window, cx| v.open_note("n-plan", false, window, cx));
    cx.run_until_parked();
}

#[test]
fn the_window_is_narrow_under_1000px_and_the_hover_zone_is_the_first_24px() {
    assert!(is_narrow(999.0));
    assert!(is_narrow(999.5));
    assert!(!is_narrow(NARROW_W));
    assert!(!is_narrow(1000.0));
    assert!(near_edge(0.0));
    assert!(near_edge(23.0));
    assert!(near_edge(23.99));
    assert!(!near_edge(PEEK_EDGE_PX));
    assert!(
        !near_edge(24.0),
        "a deliberate difference from notes-app, whose `clientX <= 24` also takes pixel column 24: the ticket asks for a zone 24px wide, x = 23 in and x = 24 out"
    );
    assert_eq!((PEEK_DELAY, LEAVE_DELAY), (Duration::from_millis(90), Duration::from_millis(350)));
}

#[test]
fn panes_start_from_the_saved_settings_clamped_to_their_limits() {
    let panes = Panes::new(&settings(true, true, 300, 400));
    assert!(panes.sidebar_collapsed());
    assert!(panes.list_collapsed());
    assert_eq!(panes.requested(), Widths { sidebar: 300, list: 400 });
    assert_eq!(Panes::new(&settings(false, false, 10, 10_000)).requested(), Widths { sidebar: 160, list: 560 });
    assert_eq!(defaults().requested(), Widths { sidebar: 232, list: 300 });
    assert_eq!(defaults().peek(), None);
}

#[test]
fn the_sidebar_floats_when_collapsed_or_narrow_and_docks_otherwise() {
    let mut panes = defaults();
    assert_eq!(panes.layout(1000.0), SidebarLayout::Docked);
    assert_eq!(panes.layout(999.0), SidebarLayout::Float);
    panes.toggle_sidebar(1280.0);
    assert!(panes.sidebar_collapsed());
    assert_eq!(panes.layout(1280.0), SidebarLayout::Float);
    assert_eq!(panes.peek(), None, "hiding it leaves nothing floating");
    panes.toggle_sidebar(1280.0);
    assert!(!panes.sidebar_collapsed());
    assert_eq!(panes.layout(1280.0), SidebarLayout::Docked);
}

#[test]
fn in_a_narrow_window_the_toggle_floats_the_sidebar_in_and_out_without_changing_the_saved_choice() {
    let mut panes = defaults();
    panes.toggle_sidebar(900.0);
    assert_eq!(panes.peek(), Some(Peek::Sticky));
    assert!(!panes.sidebar_collapsed());
    panes.toggle_sidebar(900.0);
    assert_eq!(panes.peek(), None);
    assert!(!panes.sidebar_collapsed());
}

#[test]
fn a_hover_never_replaces_a_sticky_float_and_a_docked_sidebar_cannot_float() {
    let mut panes = defaults();
    assert!(!panes.peek_sidebar(Peek::Hover, 1280.0), "a docked sidebar does not float");
    assert_eq!(panes.peek(), None);
    assert!(panes.peek_sidebar(Peek::Sticky, 900.0));
    assert!(!panes.peek_sidebar(Peek::Hover, 900.0));
    assert_eq!(panes.peek(), Some(Peek::Sticky));
    assert!(panes.unpeek());
    assert!(!panes.unpeek(), "there is nothing left to send away");
    assert!(panes.peek_sidebar(Peek::Hover, 900.0));
    assert!(panes.peek_sidebar(Peek::Sticky, 900.0), "a sticky float replaces a hover");
    assert_eq!(panes.peek(), Some(Peek::Sticky));
}

#[test]
fn widening_the_window_docks_the_sidebar_and_drops_the_float() {
    let mut panes = defaults();
    panes.peek_sidebar(Peek::Sticky, 900.0);
    panes.settle(900.0);
    assert_eq!(panes.peek(), Some(Peek::Sticky));
    panes.settle(1000.0);
    assert_eq!(panes.peek(), None);
    let mut hidden = Panes::new(&settings(true, false, 232, 300));
    hidden.peek_sidebar(Peek::Hover, 1280.0);
    hidden.settle(1280.0);
    assert_eq!(hidden.peek(), Some(Peek::Hover), "a hidden sidebar keeps floating at any width");
}

#[test]
fn the_list_hides_only_while_a_note_is_open() {
    let mut panes = defaults();
    panes.toggle_list();
    assert!(panes.list_collapsed());
    assert!(panes.list_hidden(true));
    assert!(!panes.list_hidden(false), "notes-app keeps the list while the editor is empty");
    panes.toggle_list();
    assert!(!panes.list_hidden(true));
}

#[test]
fn the_sidebar_toggle_names_what_it_does_in_each_layout() {
    let mut panes = defaults();
    assert_eq!(panes.sidebar_toggle_title(1280.0, Os::Windows), "Hide the sidebar (Ctrl+\\). Point at the window\u{2019}s left edge to bring it back.");
    assert_eq!(panes.sidebar_toggle_title(900.0, Os::Linux), "Hide the sidebar (Ctrl+\\)");
    panes.toggle_sidebar(1280.0);
    assert_eq!(panes.sidebar_toggle_title(1280.0, Os::Linux), "Keep the sidebar open (Ctrl+\\)");
    assert_eq!(panes.sidebar_toggle_title(1280.0, Os::MacOs), "Keep the sidebar open (Cmd+\\)");
    assert_eq!(panes.sidebar_toggle_title(900.0, Os::MacOs), "Hide the sidebar (Cmd+\\)");
}

#[test]
fn reset_puts_one_pane_back_to_its_default() {
    let mut panes = Panes::new(&settings(false, false, 400, 500));
    panes.reset(Pane::Sidebar);
    assert_eq!(panes.requested(), Widths { sidebar: 232, list: 500 });
    panes.reset(Pane::List);
    assert_eq!(panes.requested(), Widths { sidebar: 232, list: 300 });
}

#[test]
fn fitting_takes_room_from_the_list_first_then_from_the_sidebar() {
    assert_eq!(pane_budget(1280.0), 960);
    assert_eq!(pane_budget(300.0), 0);
    assert_eq!(pane_budget(1000.9), 1000 - EDITOR_MIN);
    assert_eq!(fit(420.0, 560.0, 1280.0, false), Widths { sidebar: 420, list: 540 });
    assert_eq!(fit(420.0, 560.0, 1000.0, false), Widths { sidebar: 420, list: 260 });
    assert_eq!(fit(420.0, 560.0, 800.0, false), Widths { sidebar: 260, list: 220 });
    assert_eq!(fit(420.0, 560.0, 760.0, false), Widths { sidebar: 220, list: 220 });
    assert_eq!(fit(420.0, 560.0, 400.0, false), Widths { sidebar: 160, list: 220 });
    assert_eq!(fit(420.0, 560.0, 760.0, true), Widths { sidebar: 420, list: 440 }, "a floating sidebar takes no room from the list");
    assert_eq!(fit(100.0, f64::NAN, 1280.0, false), Widths { sidebar: 160, list: 300 });
}

#[test]
fn a_drag_keeps_what_it_squeezed_out_of_the_other_pane() {
    let mut resize = Resize::new(Pane::Sidebar, Widths { sidebar: 232, list: 560 }, 232.0);
    assert_eq!(resize.pane(), Pane::Sidebar);
    assert_eq!(resize.moved(652.0, 1280.0, false), Widths { sidebar: 420, list: 540 });
    assert_eq!(resize.moved(232.0, 1280.0, false), Widths { sidebar: 232, list: 540 }, "as in notes-app, the list does not grow back during the same drag");
    let mut list = Resize::new(Pane::List, Widths { sidebar: 232, list: 300 }, 532.0);
    assert_eq!(list.moved(432.0, 1280.0, false), Widths { sidebar: 232, list: 220 });
    assert_eq!(list.moved(1531.0, 1280.0, false), Widths { sidebar: 232, list: 560 });
}

proptest! {
    #![proptest_config(Config { cases: 1024, rng_seed: RngSeed::Fixed(0x2026_1233), failure_persistence: None, ..Config::default() })]

    #[test]
    fn fitted_widths_stay_in_their_limits_and_fitting_twice_changes_nothing(sidebar in -1.0e6f64..1.0e6, list in -1.0e6f64..1.0e6, viewport in 0.0f32..5000.0, hidden in any::<bool>()) {
        let once = fit(sidebar, list, viewport, hidden);
        for (pane, width) in [(Pane::Sidebar, once.sidebar), (Pane::List, once.list)] {
            prop_assert!((pane.limits().min..=pane.limits().max).contains(&width));
        }
        prop_assert_eq!(fit(f64::from(once.sidebar), f64::from(once.list), viewport, hidden), once);
        let shown = if hidden { 0 } else { once.sidebar };
        let squeezed_out = once.list == Pane::List.limits().min && (hidden || once.sidebar == Pane::Sidebar.limits().min);
        prop_assert!(shown + once.list <= pane_budget(viewport) || squeezed_out);
        if once.list > Pane::List.limits().min || hidden {
            prop_assert_eq!(once.sidebar, Pane::Sidebar.clamp(sidebar), "the sidebar gives room only once the list is at its minimum");
        }
    }

    #[test]
    fn a_drag_moves_its_own_edge_by_the_pointer_within_the_limits(start in 160i32..=420, list in 220i32..=560, dx in -2000i32..2000) {
        let mut resize = Resize::new(Pane::Sidebar, Widths { sidebar: start, list }, 500.0);
        let moved = resize.moved(500.0 + dx as f32, 4000.0, false);
        prop_assert_eq!(moved.sidebar, Pane::Sidebar.clamp(f64::from(start + dx)));
        prop_assert_eq!(moved.list, list, "a wide window has room for both");
    }
}

#[gpui_kit::test]
fn ctrl_backslash_hides_the_sidebar_and_the_left_edge_floats_it_back(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, WIDE);
    let window = Bounds { origin: point(px(0.0), px(0.0)), size: size(px(WIDE.0), px(WIDE.1)) };
    assert!(drawn(cx, "band-sidebar").is_some() && drawn(cx, "toggle-sidebar").is_some());
    keys(cx, "primary-\\");
    assert!(panes(cx, &view).sidebar_collapsed());
    nothing_of_the_sidebar_is_on_screen(cx, window);
    assert_eq!(bounds(cx, "note-list").left(), px(0.0), "the list moves to the window's left edge");
    assert_eq!(width(cx, "editor"), WIDE.0 - 300.0);

    point_at(cx, 300.0, 300.0);
    point_at(cx, 24.0, 300.0);
    wait(cx, Duration::from_secs(1));
    assert!(!floating(cx), "x = 24 is outside the zone");
    nothing_of_the_sidebar_is_on_screen(cx, window);

    point_at(cx, 23.0, 300.0);
    assert!(!floating(cx), "it waits 90ms first");
    wait(cx, PEEK_DELAY);
    assert!(floating(cx), "x = 23 floats it in, over the note list");
    assert_eq!(panes(cx, &view).peek(), Some(Peek::Hover));
    assert!(panes(cx, &view).sidebar_collapsed(), "floating does not change the choice");
    let float = bounds(cx, "sidebar-float");
    assert_eq!(float.origin, point(px(8.0), px(8.0)), "an 8px margin from the window");
    assert_eq!(float.size, size(px(232.0), px(WIDE.1 - 16.0)));
    let header = bounds(cx, "toggle-sidebar");
    assert!(float.contains(&header.origin) && header.top() == px(15.0), "the same header, inside the float's 1px line, its toggle 6px down");
    assert!(drawn(cx, "toggle-list").is_some() && drawn(cx, "view-all").is_some(), "the same sidebar, with its header and its rows");
    assert_eq!(width(cx, "editor"), WIDE.0 - 300.0, "it floats over the page and moves nothing");

    keys(cx, "escape");
    assert!(!floating(cx), "Esc sends it away");
    nothing_of_the_sidebar_is_on_screen(cx, window);

    point_at(cx, 300.0, 300.0);
    point_at(cx, 10.0, 300.0);
    wait(cx, PEEK_DELAY);
    assert!(floating(cx));
    click(cx, "toggle-sidebar");
    assert!(!floating(cx));
    assert!(!panes(cx, &view).sidebar_collapsed(), "its toggle in the floating header docks it again");
    assert_eq!(width(cx, "sidebar"), 232.0);
    assert_eq!(bounds(cx, "toggle-sidebar").origin, point(px(0.0), px(6.0)));
}

#[gpui_kit::test]
fn the_floating_sidebar_leaves_350ms_after_the_pointer_does_and_stays_while_it_is_over_it(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, WIDE);
    keys(cx, "primary-\\");
    point_at(cx, 400.0, 300.0);
    point_at(cx, 5.0, 300.0);
    wait(cx, PEEK_DELAY);
    assert!(floating(cx));
    point_at(cx, 120.0, 300.0);
    wait(cx, Duration::from_secs(2));
    assert!(floating(cx), "it stays while the pointer is over it");
    point_at(cx, 600.0, 300.0);
    wait(cx, Duration::from_millis(340));
    assert!(floating(cx), "not before 350ms");
    wait(cx, Duration::from_millis(10));
    assert!(!floating(cx), "it leaves 350ms after the pointer");
    assert_eq!(panes(cx, &view).peek(), None);

    point_at(cx, 5.0, 300.0);
    wait(cx, PEEK_DELAY);
    assert!(floating(cx));
    point_at(cx, 600.0, 300.0);
    wait(cx, Duration::from_millis(200));
    point_at(cx, 120.0, 300.0);
    wait(cx, Duration::from_secs(1));
    assert!(floating(cx), "coming back in time keeps it");
}

#[gpui_kit::test]
fn a_click_outside_sends_the_floating_sidebar_away_and_a_click_inside_does_not(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, (900.0, 640.0));
    keys(cx, "primary-\\");
    assert_eq!(panes(cx, &view).peek(), Some(Peek::Sticky), "in a narrow window Ctrl+\\ floats it in");
    assert!(!panes(cx, &view).sidebar_collapsed());
    point_at(cx, 600.0, 300.0);
    wait(cx, Duration::from_secs(2));
    assert!(floating(cx), "a sidebar called by the toggle does not leave with the pointer");
    click(cx, "view-pinned");
    assert!(floating(cx), "a click inside keeps it");
    click_at(cx, point(px(600.0), px(300.0)));
    assert!(!floating(cx), "a click outside sends it away");
    keys(cx, "primary-\\");
    assert!(floating(cx));
    keys(cx, "primary-\\");
    assert!(!floating(cx), "the key sends it away again");
}

#[gpui_kit::test]
fn under_1000px_the_sidebar_floats_and_at_1000px_it_docks_without_changing_the_choice(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, (999.0, 700.0));
    assert!(drawn(cx, "band-sidebar").is_none() && drawn(cx, "sidebar").is_none(), "999px floats the sidebar");
    assert!(!panes(cx, &view).sidebar_collapsed());
    keys(cx, "primary-\\");
    assert!(floating(cx));
    assert!(!panes(cx, &view).sidebar_collapsed(), "calling it in does not change the choice");
    cx.simulate_resize(size(px(1000.0), px(700.0)));
    cx.run_until_parked();
    assert!(!floating(cx));
    assert_eq!(width(cx, "sidebar"), 232.0, "1000px docks it");
    assert_eq!(panes(cx, &view).peek(), None);
    cx.simulate_resize(size(px(999.0), px(700.0)));
    cx.run_until_parked();
    assert!(drawn(cx, "sidebar").is_none() && !floating(cx), "narrowing again hides it, with nothing floating");
    assert!(!panes(cx, &view).sidebar_collapsed());
}

#[gpui_kit::test]
fn dragging_the_sidebar_edge_resizes_it_within_its_limits_and_a_double_click_resets_it(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, WIDE);
    let handle = bounds(cx, "resizer-sidebar");
    assert_eq!(handle.size.width, px(8.0));
    assert_eq!(handle.center().x, px(232.0), "the handle straddles the sidebar's edge");
    assert_eq!((handle.top(), handle.bottom()), (px(0.0), px(WIDE.1)), "it runs the window's height, band included");
    drag(cx, point(px(232.0), px(400.0)), 100.0);
    assert_eq!(width(cx, "sidebar"), 160.0);
    assert_eq!(width(cx, "band-sidebar"), 160.0);
    assert_eq!(panes(cx, &view).requested().sidebar, 160);
    drag(cx, point(px(160.0), px(400.0)), 999.0);
    assert_eq!(width(cx, "sidebar"), 420.0);
    assert_eq!(bounds(cx, "note-list").left(), px(420.0));
    let handle = bounds(cx, "resizer-sidebar").center();
    double_click(cx, handle);
    assert_eq!(width(cx, "sidebar"), 232.0);
    assert_eq!(panes(cx, &view).requested().sidebar, 232);
}

#[gpui_kit::test]
fn dragging_the_list_edge_resizes_it_within_its_limits_and_a_double_click_resets_it(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, WIDE);
    assert_eq!(bounds(cx, "resizer-list").center().x, px(532.0));
    drag(cx, point(px(532.0), px(400.0)), 332.0);
    assert_eq!(width(cx, "note-list"), 220.0);
    drag(cx, point(px(452.0), px(400.0)), 232.0 + 999.0);
    assert_eq!(width(cx, "note-list"), 560.0);
    assert_eq!(width(cx, "editor"), WIDE.0 - 232.0 - 560.0);
    let handle = bounds(cx, "resizer-list").center();
    double_click(cx, handle);
    assert_eq!(width(cx, "note-list"), 300.0);
    assert_eq!(panes(cx, &view).requested(), Widths { sidebar: 232, list: 300 });
}

#[gpui_kit::test]
fn a_narrow_window_takes_room_from_the_list_before_the_editor_drops_under_320px(cx: &mut TestAppContext) {
    let library = with_settings(sample_library(NOW), json!({ "sidebarWidth": 420, "listWidth": 560 }));
    let (cx, view, _dir) = open_library(cx, library, (1100.0, 720.0));
    assert_eq!((width(cx, "sidebar"), width(cx, "note-list"), width(cx, "editor")), (420.0, 360.0, 320.0));
    assert_eq!(panes(cx, &view).requested(), Widths { sidebar: 420, list: 560 }, "the saved widths stay as they were");
    cx.simulate_resize(size(px(1280.0), px(720.0)));
    cx.run_until_parked();
    assert_eq!((width(cx, "sidebar"), width(cx, "note-list")), (420.0, 540.0));
}

#[gpui_kit::test]
fn the_floating_sidebar_keeps_its_resize_handle(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, WIDE);
    keys(cx, "primary-\\");
    assert!(drawn(cx, "resizer-sidebar").is_none());
    point_at(cx, 400.0, 300.0);
    point_at(cx, 5.0, 300.0);
    wait(cx, PEEK_DELAY);
    let float = bounds(cx, "sidebar-float");
    let handle = bounds(cx, "resizer-sidebar");
    assert_eq!(handle.center().x, float.right());
    assert_eq!((handle.top(), handle.bottom()), (float.top(), float.bottom()));
    drag(cx, handle.center(), f32::from(float.right()) + 60.0);
    assert_eq!(width(cx, "sidebar-float"), 292.0);
    wait(cx, Duration::from_secs(1));
    assert!(floating(cx), "the drag ends over the floating sidebar's edge");
    assert_eq!(panes(cx, &view).requested().sidebar, 292);
}

#[gpui_kit::test]
fn ctrl_shift_backslash_hides_and_shows_the_note_list(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, WIDE);
    open_q4_planning(cx, &view);
    keys(cx, "primary-shift-\\");
    assert!(drawn(cx, "note-list").is_none() && drawn(cx, "band-list").is_none() && drawn(cx, "resizer-list").is_none());
    assert_eq!(width(cx, "editor"), WIDE.0 - 232.0);
    keys(cx, "primary-shift-\\");
    assert_eq!(width(cx, "note-list"), 300.0);
    click(cx, "hide-list");
    assert!(drawn(cx, "note-list").is_none(), "the list head's cell hides it");
    click(cx, "toggle-list");
    assert_eq!(width(cx, "note-list"), 300.0, "the sidebar header's cell shows it");
}

#[gpui_kit::test]
fn the_list_stays_while_nothing_is_open_and_hides_once_a_note_opens(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, WIDE);
    keys(cx, "primary-shift-\\");
    assert!(panes(cx, &view).list_collapsed());
    assert!(drawn(cx, "note-list").is_none(), "Home is open");
    close_home(cx, &view);
    assert_eq!(width(cx, "note-list"), 300.0, "an empty editor keeps the list, as in notes-app");
    open_q4_planning(cx, &view);
    assert!(drawn(cx, "note-list").is_none());
}

#[gpui_kit::test]
fn the_window_starts_from_the_saved_pane_choices(cx: &mut TestAppContext) {
    let library = with_settings(sample_library(NOW), json!({ "sidebarCollapsed": true, "listCollapsed": true, "sidebarWidth": 300, "listWidth": 400 }));
    let (cx, view, _dir) = open_library(cx, library, WIDE);
    assert!(drawn(cx, "sidebar").is_none() && !floating(cx));
    close_home(cx, &view);
    assert_eq!(width(cx, "note-list"), 400.0, "the list stays until a note opens");
    open_q4_planning(cx, &view);
    assert!(drawn(cx, "note-list").is_none());
    keys(cx, "primary-\\");
    assert_eq!(width(cx, "sidebar"), 300.0);
}

#[gpui_kit::test]
fn the_cells_sit_top_left_in_the_band_and_the_hide_list_cell_at_the_list_heads_right(cx: &mut TestAppContext) {
    let (cx, _view, _dir) = open(cx, WIDE);
    let sidebar = bounds(cx, "toggle-sidebar");
    let list = bounds(cx, "toggle-list");
    assert_eq!(sidebar.origin, point(px(0.0), px(6.0)));
    assert_eq!(sidebar.size, size(px(32.0), px(27.0)), "a rounded button 6px down in the band");
    assert_eq!(list.left(), sidebar.right() + px(4.0));
    let hide = bounds(cx, "hide-list");
    assert_eq!(hide.size, size(px(32.0), px(27.0)));
    assert_eq!(hide.right(), px(232.0 + 300.0 - 1.0 - 8.0), "8px in from the list's hairline");
    assert_eq!(hide.top(), px(6.0));
}

#[gpui_kit::test]
fn the_cells_show_their_tooltips(cx: &mut TestAppContext) {
    let (cx, _view, _dir) = open(cx, WIDE);
    for cell in ["toggle-sidebar", "toggle-list", "hide-list", "resizer-sidebar"] {
        point_at(cx, 700.0, 400.0);
        wait(cx, Duration::from_secs(1));
        assert!(drawn(cx, "tooltip").is_none(), "{cell}");
        let at = bounds(cx, cell).center();
        point_at(cx, f32::from(at.x), f32::from(at.y));
        wait(cx, Duration::from_secs(1));
        assert!(drawn(cx, "tooltip").is_some(), "{cell} shows its tooltip");
    }
}

#[gpui_kit::test]
fn a_tooltip_pads_its_text_by_s2_across_and_s1_down(cx: &mut TestAppContext) {
    let (cx, _view, _dir) = open(cx, WIDE);
    let at = bounds(cx, "toggle-sidebar").center();
    point_at(cx, f32::from(at.x), f32::from(at.y));
    wait(cx, Duration::from_secs(1));
    let tip = bounds(cx, "tooltip");
    let text = bounds(cx, "tooltip-text");
    assert_eq!(text.left() - tip.left(), FLOAT_LINE + S2);
    assert_eq!(tip.right() - text.right(), FLOAT_LINE + S2);
    assert_eq!(text.top() - tip.top(), FLOAT_LINE + S1);
    assert_eq!(tip.bottom() - text.bottom(), FLOAT_LINE + S1);
}

#[gpui_kit::test]
fn no_tooltip_shows_while_the_pointer_is_away_from_the_cells(cx: &mut TestAppContext) {
    let (cx, _view, _dir) = open(cx, WIDE);
    point_at(cx, 700.0, 400.0);
    wait(cx, Duration::from_secs(1));
    assert!(drawn(cx, "tooltip").is_none());
    assert!(drawn(cx, "tooltip-text").is_none());
}

#[gpui_kit::test]
fn a_toast_pads_its_message_on_the_spacing_scale(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, WIDE);
    view.update(cx, |v, cx| v.show_toast("Saved a copy.", None, cx));
    cx.run_until_parked();
    let toast = bounds(cx, "toast");
    let message = bounds(cx, "toast-message");
    assert_eq!(message.left() - toast.left(), FLOAT_LINE + S4);
    assert_eq!(toast.right() - message.right(), FLOAT_LINE + S4);
    assert_eq!(message.top() - toast.top(), FLOAT_LINE + S2);
    assert_eq!(WIDE.1 - f32::from(toast.bottom()), f32::from(S5));
}

#[gpui_kit::test]
fn a_toast_with_an_action_keeps_s2_after_its_button(cx: &mut TestAppContext) {
    let (cx, view, _dir) = open(cx, WIDE);
    view.update(cx, |v, cx| v.show_toast("Moved to the trash.", Some(Action::new("Undo", |_, _| {})), cx));
    cx.run_until_parked();
    let toast = bounds(cx, "toast");
    let message = bounds(cx, "toast-message");
    let action = bounds(cx, "toast-action");
    assert_eq!(action.left() - message.right(), S3);
    assert_eq!(toast.right() - action.right(), FLOAT_LINE + S2);
    assert_eq!(action.size.height, CONTROL_H);
}

#[gpui_kit::test]
fn the_floating_header_does_not_move_the_window(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &sample_library(NOW));
    let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let record = calls.clone();
    let opened = open_at(dir.path(), NOW);
    let (_view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx).for_os(Os::Linux).with_window_calls(move |call, _| record.borrow_mut().push(call)));
    let handle = cx.update(|window, _| window.window_handle());
    cx.simulate_window_decorations_change(handle, Decorations::Client { tiling: Tiling::default() });
    cx.simulate_resize(size(px(WIDE.0), px(WIDE.1)));
    cx.run_until_parked();
    keys(cx, "primary-\\");
    point_at(cx, 400.0, 300.0);
    point_at(cx, 5.0, 300.0);
    wait(cx, PEEK_DELAY);
    let header = bounds(cx, "toggle-list");
    let empty = point(header.right() + px(60.0), header.center().y);
    cx.simulate_mouse_down(empty, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(point(empty.x + px(16.0), empty.y), Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(point(empty.x + px(16.0), empty.y), MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert!(!calls.borrow().contains(&WindowCall::Move), "{:?}", calls.borrow());
    let band = point(px(600.0), px(20.0));
    cx.simulate_mouse_down(band, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(point(band.x + px(16.0), band.y), Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(point(band.x + px(16.0), band.y), MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert!(calls.borrow().contains(&WindowCall::Move), "the band still moves the window");
}

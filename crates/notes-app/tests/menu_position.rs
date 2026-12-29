use std::path::Path;
use std::sync::Arc;

use gpui_kit::{Bounds, Entity, EntityInputHandler as _, Modifiers, MouseButton, Pixels, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size};
use notes_app::inline_menu::INLINE_MENU_GAP;
use notes_app::library::{OpenLibrary, open};
use notes_app::live::LiveNote;
use notes_app::math_popover::GAP as POPOVER_GAP;
use notes_app::theme::{CARET_W, S2};
use notes_app::window::NotesWindow;
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const WIDE: (f32, f32) = (1280.0, 800.0);
const NEAR: f32 = 2.0;
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
const SHORT: &str = "Ask the neighbour about the fence.\n\n";

struct Page<'a> {
    cx: &'a mut VisualTestContext,
    window: Entity<NotesWindow>,
    live: Entity<LiveNote>,
    _dir: tempfile::TempDir,
}

fn note(id: &str, body: &str) -> Value {
    json!({ "id": id, "title": id, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 3_600_000, "updatedAt": NOW - 300_000 })
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn paragraphs(count: usize) -> String {
    (0..count).map(|i| format!("Paragraph {i}\n\n")).collect()
}

impl<'a> Page<'a> {
    fn open(cx: &'a mut TestAppContext, body: &str, settings: Value, (w, h): (f32, f32)) -> Self {
        cx.update(gpui_kit::init);
        let dir = tempfile::tempdir().expect("a scratch folder");
        write(dir.path(), &json!({ "schemaVersion": 1, "settings": settings, "folders": [], "vaults": [], "notes": [note("n1", body), note("Groceries", "- Milk")] }));
        let opened = writable(dir.path());
        let (window, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
        cx.simulate_resize(size(px(w), px(h)));
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        window.update_in(cx, |w, window, cx| w.open_note("n1", false, window, cx));
        cx.run_until_parked();
        let view = window.read_with(cx, |w, _| w.note_view().clone());
        let live = view.read_with(cx, |v, _| v.live_note().cloned()).expect("a writable Markdown note opens rendered");
        live.update_in(cx, |live, window, cx| live.focus(window, cx));
        cx.run_until_parked();
        Self { cx, window, live, _dir: dir }
    }

    fn short(cx: &'a mut TestAppContext, settings: Value) -> Self {
        Self::open(cx, SHORT, settings, WIDE)
    }

    fn text(&mut self) -> String {
        self.live.read_with(self.cx, |l, _| l.text().to_owned())
    }

    fn caret_after(&mut self, find: &str) {
        let at = self.text().find(find).unwrap_or_else(|| panic!("{find} is in the note")) + find.len();
        self.live.update(self.cx, |live, cx| live.set_selection(at..at, cx));
        self.cx.run_until_parked();
    }

    fn type_at_end(&mut self, typed: &str) {
        let at = self.text().len();
        self.live.update(self.cx, |live, cx| live.set_selection(at..at, cx));
        self.cx.run_until_parked();
        self.type_text(typed);
    }

    fn type_text(&mut self, typed: &str) {
        self.cx.simulate_input(typed);
        self.cx.run_until_parked();
    }

    fn keys(&mut self, chord: &str) {
        self.cx.simulate_keystrokes(&chord.replace("primary", PRIMARY));
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.cx.debug_bounds(selector.to_owned().leak())
    }

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        self.drawn(selector).unwrap_or_else(|| panic!("{selector} is drawn"))
    }

    fn told_to_input_methods(&mut self, back: usize) -> Bounds<Pixels> {
        self.live.update_in(self.cx, |live, window, cx| {
            let caret = live.selected_text_range(true, window, cx).expect("a caret").range.end;
            live.bounds_for_range(caret - back..caret, Bounds::default(), window, cx).expect("the caret's line is drawn")
        })
    }

    fn trigger(&mut self) -> Bounds<Pixels> {
        let typed = self.live.read_with(self.cx, |l, _| l.menu().map(|m| (m.trigger.typed().encode_utf16().count(), m.trigger.range.start)));
        let (back, start) = typed.expect("the menu is open");
        let line = self.told_to_input_methods(back);
        let inside = point(line.left() + px(1.0), line.center().y);
        assert_eq!(self.live.read_with(self.cx, |l, _| l.index_at(inside)), Some(start), "a click at {inside:?} lands on the trigger");
        line
    }

    fn menu_is_below(&mut self, when: &str) {
        let (menu, at) = (self.bounds("inline-menu"), self.trigger());
        let (dx, dy) = (f32::from(menu.left() - at.left()), f32::from(menu.top() - at.bottom() - INLINE_MENU_GAP));
        assert!(dx.abs() <= NEAR && dy.abs() <= 1.0, "{when}: the menu is {dx} px right of the trigger and {dy} px below its place");
    }

    fn menu_is_above(&mut self, when: &str) {
        let (menu, at) = (self.bounds("inline-menu"), self.trigger());
        let (dx, dy) = (f32::from(menu.left() - at.left()), f32::from(menu.bottom() - at.top() + INLINE_MENU_GAP));
        assert!(dx.abs() <= NEAR && dy.abs() <= 1.0, "{when}: the menu is {dx} px right of the trigger and {dy} px below its place");
    }

    fn menu_is_above_or_fits(&mut self, when: &str) {
        let (menu, at) = (self.bounds("inline-menu"), self.trigger());
        if at.bottom() + INLINE_MENU_GAP + menu.size.height > px(WIDE.1) { self.menu_is_above(when) } else { self.menu_is_below(when) }
    }

    fn popover_is_below(&mut self, formula: &str, when: &str) {
        let (popover, at) = (self.bounds("math-popover"), self.bounds(formula));
        let (dx, dy) = (f32::from(popover.left() - at.left()), f32::from(popover.top() - at.bottom() - POPOVER_GAP));
        assert!(dx.abs() <= NEAR && dy.abs() <= 1.0, "{when}: the popover is {dx} px right of the formula and {dy} px below its place");
    }

    fn resize(&mut self, w: f32, h: f32) {
        self.cx.simulate_resize(size(px(w), px(h)));
        self.cx.run_until_parked();
    }

    fn scroll(&mut self, dy: f32) {
        let position = self.bounds("rendered-view").origin + point(px(4.0), px(4.0));
        self.cx.simulate_event(ScrollEvent { position, delta: ScrollDelta::Pixels(point(px(0.0), px(dy))), ..ScrollEvent::default() });
        self.cx.run_until_parked();
    }

    fn drag(&mut self, handle: &str, by: f32) {
        let from = self.bounds(handle).center();
        let to = point(from.x + px(by), from.y);
        self.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        self.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        self.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        self.cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn the_menu_opens_right_below_the_slash_with_both_panes_docked(cx: &mut TestAppContext) {
    let mut page = Page::short(cx, json!({}));
    page.type_at_end("/");
    page.menu_is_below("on the first letter");
    page.type_text("he");
    page.menu_is_below("after a query");
}

#[gpui_kit::test]
fn the_menu_is_right_in_the_same_frame_the_note_opens(cx: &mut TestAppContext) {
    let mut page = Page::short(cx, json!({}));
    page.window.update_in(page.cx, |w, window, cx| {
        w.open_note("Groceries", false, window, cx);
        w.toggle_sidebar(window, cx);
        let Some(live) = w.note_view().read(cx).live_note().cloned() else { return };
        live.update(cx, |live, cx| {
            let end = live.text().len();
            live.set_selection(end..end, cx);
            live.focus(window, cx);
            live.type_text("\n\n/", cx);
        });
    });
    page.cx.run_until_parked();
    page.live = page.window.read_with(page.cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the second note is live");
    page.menu_is_below("typed before the note was ever drawn");
}

#[gpui_kit::test]
fn the_menu_stays_on_the_slash_while_the_panes_move(cx: &mut TestAppContext) {
    let mut page = Page::short(cx, json!({}));
    page.type_at_end("/");
    let docked = page.bounds("inline-menu").left();
    page.window.update_in(page.cx, |w, window, cx| w.toggle_sidebar(window, cx));
    page.cx.run_until_parked();
    page.menu_is_below("with the sidebar hidden");
    assert!(page.bounds("inline-menu").left() < docked, "the text moved left, and the menu with it");
    page.window.update_in(page.cx, |w, window, cx| w.toggle_sidebar(window, cx));
    page.cx.run_until_parked();
    page.menu_is_below("with the sidebar back");
    for (handle, by) in [("resizer-sidebar", 60.0), ("resizer-list", -70.0), ("resizer-list", 110.0)] {
        page.drag(handle, by);
        page.menu_is_below(&format!("after {handle} moved by {by}"));
    }
}

#[gpui_kit::test]
fn the_menu_is_on_the_slash_with_the_panes_hidden_or_other_widths(cx: &mut TestAppContext) {
    let mut page = Page::short(cx, json!({ "sidebarCollapsed": true, "listCollapsed": true }));
    page.type_at_end("/");
    page.menu_is_below("with both panes hidden");
}

#[gpui_kit::test]
fn the_menu_is_on_the_slash_with_saved_widths(cx: &mut TestAppContext) {
    let mut page = Page::short(cx, json!({ "sidebarWidth": 300, "listWidth": 420 }));
    page.type_at_end("/");
    page.menu_is_below("with wide panes");
}

#[gpui_kit::test]
fn the_menu_is_on_the_slash_in_a_narrow_window_with_the_sidebar_floating(cx: &mut TestAppContext) {
    let mut page = Page::open(cx, SHORT, json!({}), (900.0, 640.0));
    page.type_at_end("/");
    page.menu_is_below("in a narrow window");
    page.window.update_in(page.cx, |w, window, cx| w.peek_sidebar(notes_app::panes::Peek::Sticky, window, cx));
    page.cx.run_until_parked();
    assert!(page.drawn("sidebar-float").is_some(), "the sidebar floats over the note");
    page.menu_is_below("with the sidebar floating");
}

#[gpui_kit::test]
fn the_menu_goes_above_the_last_line_when_there_is_no_room_below(cx: &mut TestAppContext) {
    let mut page = Page::open(cx, &paragraphs(20), json!({}), WIDE);
    page.type_at_end("/");
    page.menu_is_above("on the last line of the note");
    let at = page.trigger();
    let note = page.bounds("rendered-view");
    assert!(note.contains(&at.center()), "the line {at:?} is in view in {note:?}");
    page.type_text("hea");
    page.menu_is_above_or_fits("after a query made it shorter");
}

#[gpui_kit::test]
fn the_menu_opens_below_the_first_line(cx: &mut TestAppContext) {
    let mut page = Page::open(cx, &paragraphs(60), json!({}), WIDE);
    page.caret_after("Paragraph 0");
    page.type_text(" /");
    page.menu_is_below("on the first line");
}

#[gpui_kit::test]
fn the_menu_slides_left_at_the_right_edge(cx: &mut TestAppContext) {
    let mut page = Page::open(cx, &format!("{SHORT}Go"), json!({ "sidebarCollapsed": true, "listCollapsed": true }), (560.0, 640.0));
    let right = page.bounds("rendered-view").right();
    while page.told_to_input_methods(0).left() < right - px(110.0) {
        page.type_at_end(" go");
    }
    page.type_at_end(" /");
    let (menu, at) = (page.bounds("inline-menu"), page.trigger());
    assert_eq!(menu.right(), px(560.0) - S2, "the menu keeps its margin");
    assert!(menu.left() < at.left() && (menu.top() - at.bottom() - INLINE_MENU_GAP).abs() <= px(1.0), "{menu:?} under {at:?}");
}

fn grow_until_it_wraps(cx: &mut TestAppContext, body: &str, trigger: &str) {
    let mut page = Page::open(cx, body, json!({ "sidebarCollapsed": true, "listCollapsed": true }), WIDE);
    let first = page.live.read_with(page.cx, |l, _| l.point_for(0)).expect("the first letter is drawn");
    for _ in 0..200 {
        page.type_at_end(&format!(" {trigger}"));
        page.menu_is_below("on a long line");
        let at = page.trigger();
        if at.top() > first.y {
            assert_eq!(at.left(), first.x, "the trigger starts the second line");
            return;
        }
        page.keys(&vec!["backspace"; trigger.len() + 1].join(" "));
        page.type_text("a");
    }
    panic!("the trigger never reached the second line");
}

#[gpui_kit::test]
fn the_menu_follows_brackets_that_wrapped_to_the_next_line(cx: &mut TestAppContext) {
    grow_until_it_wraps(cx, "Go", "[[");
}

#[gpui_kit::test]
fn the_menu_follows_a_slash_that_wrapped_in_a_line_with_a_formula(cx: &mut TestAppContext) {
    grow_until_it_wraps(cx, "Falls $x$ after", "/");
}

#[gpui_kit::test]
fn the_menu_is_on_the_slash_in_a_list_a_quote_a_heading_and_a_table_cell(cx: &mut TestAppContext) {
    let body = "- Milk\n  - Oat\n\n> Quoted\n\n## Heading\n\n| a | b |\n| --- | ---: |\n| one | two |\n\nEnd.";
    let mut page = Page::open(cx, body, json!({}), WIDE);
    for place in ["Milk", "Oat", "Quoted", "Heading", "one", "two", "End."] {
        page.caret_after(place);
        page.type_text(" /");
        page.menu_is_below(place);
        page.keys("escape");
        page.type_text(".");
    }
}

#[gpui_kit::test]
fn the_menu_is_on_the_slash_in_a_line_with_a_formula(cx: &mut TestAppContext) {
    let mut page = Page::open(cx, "Falls $x$ after some time and then stops.", json!({}), WIDE);
    page.caret_after("some time");
    page.type_text(" /");
    page.menu_is_below("after a formula");
}

#[gpui_kit::test]
fn the_menu_follows_the_slash_when_the_note_scrolls(cx: &mut TestAppContext) {
    let mut page = Page::open(cx, &paragraphs(60), json!({}), WIDE);
    page.caret_after("Paragraph 6");
    page.type_text(" /");
    page.menu_is_below("before the scroll");
    let before = page.bounds("inline-menu").top();
    page.scroll(-120.0);
    page.menu_is_below("after the scroll");
    assert_eq!(before - page.bounds("inline-menu").top(), px(120.0));
    page.scroll(80.0);
    page.menu_is_below("after a scroll back");
}

#[gpui_kit::test]
fn the_menu_stays_in_the_note_when_its_slash_scrolls_out(cx: &mut TestAppContext) {
    let mut page = Page::open(cx, &paragraphs(60), json!({}), WIDE);
    page.caret_after("Paragraph 2");
    page.type_text(" /");
    page.scroll(-400.0);
    let (menu, note) = (page.bounds("inline-menu"), page.bounds("rendered-view"));
    assert!(menu.top() >= note.top(), "{menu:?} is not over the band above {note:?}");
    page.scroll(-4000.0);
    let menu = page.bounds("inline-menu");
    assert!(menu.top() >= note.top() && menu.bottom() <= px(WIDE.1), "{menu:?} is still in {note:?}");
    page.scroll(9000.0);
    page.menu_is_below("back at the top");
    page.keys("enter");
    assert!(page.text().contains("# Paragraph 2"), "the menu still answers its keys");
}

#[gpui_kit::test]
fn the_menu_waits_at_the_edge_when_a_tall_block_hides_the_line_of_its_slash(cx: &mut TestAppContext) {
    let lines: Vec<String> = (0..400).map(|i| format!("Line {i}.")).collect();
    let mut page = Page::open(cx, &lines.join("\n"), json!({}), WIDE);
    let note = page.bounds("rendered-view");
    page.caret_after("Line 3.");
    page.type_text(" /");
    page.scroll(-300.0);
    assert_eq!(page.bounds("inline-menu").top(), note.top() + INLINE_MENU_GAP, "the line is above {note:?}");
    page.keys("escape");
    page.caret_after("Line 175.");
    page.type_text(" /");
    assert_eq!(page.bounds("inline-menu").bottom(), note.bottom() - INLINE_MENU_GAP, "the line is below {note:?}");
}

#[gpui_kit::test]
fn the_menu_follows_the_slash_when_the_window_gets_smaller(cx: &mut TestAppContext) {
    let mut page = Page::short(cx, json!({}));
    page.type_at_end("/");
    for (w, h) in [(1100.0, 700.0), (900.0, 640.0), (1280.0, 800.0)] {
        page.resize(w, h);
        page.menu_is_below(&format!("at {w} by {h}"));
    }
    page.resize(840.0, 330.0);
    let menu = page.bounds("inline-menu");
    assert!(menu.top() >= px(0.0) && menu.bottom() <= px(330.0), "{menu:?} fits the small window");
}

#[gpui_kit::test]
fn the_note_picker_opens_right_below_its_brackets(cx: &mut TestAppContext) {
    let mut page = Page::open(cx, "See the list.", json!({}), WIDE);
    page.type_at_end(" [[gro");
    page.menu_is_below("with a query");
    page.window.update_in(page.cx, |w, window, cx| w.toggle_sidebar(window, cx));
    page.cx.run_until_parked();
    page.menu_is_below("with the sidebar hidden");
}

#[gpui_kit::test]
fn the_formula_popover_opens_and_stays_right_below_its_formula(cx: &mut TestAppContext) {
    let body = format!("Falls $x + y$ after some time.\n\n{}", paragraphs(60));
    let mut page = Page::open(cx, &body, json!({}), WIDE);
    let at = body.find("$x").expect("the formula");
    let formula = format!("rendered-formula-{at}");
    assert!(page.live.update_in(page.cx, |live, window, cx| live.edit_formula_at(at, window, cx)));
    page.cx.run_until_parked();
    page.popover_is_below(&formula, "when it opens");
    page.window.update_in(page.cx, |w, window, cx| w.toggle_sidebar(window, cx));
    page.cx.run_until_parked();
    page.popover_is_below(&formula, "with the sidebar hidden");
    page.resize(1000.0, 700.0);
    page.popover_is_below(&formula, "in a smaller window");
    page.scroll(-24.0);
    page.popover_is_below(&formula, "after a scroll");
    page.scroll(-3000.0);
    assert!(page.drawn("math-popover").is_some(), "the popover keeps the typing while its formula is out of view");
    assert!(page.live.read_with(page.cx, |l, cx| l.math_popover().is_some_and(|p| p.read(cx).is_open())));
}

#[gpui_kit::test]
fn the_formula_popover_goes_above_near_the_bottom_and_slides_left_at_the_right_edge(cx: &mut TestAppContext) {
    let body = format!("{}Falls $x$ here.\n\nThen it goes on and on and on $y$.", paragraphs(6));
    let mut page = Page::open(cx, &body, json!({ "sidebarCollapsed": true, "listCollapsed": true }), (560.0, 520.0));
    let edit = |page: &mut Page, find: &str| {
        let at = body.find(find).expect("the formula");
        assert!(page.live.update_in(page.cx, |live, window, cx| live.edit_formula_at(at, window, cx)));
        page.cx.run_until_parked();
        (page.bounds("math-popover"), page.bounds(&format!("rendered-formula-{at}")))
    };
    let (popover, formula) = edit(&mut page, "$x$");
    assert!((popover.bottom() - formula.top() + POPOVER_GAP).abs() <= px(1.0), "{popover:?} ends above {formula:?}");
    let (popover, formula) = edit(&mut page, "$y$");
    assert_eq!(popover.right(), px(560.0) - S2, "the popover keeps its margin");
    assert!((popover.bottom() - formula.top() + POPOVER_GAP).abs() <= px(1.0), "{popover:?} ends above {formula:?}");
}

#[gpui_kit::test]
fn the_formula_popover_shows_even_when_finishing_another_formula_scrolls_the_note(cx: &mut TestAppContext) {
    let body = format!("{}Falls $x$ here.\n\nThen $y$.", paragraphs(40));
    let mut page = Page::open(cx, &body, json!({}), WIDE);
    page.live.update(page.cx, |live, cx| live.scroll_to_end(cx));
    page.cx.run_until_parked();
    for find in ["$x$", "$y$"] {
        let at = body.find(find).expect("the formula");
        let formula = page.bounds(&format!("rendered-formula-{at}"));
        page.cx.simulate_click(formula.center(), Modifiers::default());
        page.cx.run_until_parked();
        let popover = page.bounds("math-popover");
        assert!((popover.bottom() - formula.top() + POPOVER_GAP).abs() <= px(1.0), "{popover:?} opens where {find} was clicked, at {formula:?}");
    }
}

#[gpui_kit::test]
fn the_menu_and_a_new_formula_show_when_typing_pushes_the_line_to_the_bottom_edge(cx: &mut TestAppContext) {
    let tall: Vec<String> = (0..200).map(|i| format!("Line {i}.")).collect();
    let mut page = Page::open(cx, &format!("{}\n\nOne\n\nTwo", tall.join(" ")), json!({}), WIDE);
    page.type_at_end(" ");
    page.live.update(page.cx, |live, cx| live.scroll_to_end(cx));
    page.cx.run_until_parked();
    let note = page.bounds("rendered-view");
    page.type_text("/");
    let menu = page.bounds("inline-menu");
    assert!(note.contains(&menu.center()), "{menu:?} shows in {note:?}");
    page.type_text("formula");
    page.keys("enter");
    let popover = page.bounds("math-popover");
    assert!(note.contains(&popover.center()), "{popover:?} shows in {note:?}");
}

#[gpui_kit::test]
fn a_new_formula_from_the_menu_has_its_popover_below_it(cx: &mut TestAppContext) {
    let mut page = Page::short(cx, json!({}));
    page.type_at_end("/formula");
    page.keys("enter");
    let at = page.text().find("$$").expect("the block formula");
    page.popover_is_below(&format!("rendered-formula-{at}"), "for a new block");
}

#[gpui_kit::test]
fn a_read_only_note_opens_no_picker(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [note("n1", SHORT)] }));
    let opened = open_at(dir.path(), NOW);
    let (window, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    window.update_in(cx, |w, window, cx| w.open_note("n1", false, window, cx));
    cx.simulate_input("[[");
    cx.run_until_parked();
    assert!(cx.debug_bounds("inline-menu").is_none());
}

#[gpui_kit::test]
fn input_methods_are_told_where_the_caret_is_after_the_panes_move(cx: &mut TestAppContext) {
    let mut page = Page::short(cx, json!({}));
    page.type_at_end("ni");
    page.live.update_in(page.cx, |live, window, cx| live.replace_and_mark_text_in_range(None, "hao", Some(3..3), window, cx));
    page.cx.run_until_parked();
    for move_panes in [false, true, true] {
        if move_panes {
            page.window.update_in(page.cx, |w, window, cx| w.toggle_sidebar(window, cx));
            page.cx.run_until_parked();
        }
        let text = page.text();
        let start = text.len() - "hao".len();
        let told = page.told_to_input_methods(3);
        let shown = page.live.read_with(page.cx, |l, _| l.point_for(start)).expect("the marked text is drawn");
        assert_eq!((told.left(), told.center().y, told.size.width), (shown.x, shown.y, CARET_W));
        let note = page.bounds("rendered-view");
        assert!(note.contains(&told.center()), "{told:?} is counted from the window and lies in {note:?}");
    }
}

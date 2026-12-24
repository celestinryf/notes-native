use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::{Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext, px, size};
use notes_app::library::{OpenLibrary, open};
use notes_app::live::LiveNote;
use notes_app::math_popover::{HINT, MathCheck, MathPopover};
use notes_app::math_view::Formula;
use notes_app::window::NotesWindow;
use notes_core::math::{block_latex_for_saving, inline_latex_for_saving, math_source};
use notes_core::math_edit::FormulaKind;
use notes_core::math_engine::{MathEngine, MathNode};
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const PHYSICS: &str = "Falls $d = \\tfrac{1}{2} g t^2$ after $t$ s.\n\n$$\nv^2 = u^2 + 2as\n$$\n\nEnd.";

fn note(id: &str, body: &str) -> Value {
    json!({ "id": id, "title": id, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 3_600_000, "updatedAt": NOW - 300_000 })
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn window_on<'a>(cx: &'a mut TestAppContext, body: &str, read_only: bool) -> (&'a mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [note("n1", body)] }));
    let opened = if read_only { open_at(dir.path(), NOW) } else { writable(dir.path()) };
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    view.update_in(cx, |w, window, cx| w.open_note("n1", false, window, cx));
    cx.run_until_parked();
    (cx, view, dir)
}

fn live_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<LiveNote> {
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    let live = view.read_with(cx, |v, _| v.live_note().cloned()).expect("a writable Markdown note opens rendered");
    live.update_in(cx, |live, window, cx| live.focus(window, cx));
    cx.run_until_parked();
    live
}

fn text(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> String {
    live.read_with(cx, |l, _| l.text().to_owned())
}

fn popover(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> Entity<MathPopover> {
    live.read_with(cx, |l, _| l.math_popover().cloned()).expect("the popover was made")
}

fn is_open(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> bool {
    live.read_with(cx, |l, cx| l.math_popover().is_some_and(|p| p.read(cx).is_open()))
}

fn open_at_text(cx: &mut VisualTestContext, live: &Entity<LiveNote>, find: &str) -> usize {
    let at = text(cx, live).find(find).unwrap_or_else(|| panic!("{find} is in the note"));
    let opened = live.update_in(cx, |live, window, cx| live.edit_formula_at(at, window, cx));
    assert!(opened, "a formula starts at {at}");
    cx.run_until_parked();
    at
}

fn field(cx: &mut VisualTestContext, live: &Entity<LiveNote>) -> String {
    let popover = popover(cx, live);
    popover.read_with(cx, |p, cx| p.value(cx))
}

fn set_field(cx: &mut VisualTestContext, live: &Entity<LiveNote>, latex: &str) {
    let popover = popover(cx, live);
    popover.update_in(cx, |p, window, cx| p.set_text(latex, window, cx));
    cx.run_until_parked();
}

fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn drawn_at(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.to_owned().leak())
}

fn has_danger(node: &MathNode) -> bool {
    let styled = node.style.get("color").is_some_and(|c| c == "var(--danger)") || node.attributes.get("style").is_some_and(|s| s.contains("var(--danger)"));
    styled || node.children.iter().any(has_danger)
}

#[gpui_kit::test]
fn a_click_on_a_formula_opens_the_popover_under_it_with_its_tex(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, PHYSICS, false);
    let live = live_of(cx, &window);
    let at = text(cx, &live).find("$d").expect("the first formula");
    let formula = drawn_at(cx, &format!("rendered-formula-{at}")).expect("the formula is drawn as a formula you can click");
    cx.simulate_click(formula.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(is_open(cx, &live), "the click opens the popover");
    assert_eq!(field(cx, &live), "d = \\tfrac{1}{2} g t^2");
    assert_eq!(popover(cx, &live).read_with(cx, |p, _| p.kind()), FormulaKind::Inline);
    let shown = drawn_at(cx, "math-popover").expect("the popover is drawn");
    assert!(shown.top() >= formula.bottom(), "the popover sits below the formula: {shown:?} under {formula:?}");
    assert!(drawn_at(cx, "math-hint").is_some() && drawn_at(cx, "math-error").is_none(), "{HINT}");
    assert_eq!(text(cx, &live), PHYSICS, "opening changes nothing");
}

#[gpui_kit::test]
fn a_read_only_note_has_no_formula_to_click(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = window_on(cx, PHYSICS, true);
    assert!(drawn_at(cx, "rendered-math-inline").is_some(), "the formulas are drawn");
    assert!(drawn_at(cx, "rendered-formula-6").is_none(), "but not as something to edit");
}

#[gpui_kit::test]
fn editing_updates_the_preview_and_done_saves_byte_for_byte(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, PHYSICS, false);
    let live = live_of(cx, &window);
    let at = open_at_text(cx, &live, "$t$");
    let typed = "t  \n + 1 $";
    set_field(cx, &live, typed);
    let saved = math_source(&inline_latex_for_saving(typed), false);
    let expected = PHYSICS.replacen("$t$", &saved, 1);
    assert_eq!(text(cx, &live), expected, "the note shows the edit while it is typed");
    assert!(drawn_at(cx, &format!("rendered-formula-{at}")).is_some(), "the preview is drawn as a formula, not as its TeX");
    assert!(!live.read_with(cx, |l, _| l.can_undo()), "a preview is not a step to undo");
    keys(cx, "enter");
    assert!(!is_open(cx, &live), "Enter finishes");
    assert_eq!(text(cx, &live), expected, "the saved text is notes-app's");
    live.update(cx, |l, cx| l.undo(cx));
    cx.run_until_parked();
    assert_eq!(text(cx, &live), PHYSICS, "one undo takes the whole edit back");
    assert!(!live.read_with(cx, |l, _| l.can_undo()), "the edit was one step");
}

#[gpui_kit::test]
fn a_block_saves_its_lines_and_shift_enter_adds_a_line(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, PHYSICS, false);
    let live = live_of(cx, &window);
    open_at_text(cx, &live, "$$\n");
    assert_eq!(popover(cx, &live).read_with(cx, |p, _| p.kind()), FormulaKind::Block);
    assert_eq!(field(cx, &live), "v^2 = u^2 + 2as");
    keys(cx, "shift-enter a");
    assert!(is_open(cx, &live), "Shift+Enter stays in the field");
    assert_eq!(field(cx, &live), "v^2 = u^2 + 2as\na");
    let done = drawn_at(cx, "math-done").expect("the Done button is drawn");
    cx.simulate_click(done.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(!is_open(cx, &live));
    let saved = format!("$${}$$", block_latex_for_saving("v^2 = u^2 + 2as\na"));
    assert_eq!(text(cx, &live), PHYSICS.replacen("$$\nv^2 = u^2 + 2as\n$$", &saved, 1));
}

#[gpui_kit::test]
fn a_mistake_shows_the_error_line_and_turns_the_formula_the_danger_colour(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, PHYSICS, false);
    let live = live_of(cx, &window);
    open_at_text(cx, &live, "$$\n");
    set_field(cx, &live, "v^2 = u^2 + 2as \\fracc{1}{2}");
    let error = popover(cx, &live).read_with(cx, |p, _| p.error().map(str::to_owned));
    assert_eq!(error, MathEngine::shared().error("v^2 = u^2 + 2as \\fracc{1}{2}"), "the line under the field is the engine's error");
    assert!(error.as_deref().is_some_and(|e| e.contains("fracc")), "{error:?}");
    assert!(drawn_at(cx, "math-error").is_some() && drawn_at(cx, "math-hint").is_none(), "the error takes the hint's place");
    assert!(text(cx, &live).contains("\\fracc{1}{2}"), "the mistake is previewed in the note");
    let formulas = window.read_with(cx, |w, cx| w.note_view().read(cx).formulas().clone());
    let shown = formulas.formula("v^2 = u^2 + 2as \\fracc{1}{2}", true);
    let Some(Formula::Ready(tree)) = shown else { panic!("the note lays out the previewed formula: {shown:?}") };
    assert!(has_danger(&tree), "the formula in the note draws the mistake in the danger colour");
    set_field(cx, &live, "v^2");
    assert!(popover(cx, &live).read_with(cx, |p, _| p.error().is_none()), "fixing it clears the line");
}

#[gpui_kit::test]
fn escape_leaves_the_text_unchanged(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, PHYSICS, false);
    let live = live_of(cx, &window);
    open_at_text(cx, &live, "$t$");
    set_field(cx, &live, "q^9");
    assert_ne!(text(cx, &live), PHYSICS, "the preview shows the edit");
    keys(cx, "escape");
    assert!(!is_open(cx, &live), "Escape closes the popover");
    assert_eq!(text(cx, &live), PHYSICS);
    assert!(!live.read_with(cx, |l, _| l.can_undo()), "nothing was recorded");
}

#[gpui_kit::test]
fn backspace_in_an_empty_field_takes_the_formula_out(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, "Go $x$ now.", false);
    let live = live_of(cx, &window);
    open_at_text(cx, &live, "$x");
    set_field(cx, &live, "");
    assert_eq!(text(cx, &live), "Go $x$ now.", "an empty field keeps the old formula in the preview");
    keys(cx, "backspace");
    assert!(!is_open(cx, &live));
    assert_eq!(text(cx, &live), "Go  now.");
}

#[gpui_kit::test]
fn enter_inside_a_formula_opens_it_and_enter_after_it_starts_a_paragraph(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, "Go $x$", false);
    let live = live_of(cx, &window);
    live.update(cx, |l, cx| l.set_selection(4..4, cx));
    cx.run_until_parked();
    keys(cx, "enter");
    assert!(is_open(cx, &live), "the caret inside the TeX reaches the formula");
    keys(cx, "escape");
    live.update(cx, |l, cx| l.set_selection(6..6, cx));
    cx.run_until_parked();
    keys(cx, "enter");
    assert!(!is_open(cx, &live), "after the formula Enter is a new line");
    assert!(text(cx, &live).starts_with("Go $x$\n"), "{:?}", text(cx, &live));
}

#[gpui_kit::test]
fn the_slash_formula_item_inserts_an_empty_block_and_opens_the_popover(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, "Above", false);
    let live = live_of(cx, &window);
    live.update(cx, |l, cx| l.set_selection(5..5, cx));
    cx.run_until_parked();
    cx.simulate_input("\n\n/formula");
    cx.run_until_parked();
    let titles = live.read_with(cx, |l, _| l.menu().map(|m| m.items.iter().map(|i| i.title.to_string()).collect::<Vec<_>>()));
    assert_eq!(titles.and_then(|t| t.first().cloned()).as_deref(), Some("Formula"));
    keys(cx, "enter");
    assert!(is_open(cx, &live), "the item opens the popover on the new formula");
    assert_eq!(popover(cx, &live).read_with(cx, |p, _| p.kind()), FormulaKind::Block);
    assert_eq!(text(cx, &live), "Above\n\n$$\n$$\n\n");
    assert!(drawn_at(cx, "rendered-math-empty").is_some(), "the new formula shows as Empty formula");
    set_field(cx, &live, "e^{i\\pi}");
    keys(cx, "enter");
    assert_eq!(text(cx, &live), "Above\n\n$$\ne^{i\\pi}\n$$\n\n");
    live.update(cx, |l, cx| l.undo(cx));
    cx.run_until_parked();
    assert_eq!(text(cx, &live), "Above\n\n", "as in notes-app, one undo takes the new formula away with what was typed in it");
    live.update(cx, |l, cx| l.undo(cx));
    cx.run_until_parked();
    assert_eq!(text(cx, &live), "Above\n\n/formula", "the next undo brings the typed slash back");
}

#[gpui_kit::test]
fn escape_on_a_new_formula_takes_it_away(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, "Above", false);
    let live = live_of(cx, &window);
    live.update(cx, |l, cx| l.set_selection(5..5, cx));
    cx.run_until_parked();
    cx.simulate_input("\n\n/formula");
    cx.run_until_parked();
    keys(cx, "enter");
    set_field(cx, &live, "x");
    keys(cx, "escape");
    assert!(!is_open(cx, &live));
    assert_eq!(text(cx, &live), "Above\n\n", "the note is as it was before the item was picked");
}

#[gpui_kit::test]
fn a_task_box_clicked_while_the_popover_is_open_keeps_the_undo_steps_in_order(cx: &mut TestAppContext) {
    let body = "- [ ] Measure $x$ twice";
    let (cx, window, _dir) = window_on(cx, body, false);
    let live = live_of(cx, &window);
    open_at_text(cx, &live, "$x");
    set_field(cx, &live, "x_{long}");
    let box_at = text(cx, &live).find("[ ]").expect("the task box") + 1;
    live.update(cx, |l, cx| l.toggle_task(box_at, cx));
    cx.run_until_parked();
    assert!(!is_open(cx, &live), "the formula edit is finished first");
    assert_eq!(text(cx, &live), "- [x] Measure $x_{long}$ twice");
    live.update(cx, |l, cx| l.undo(cx));
    cx.run_until_parked();
    assert_eq!(text(cx, &live), "- [ ] Measure $x_{long}$ twice");
    live.update(cx, |l, cx| l.undo(cx));
    cx.run_until_parked();
    assert_eq!(text(cx, &live), body, "every step undoes at the right place");
}

#[gpui_kit::test]
fn clicking_a_second_formula_finishes_the_first_and_finds_the_second_where_it_moved(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, "Go $a$ and $b$.", false);
    let live = live_of(cx, &window);
    open_at_text(cx, &live, "$a");
    set_field(cx, &live, "");
    let second = text(cx, &live).find("$b").expect("the second formula");
    live.update_in(cx, |l, window, cx| l.edit_formula_at(second, window, cx));
    cx.run_until_parked();
    assert_eq!(text(cx, &live), "Go  and $b$.", "the cleared formula was taken out");
    assert!(is_open(cx, &live));
    assert_eq!(field(cx, &live), "b", "the popover holds the second formula");
    assert_eq!(live.read_with(cx, |l, _| l.editing().map(|e| e.current.start)), Some(8));
}

#[gpui_kit::test]
fn leaving_the_field_finishes_the_edit(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, "Go $x$ now.", false);
    let live = live_of(cx, &window);
    open_at_text(cx, &live, "$x");
    set_field(cx, &live, "y");
    let word = drawn_at(cx, "rendered-math-word").expect("the words around the formula are drawn");
    cx.simulate_click(word.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(!is_open(cx, &live), "focus leaving the popover is Done, as in notes-app");
    assert_eq!(text(cx, &live), "Go $y$ now.");
    assert!(live.read_with(cx, |l, _| l.can_undo()));
}

#[gpui_kit::test]
fn a_click_with_a_modifier_leaves_the_formula_closed(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, PHYSICS, false);
    let live = live_of(cx, &window);
    let at = text(cx, &live).find("$d").expect("the first formula");
    let formula = drawn_at(cx, &format!("rendered-formula-{at}")).expect("the formula is drawn");
    cx.simulate_click(formula.center(), Modifiers::shift());
    cx.run_until_parked();
    assert!(!is_open(cx, &live), "a Shift+click selects instead of editing");
    assert!(live.read_with(cx, |l, _| l.editing().is_none()));
}

#[gpui_kit::test]
fn an_outside_change_while_the_popover_is_open_drops_the_formula_edit(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, "Go $x$ now.", false);
    let live = live_of(cx, &window);
    open_at_text(cx, &live, "$x");
    live.update(cx, |l, cx| l.apply(notes_core::source_edit::Edit { range: 0..2, text: "Run".to_owned(), selection: 0..0 }, false, cx));
    cx.run_until_parked();
    keys(cx, "enter");
    assert!(!is_open(cx, &live));
    assert!(live.read_with(cx, |l, _| l.editing().is_none()));
    assert_eq!(text(cx, &live), "Run $x$ now.", "the edit made elsewhere stays and the formula edit is dropped");
}

#[gpui_kit::test]
fn a_new_formula_left_empty_goes_away_without_its_slash(cx: &mut TestAppContext) {
    let (cx, window, _dir) = window_on(cx, "Above", false);
    let live = live_of(cx, &window);
    live.update(cx, |l, cx| l.set_selection(5..5, cx));
    cx.run_until_parked();
    cx.simulate_input("\n\n/formula");
    cx.run_until_parked();
    keys(cx, "enter");
    keys(cx, "enter");
    assert!(!is_open(cx, &live));
    assert_eq!(text(cx, &live), "Above\n\n", "the empty formula is undone and the typed slash stays gone");
}

#[gpui_kit::test]
fn the_error_line_comes_from_the_check_in_the_background(cx: &mut TestAppContext) {
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    cx.update(|cx| {
        cx.set_global(MathCheck(Arc::new(move |tex: &str| {
            counted.fetch_add(1, Ordering::SeqCst);
            tex.contains('!').then(|| "A test mistake.".to_owned())
        })))
    });
    let (cx, window, _dir) = window_on(cx, "Go $x$ now.", false);
    let live = live_of(cx, &window);
    open_at_text(cx, &live, "$x");
    set_field(cx, &live, "x!");
    assert_eq!(popover(cx, &live).read_with(cx, |p, _| p.error().map(str::to_owned)).as_deref(), Some("A test mistake."));
    assert!(asked.load(Ordering::SeqCst) >= 2, "the field is checked when it opens and when it changes");
}

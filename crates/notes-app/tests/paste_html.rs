use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{ClipboardItem, Entity, EntityInputHandler as _, TestAppContext, VisualTestContext, px, size};
use notes_app::clipboard_html::HtmlSource;
use notes_app::editor::{NoteView, SaveState};
use notes_app::library::{OpenLibrary, open};
use notes_app::live::LiveNote;
use notes_app::window::NotesWindow;
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;
const PLAN: &str = "<h2>Plan</h2><ul><li>dig<li><b>plant</b></ul>";
const PLAN_TEXT: &str = "Plan\ndig\nplant";
const PLAN_MARKDOWN: &str = "## Plan\n\n- dig\n- **plant**";

type Answers = Rc<RefCell<Vec<async_channel::Sender<Option<String>>>>>;

fn note(id: &str, body: &str) -> Value {
    json!({ "id": id, "title": id, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE })
}

fn writable(dir: &std::path::Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

struct Opened<'a> {
    cx: &'a mut VisualTestContext,
    window: Entity<NotesWindow>,
    view: Entity<NoteView>,
    answers: Answers,
    _dir: tempfile::TempDir,
}

fn start<'a>(cx: &'a mut TestAppContext, body: &str, settings: Value) -> Opened<'a> {
    start_with(cx, body, settings, writable)
}

fn start_with<'a>(cx: &'a mut TestAppContext, body: &str, settings: Value, open: impl FnOnce(&std::path::Path) -> OpenLibrary) -> Opened<'a> {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": settings, "folders": [], "vaults": [], "notes": [note("n1", body), note("n2", "other")] }));
    let answers = Answers::default();
    let asked = Rc::clone(&answers);
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(HtmlSource(Rc::new(move |cx| {
            let (send, answer) = async_channel::bounded(1);
            asked.borrow_mut().push(send);
            cx.spawn(async move |_| answer.recv().await.ok().flatten())
        })));
    });
    let opened = open(dir.path());
    let (window, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    window.update_in(cx, |w, window, cx| w.open_note("n1", false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    view.update_in(cx, |view, window, cx| view.focus_body(window, cx));
    cx.run_until_parked();
    Opened { cx, window, view, answers, _dir: dir }
}

impl Opened<'_> {
    fn live(&mut self) -> Entity<LiveNote> {
        self.view.read_with(self.cx, |v, _| v.live_note().cloned()).expect("the note opens in the formatted view")
    }

    fn select(&mut self, range: Range<usize>) {
        let live = self.live();
        live.update(self.cx, |live, cx| live.set_selection(range, cx));
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        let key = if self.cx.update(|_, cx| cx.platform_info().is_mac()) { "cmd" } else { "ctrl" };
        self.cx.simulate_keystrokes(&format!("{key}-{keys}"));
        self.cx.run_until_parked();
    }

    fn copied(&mut self, text: &str) {
        self.cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    }

    fn paste(&mut self, text: &str) {
        self.copied(text);
        self.keys("v");
    }

    fn answer(&mut self, at: usize, html: Option<&str>) {
        let send = self.answers.borrow()[at].clone();
        let _ = send.try_send(html.map(str::to_owned));
        self.cx.run_until_parked();
    }

    fn text(&mut self) -> String {
        self.view.read_with(self.cx, |v, cx| v.text_now(cx))
    }

    fn caret(&mut self) -> Range<usize> {
        self.live().read_with(self.cx, |live, _| live.selection())
    }

    fn stored(&mut self, id: &str) -> String {
        self.window.read_with(self.cx, |w, _| w.library().store.get(id).map(|n| n.body.clone()).unwrap_or_default())
    }
}

#[gpui_kit::test]
fn a_page_pastes_as_markdown_and_one_undo_takes_it_back(cx: &mut TestAppContext) {
    let mut o = start(cx, "one", json!({}));
    o.select(3..3);
    o.cx.simulate_input("!");
    o.paste(PLAN_TEXT);
    o.answer(0, Some(PLAN));
    let wanted = format!("one!\n\n{PLAN_MARKDOWN}");
    assert_eq!((o.text(), o.caret()), (wanted.clone(), wanted.len()..wanted.len()));
    o.keys("z");
    assert_eq!((o.text(), o.caret()), ("one!".to_owned(), 4..4), "the typing before it stays");
    o.keys("shift-z");
    assert_eq!(o.text(), wanted);
    o.keys("z");
    o.keys("z");
    assert_eq!(o.text(), "one");
}

#[gpui_kit::test]
fn words_with_marks_replace_the_selection(cx: &mut TestAppContext) {
    let mut o = start(cx, "water the beds", json!({}));
    o.select(Range { start: 9, end: 6 });
    o.paste("all");
    o.answer(0, Some("<p><i>all</i></p>"));
    assert_eq!((o.text(), o.caret()), ("water *all* beds".to_owned(), 11..11));
}

#[gpui_kit::test]
fn the_spaces_around_copied_words_stay(cx: &mut TestAppContext) {
    let mut o = start(cx, "waterbeds", json!({}));
    o.select(5..5);
    o.paste(" all ");
    o.answer(0, Some("<span> </span><b>all</b><span> </span>"));
    assert_eq!((o.text(), o.caret()), ("water **all** beds".to_owned(), 14..14));
}

#[gpui_kit::test]
fn a_page_that_says_no_more_than_its_text_pastes_the_text(cx: &mut TestAppContext) {
    let mut o = start(cx, "", json!({}));
    o.paste("# a_b_\n*c*");
    o.answer(0, Some("<div style='color:red'><p># a_b_</p><p>*c*</p></div>"));
    assert_eq!(o.text(), "# a_b_\n*c*");
}

#[gpui_kit::test]
fn a_clipboard_without_a_page_pastes_the_text(cx: &mut TestAppContext) {
    let mut o = start(cx, "", json!({}));
    o.paste("## a");
    assert_eq!(o.text(), "", "the answer is still on its way");
    o.answer(0, None);
    assert_eq!(o.text(), "## a");
}

#[gpui_kit::test]
fn a_copy_from_the_note_pastes_the_same_markdown(cx: &mut TestAppContext) {
    let body = "- [x] *a* __b__\n\n1) c\\\n   d";
    let mut o = start(cx, body, json!({}));
    o.select(0..body.len());
    o.keys("c");
    o.select(body.len()..body.len());
    o.cx.simulate_input("\n\n");
    o.keys("v");
    o.answer(0, None);
    assert_eq!(o.text(), format!("{body}\n\n{body}"));
}

#[gpui_kit::test]
fn the_plain_paste_key_never_asks_for_the_page(cx: &mut TestAppContext) {
    let mut o = start(cx, "one ", json!({}));
    o.select(4..4);
    o.copied(PLAN_TEXT);
    o.keys("shift-v");
    assert_eq!(o.text(), format!("one {PLAN_TEXT}"));
    assert!(o.answers.borrow().is_empty());
    o.keys("z");
    assert_eq!(o.text(), "one ");
}

#[gpui_kit::test]
fn code_and_table_cells_take_the_text(cx: &mut TestAppContext) {
    let body = "```\nlet\n```\n\n| a | b |\n| - | - |\n| c | d |";
    let mut o = start(cx, body, json!({}));
    for (at, found) in [(7, "let"), (body.len() - 6, "| c")] {
        assert!(body[..at].ends_with(found), "{at}");
        o.select(at..at);
        o.paste("X");
        assert_eq!(o.text(), format!("{}X{}", &body[..at], &body[at..]));
        o.keys("z");
    }
    assert!(o.answers.borrow().is_empty());
}

#[gpui_kit::test]
fn the_source_view_takes_the_text_with_both_keys(cx: &mut TestAppContext) {
    let mut o = start(cx, "", json!({ "editorMode": "source" }));
    o.paste("a\n");
    o.keys("shift-v");
    assert_eq!(o.text(), "a\na\n");
    assert!(o.answers.borrow().is_empty());
    o.keys("z");
    assert_eq!(o.text(), "a\n", "each paste is one step");
}

#[gpui_kit::test]
fn a_field_takes_the_text_with_the_plain_key(cx: &mut TestAppContext) {
    let mut o = start(cx, "one", json!({}));
    let bounds = o.cx.debug_bounds("list-filter").expect("the search field is in the band");
    o.cx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
    o.cx.run_until_parked();
    o.copied("other");
    o.keys("shift-v");
    assert_eq!(o.text(), "one");
    assert_eq!(o.window.read_with(o.cx, |w, cx| w.note_list().read(cx).filter().read(cx).value().to_string()), "other");
}

#[gpui_kit::test]
fn a_note_that_cannot_be_changed_takes_no_paste(cx: &mut TestAppContext) {
    let mut o = start_with(cx, "one", json!({}), |dir| open_at(dir, NOW));
    o.paste(PLAN_TEXT);
    o.keys("shift-v");
    assert_eq!((o.stored("n1"), o.answers.borrow().len()), ("one".to_owned(), 0));
}

#[gpui_kit::test]
fn a_second_paste_waits_for_the_first(cx: &mut TestAppContext) {
    let mut o = start(cx, "", json!({}));
    o.paste("one");
    o.paste("two");
    o.answer(1, Some("<i>two</i>"));
    assert_eq!(o.text(), "", "the first has no answer yet");
    o.answer(0, Some("<b>one</b> "));
    assert_eq!((o.text(), o.caret()), ("**one***two*".to_owned(), 12..12));
    o.keys("z");
    assert_eq!(o.text(), "**one**");
}

#[gpui_kit::test]
fn a_page_of_ten_megabytes_lands_whole(cx: &mut TestAppContext) {
    let part =
        "<p>Water the <b>beds</b> before noon and write down what grew. The rest is filler that any page has, so that ten megabytes of it look like a real page would look.</p>";
    let html = part.repeat(10 * 1024 * 1024 / part.len() + 1);
    let mut o = start(cx, "", json!({}));
    o.paste("beds");
    o.answer(0, Some(&html));
    assert_eq!(o.text().matches("**beds**").count(), 10 * 1024 * 1024 / part.len() + 1);
}

#[gpui_kit::test]
fn typing_while_a_paste_is_on_its_way_stays_after_it(cx: &mut TestAppContext) {
    let mut o = start(cx, "a  z", json!({}));
    o.select(2..2);
    o.paste("b");
    o.cx.simulate_input("typed");
    assert_eq!(o.text(), "a typed z");
    o.answer(0, Some("<b>b</b>"));
    assert_eq!((o.text(), o.caret()), ("a **b**typed z".to_owned(), 12..12));
}

#[gpui_kit::test]
fn undo_calls_off_a_paste_on_its_way(cx: &mut TestAppContext) {
    let mut o = start(cx, "one", json!({}));
    o.select(3..3);
    o.cx.simulate_input("!");
    o.paste("b");
    o.keys("z");
    assert_eq!(o.text(), "one!", "only the paste is called off");
    o.answer(0, Some("<b>b</b>"));
    assert_eq!(o.text(), "one!");
    o.paste("c");
    o.answer(1, Some("<b>c</b>"));
    assert_eq!(o.text(), "one!**c**");
}

#[gpui_kit::test]
fn leaving_the_note_keeps_the_text_of_a_paste_on_its_way(cx: &mut TestAppContext) {
    let mut o = start(cx, "one ", json!({}));
    o.select(4..4);
    o.paste("two");
    o.paste(" three");
    let window = o.window.clone();
    window.update_in(o.cx, |w, window, cx| w.open_note("n2", false, window, cx));
    o.cx.run_until_parked();
    assert_eq!((o.stored("n1"), o.stored("n2")), ("one two three".to_owned(), "other".to_owned()));
    o.answer(0, Some("<b>two</b>"));
    assert_eq!((o.text(), o.stored("n1")), ("other".to_owned(), "one two three".to_owned()));
}

#[gpui_kit::test]
fn closing_keeps_the_text_of_a_paste_on_its_way(cx: &mut TestAppContext) {
    let mut o = start(cx, "one ", json!({}));
    o.select(4..4);
    o.paste("two");
    let view = o.view.clone();
    assert!(view.update(o.cx, |view, cx| view.flush_all(cx)));
    assert_eq!(o.stored("n1"), "one two");
    assert_eq!(view.read_with(o.cx, |v, _| v.save_state()), SaveState::Saved);
}

#[gpui_kit::test]
fn undo_takes_back_typing_done_while_a_paste_is_on_its_way(cx: &mut TestAppContext) {
    let mut o = start(cx, "one", json!({}));
    o.select(3..3);
    o.paste("b");
    o.cx.simulate_input("!");
    o.keys("z");
    assert_eq!(o.text(), "one");
    o.answer(0, Some("<i>b</i>"));
    assert_eq!(o.text(), "one*b*");
}

#[gpui_kit::test]
fn a_new_formula_and_a_paste_on_its_way_both_stay(cx: &mut TestAppContext) {
    let mut o = start(cx, "one", json!({}));
    o.select(3..3);
    o.paste(" two");
    o.cx.simulate_input("\n\n/formula");
    o.cx.simulate_keystrokes("enter");
    o.cx.run_until_parked();
    assert!(o.live().read_with(o.cx, |live, _| live.editing().is_some()));
    o.cx.simulate_input("x");
    o.cx.run_until_parked();
    let view = o.view.clone();
    assert!(view.update(o.cx, |view, cx| view.flush_all(cx)));
    assert_eq!(o.stored("n1").trim_end(), "one two\n\n$$\nx\n$$");
}

#[gpui_kit::test]
fn a_paste_on_its_way_follows_typing_before_it(cx: &mut TestAppContext) {
    let mut o = start(cx, "one two", json!({}));
    o.select(4..7);
    o.paste("2");
    o.select(0..0);
    o.cx.simulate_input("so ");
    o.answer(0, Some("<b>2</b>"));
    assert_eq!((o.text(), o.caret()), ("so one **2**".to_owned(), 3..3));
}

#[gpui_kit::test]
fn a_new_formula_given_up_leaves_a_paste_on_its_way(cx: &mut TestAppContext) {
    let mut o = start(cx, "one", json!({}));
    o.select(3..3);
    o.paste(" two");
    o.cx.simulate_input("\n\n/formula");
    o.cx.simulate_keystrokes("enter");
    o.cx.run_until_parked();
    o.cx.simulate_keystrokes("escape");
    o.cx.run_until_parked();
    o.answer(0, None);
    assert_eq!(o.text().trim_end(), "one two");
}

#[gpui_kit::test]
fn a_paste_beside_text_that_would_break_its_marks_is_the_text(cx: &mut TestAppContext) {
    let mut o = start(cx, "", json!({}));
    for at in 0..2 {
        o.paste("bed");
        o.answer(at, Some("<b>bed</b>"));
    }
    assert_eq!(o.text(), "**bed**bed");
}

#[gpui_kit::test]
fn text_being_composed_does_not_take_in_a_paste(cx: &mut TestAppContext) {
    let mut o = start(cx, "one ", json!({}));
    o.select(4..4);
    let live = o.live();
    live.update_in(o.cx, |live, window, cx| live.replace_and_mark_text_in_range(None, "ty", None, window, cx));
    o.paste("PASTED");
    o.answer(0, None);
    live.update_in(o.cx, |live, window, cx| live.replace_text_in_range(None, "TY", window, cx));
    assert_eq!(o.text(), "one tyPASTEDTY");
}

#[gpui_kit::test]
fn a_paste_landing_before_composed_text_leaves_it_composed(cx: &mut TestAppContext) {
    let mut o = start(cx, "one ", json!({}));
    o.select(4..4);
    o.paste("two ");
    let live = o.live();
    live.update_in(o.cx, |live, window, cx| live.replace_and_mark_text_in_range(None, "ty", None, window, cx));
    o.answer(0, None);
    live.update_in(o.cx, |live, window, cx| live.replace_text_in_range(None, "TY", window, cx));
    assert_eq!(o.text(), "one two TY");
}

#[gpui_kit::test]
fn text_composed_over_words_before_a_waiting_paste_leaves_it_whole(cx: &mut TestAppContext) {
    let mut o = start(cx, "ab", json!({}));
    o.select(2..2);
    o.paste("PASTED");
    o.select(1..2);
    let live = o.live();
    live.update_in(o.cx, |live, window, cx| live.replace_and_mark_text_in_range(None, "ty", None, window, cx));
    o.answer(0, None);
    live.update_in(o.cx, |live, window, cx| live.replace_text_in_range(None, "TY", window, cx));
    assert_eq!(o.text(), "aTYPASTED");
}

#[gpui_kit::test]
fn a_block_picked_from_the_menu_comes_after_a_waiting_paste(cx: &mut TestAppContext) {
    let mut o = start(cx, "one", json!({}));
    o.select(3..3);
    o.paste(" two");
    o.paste(" three");
    o.cx.simulate_input(" /heading 2");
    o.cx.run_until_parked();
    o.cx.simulate_keystrokes("enter");
    o.cx.run_until_parked();
    assert_eq!(o.text().trim_end(), "## one two three");
}

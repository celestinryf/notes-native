use std::cell::RefCell;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{Bounds, Entity, FontStyle, FontWeight, HighlightStyle, Hsla, Modifiers, Pixels, TestAppContext, VisualTestContext, WindowAppearance, px, size};
use notes_app::commands::commands;
use notes_app::editor::{BODY_LINE_HEIGHT, EDITOR_FONT, NoteView, selection_color};
use notes_app::library::{LIBRARY_FILE, OpenLibrary, open};
use notes_app::live::{LiveNote, NOT_TEXT};
use notes_app::rendered::{Drawn, LiveLook, Look, RenderedNote, SourceMap, drawn, live_drawn, words_of};
use notes_app::tag_look::{Piece, Shape, pieces};
use notes_app::theme::{Color, DARK, LIGHT, Theme, contrast, for_settings, highlight_fill};
use notes_app::window::NotesWindow;
use notes_core::live_marks::shown;
use notes_core::markdown::{Block, parse_with_tags};
use notes_core::model::Settings;
use notes_core::store::Store;
use notes_core::themes::{SCHEMES, TEXT_COLORS};
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;

fn note(id: &str, body: &str) -> Value {
    json!({ "id": id, "title": id, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60_000, "updatedAt": NOW - 5_000 })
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
    dir: tempfile::TempDir,
}

fn start<'a>(cx: &'a mut TestAppContext, body: &str, can_write: bool) -> Opened<'a> {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [note("n1", body)] }));
    let opened = if can_write { writable(dir.path()) } else { open_at(dir.path(), NOW) };
    let (window, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    window.update_in(cx, |w, window, cx| w.open_note("n1", false, window, cx));
    cx.run_until_parked();
    Opened { cx, window, dir }
}

fn primary(key: &str) -> String {
    format!("{}-{key}", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" })
}

impl Opened<'_> {
    fn view(&mut self) -> Entity<NoteView> {
        self.window.read_with(self.cx, |w, _| w.note_view().clone())
    }

    fn live(&mut self) -> Entity<LiveNote> {
        self.view().read_with(self.cx, |v, _| v.live_note().cloned()).expect("the note opens to be written in")
    }

    fn text(&mut self) -> String {
        self.live().read_with(self.cx, |l, _| l.text().to_owned())
    }

    fn select(&mut self, range: Range<usize>) {
        self.live().update_in(self.cx, |live, window, cx| {
            live.focus(window, cx);
            live.set_selection(range, cx);
        });
        self.cx.run_until_parked();
    }

    fn select_text(&mut self, find: &str) {
        let at = self.text().find(find).expect("the text is there");
        self.select(at..at + find.len());
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn run(&mut self, id: &str) {
        self.window.update_in(self.cx, |w, window, cx| w.run_command(id, window, cx));
        self.cx.run_until_parked();
    }

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.cx.debug_bounds(selector.to_owned().leak())
    }

    fn click(&mut self, selector: &str) {
        let at = self.bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
        self.cx.simulate_click(at, Modifiers::default());
        self.cx.run_until_parked();
    }

    fn message(&mut self) -> Option<String> {
        self.window.read_with(self.cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
    }

    fn saved(&mut self) -> String {
        self.view().update(self.cx, |v, cx| v.flush(cx));
        self.cx.run_until_parked();
        let library: Value = serde_json::from_str(&std::fs::read_to_string(self.dir.path().join(LIBRARY_FILE)).expect("the library")).expect("json");
        library["notes"][0]["body"].as_str().unwrap_or_default().to_owned()
    }
}

fn draw(theme: &'static Theme, text: &str) -> Drawn {
    draw_on(theme, text, HighlightStyle::default())
}

fn draw_on(theme: &'static Theme, text: &str, base: HighlightStyle) -> Drawn {
    let unresolved = HashSet::new();
    let blocks = parse_with_tags(text);
    let look = Look { theme, note: text, unresolved: &unresolved, live: None, pictures: None, on_task: None, follow: None, math: None, code: None };
    drawn(&blocks[0].inlines, &look, base)
}

fn draw_live(theme: &'static Theme, text: &str, caret: usize) -> (Drawn, SourceMap) {
    draw_live_selected(theme, text, caret..caret)
}

fn draw_live_selected(theme: &'static Theme, text: &str, selection: Range<usize>) -> (Drawn, SourceMap) {
    draw_live_on(theme, text, selection, HighlightStyle::default())
}

fn draw_live_on(theme: &'static Theme, text: &str, selection: Range<usize>, base: HighlightStyle) -> (Drawn, SourceMap) {
    let unresolved = HashSet::new();
    let blocks: Vec<Block> = parse_with_tags(text);
    let live = LiveLook::new(shown(text, &blocks, &selection), selection.clone(), Some(selection.end), Rc::new(RefCell::new(Vec::new())));
    live.cover(text, &blocks[0]);
    let look = Look { theme, note: text, unresolved: &unresolved, live: Some(&live), pictures: None, on_task: None, follow: None, math: None, code: None };
    live_drawn(&blocks[0].range, &blocks[0].inlines, &look, &live, base, false)
}

fn style_of(d: &Drawn, find: &str) -> HighlightStyle {
    let at = d.text.find(find).unwrap_or_else(|| panic!("{find:?} in {:?}", d.text));
    d.runs.iter().find(|(r, _)| r.contains(&at)).map(|(_, s)| *s).unwrap_or_default()
}

fn away(text: &str) -> String {
    format!("{text} end")
}

#[test]
fn every_tag_is_drawn_the_same_in_a_note_being_read_and_one_being_written() {
    let highlight: Hsla = highlight_fill(&LIGHT).into();
    for (body, check) in [
        ("<u>word</u>", (|s| s.underline.is_some()) as fn(&HighlightStyle) -> bool),
        ("<b>word</b>", |s| s.font_weight > Some(FontWeight::MEDIUM)),
        ("<strong>word</strong>", |s| s.font_weight > Some(FontWeight::MEDIUM)),
        ("<i>word</i>", |s| s.font_style == Some(FontStyle::Italic)),
        ("<em>word</em>", |s| s.font_style == Some(FontStyle::Italic)),
        ("<s>word</s>", |s| s.strikethrough.is_some()),
        ("<del>word</del>", |s| s.strikethrough.is_some()),
        ("<mark>word</mark>", |s| s.background_color.is_some()),
        ("<span style=\"color:#c62828\">word</span>", |s| s.color.is_some() && s.background_color.is_none()),
        ("<span style=\"background-color:#ff0\">word</span>", |s| s.background_color.is_some()),
        ("<mark>**[word](u)**</mark>", |s| s.background_color.is_some() && s.underline.is_some() && s.font_weight.is_some()),
    ] {
        let text = away(body);
        let read = draw(&LIGHT, &text);
        let (written, _) = draw_live(&LIGHT, &text, text.len());
        assert_eq!((read.text.as_str(), written.text.as_str()), ("word end", "word end"), "{body}");
        assert_eq!(style_of(&read, "word"), style_of(&written, "word"), "{body}");
        assert!(check(&style_of(&read, "word")), "{body}: {:?}", style_of(&read, "word"));
        assert_eq!(style_of(&read, "end"), HighlightStyle::default());
    }
    assert_eq!(style_of(&draw(&LIGHT, "<mark>word</mark>"), "word").background_color, Some(highlight));
}

#[test]
fn tags_show_while_the_caret_touches_them_and_wear_no_colour_of_their_own() {
    let text = "a <span style=\"color:red;background-color:#ff0\">word</span> end";
    let (d, _) = draw_live(&LIGHT, text, text.find("word").expect("word") + 2);
    assert_eq!(d.text, text);
    let quiet = HighlightStyle { color: Some(LIGHT.fg_3.into()), ..HighlightStyle::default() };
    assert_eq!(style_of(&d, "<span"), quiet);
    assert_eq!(style_of(&d, "</span"), quiet);
    assert!(style_of(&d, "word").background_color.is_some());
}

fn themes() -> Vec<(String, &'static Theme)> {
    let mut out = Vec::new();
    for scheme in &SCHEMES {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let settings = Settings { color_scheme: scheme.id.to_owned(), theme: "system".to_owned(), ..Settings::default() };
            out.push((format!("{} {appearance:?}", scheme.id), for_settings(&settings, appearance)));
        }
    }
    out
}

fn color(c: Option<Hsla>, otherwise: Color) -> Color {
    c.map_or(otherwise, Color::from)
}

#[test]
fn every_colour_reads_in_every_scheme_in_light_and_dark() {
    let mut names: Vec<String> = TEXT_COLORS.iter().map(|c| c.hex()).collect();
    names.extend(["red", "yellow", "navy", "white", "black", "gray", "rgba(0,0,255,0.2)", "transparent"].map(str::to_owned));
    for (name, theme) in themes() {
        assert!(contrast(theme.fg, highlight_fill(theme)) >= 4.5, "text on a highlight in {name}");
        for c in &names {
            let plain = style_of(&draw(theme, &format!("<span style=\"color:{c}\">word</span>")), "word");
            assert!(contrast(color(plain.color, theme.fg), theme.paper) >= 4.5, "{c} in {name}");
            for body in [
                format!("<span style=\"background-color:{c}\">word</span>"),
                format!("<span style=\"color:{c};background-color:#ffe08a\">word</span>"),
                format!("<mark><span style=\"color:{c}\">word</span></mark>"),
                format!("<span style=\"background-color:{c}\">[word](u)</span>"),
            ] {
                let style = style_of(&draw(theme, &body), "word");
                let ground = color(style.background_color, theme.paper);
                assert!(contrast(color(style.color, theme.fg), ground) >= 4.5, "{body} in {name}: {:?} on {ground:?}", color(style.color, theme.fg));
            }
        }
    }
}

#[test]
fn a_line_break_tag_ends_the_line_and_the_caret_knows_both_sides() {
    let text = "one<br>two end";
    assert_eq!(draw(&LIGHT, text).text, "one\ntwo end");
    assert_eq!(draw(&LIGHT, "one<br>\ntwo").text, "one\ntwo", "a line break in the file after the tag adds no second one");
    assert_eq!(draw(&LIGHT, "one<br>").text, "one", "a tag at the very end adds no empty line");
    let (d, map) = draw_live(&LIGHT, text, text.len());
    assert_eq!(d.text, "one\ntwo end");
    assert_eq!((map.to_display(3), map.to_display(7), map.to_display(8)), (3, 4, 5));
    assert_eq!((map.to_source(3), map.to_source(4), map.to_source(5)), (3, 7, 8), "the end of the first line is before the tag");
    let (d, map) = draw_live(&LIGHT, text, 7);
    assert_eq!(d.text, "one<br>\ntwo end");
    assert_eq!((map.to_display(6), map.to_display(7)), (6, 8), "after the tag the caret is on the next line");
    let (d, map) = draw_live(&LIGHT, "one<br>\ntwo end", 14);
    assert_eq!(d.text, "one\ntwo end");
    assert_eq!((map.to_source(3), map.to_source(4), map.to_display(3), map.to_display(8)), (3, 8, 3, 4));
}

#[test]
fn a_line_break_tag_counts_before_hidden_marks_and_after_another_one() {
    for (body, want) in [
        ("one<br>**two**", "one\ntwo end"),
        ("one<br><u>two</u>", "one\ntwo end"),
        ("one<br>[two](u)", "one\ntwo end"),
        ("one<br>`two`", "one\ntwo end"),
        ("one<br>\\*two", "one\n*two end"),
        ("one<br><br>two", "one\n\ntwo end"),
        ("one<br><br>\ntwo", "one\n\ntwo end"),
        ("**one<br>**\ntwo", "one\ntwo end"),
        ("**one**<br>*two*", "one\ntwo end"),
        ("<br>one", "\none end"),
    ] {
        let text = away(body);
        assert_eq!(draw(&LIGHT, &text).text, want, "{body}, to read");
        assert_eq!(draw_live(&LIGHT, &text, text.len()).0.text, want, "{body}, to write");
    }
    for (body, want) in [("one **two<br>**", "one two"), ("one two<br><br>", "one two\n"), ("one two<br><u></u>", "one two")] {
        assert_eq!(draw(&LIGHT, body).text, want, "{body}, to read");
        assert_eq!(draw_live(&LIGHT, body, 0).0.text, want, "{body}, to write");
    }
}

#[gpui_kit::test]
fn a_line_break_tag_beside_a_formula_starts_a_new_line(cx: &mut TestAppContext) {
    for can_write in [true, false] {
        for (body, lines) in [("ab $x$ cd", 0.0), ("ab<br>$x$ cd", 1.0), ("ab<br><br>$x$ cd", 2.0), ("<u>ab<br>$x$</u> cd", 1.0), ("H<sub>2</sub><br><br>$x$", 2.0)] {
            let mut o = start(cx, &format!("start\n\n{body}"), can_write);
            let row = o.bounds("rendered-math-line").unwrap_or_else(|| panic!("{body}"));
            let formula = o.bounds("rendered-math-inline").expect("the formula");
            let line = EDITOR_FONT * BODY_LINE_HEIGHT;
            let down = (formula.top() - row.top()) / line;
            assert!((down - lines).abs() < 0.4, "{body}, writable {can_write}: {down} lines down");
            o.cx.update(|window, _| window.remove_window());
        }
    }
}

#[gpui_kit::test]
fn the_end_key_stays_on_the_line_a_tag_ends(cx: &mut TestAppContext) {
    let mut o = start(cx, "one<br>two end", true);
    o.select(1..1);
    o.keys("end");
    o.keys("X");
    assert_eq!(o.text(), "oneX<br>two end");
    for (caret, want) in [(4, 4), (6, 6), (1, 4)] {
        o.select(caret..caret);
        o.keys("end");
        o.keys("end");
        assert_eq!(o.live().read_with(o.cx, |l, _| l.selection().end), want, "End twice from {caret}");
    }
}

#[gpui_kit::test]
fn the_down_key_walks_over_the_empty_line_two_tags_make(cx: &mut TestAppContext) {
    for (body, stops) in [
        ("ab<br><br>$x$ cd\n\nnext", vec!["<br>$x$", "$x$", "next"]),
        ("ab $x$<br><br>cd\n\nnext", vec!["<br>cd", "cd", "next"]),
        ("ab<br><br>cd<sub>2</sub> e\n\nnext", vec!["<br>cd", "cd", "next"]),
        ("ab<br><br>cd e\n\nnext", vec!["<br>cd", "cd", "next"]),
    ] {
        let mut o = start(cx, body, true);
        o.select(1..1);
        for stop in stops {
            o.keys("down");
            let at = o.live().read_with(o.cx, |l, _| l.selection().end);
            let line = body.find(stop).expect("the stop");
            assert!((line..line + 9).contains(&at), "{body}: {at} is not on the line of {stop}");
        }
        o.cx.update(|window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn a_coloured_word_in_a_table_head_is_drawn_to_read_and_to_write(cx: &mut TestAppContext) {
    for can_write in [true, false] {
        let mut o = start(cx, "x\n\n| <span style=\"color:#c62828\">a</span> |\n|---|\n| <mark>b</mark> |", can_write);
        assert!(o.bounds("rendered-cell-0-0").is_some() && o.bounds("rendered-cell-1-0").is_some());
        o.cx.update(|window, _| window.remove_window());
    }
    for (name, theme) in themes() {
        let well = theme.well.over(theme.paper, theme.well.a);
        for c in TEXT_COLORS {
            for body in ["<span style=\"color:C\">word</span>", "<span style=\"color:C\">`word`</span>", "<kbd><span style=\"color:C\">word</span></kbd>"] {
                let text = body.replace('C', &c.hex());
                let base = HighlightStyle { background_color: Some(well.into()), ..HighlightStyle::default() };
                let selected = draw_live_on(theme, &text, 0..text.len(), base).0;
                let away = away(&text);
                for d in [draw_on(theme, &text, base), draw_live_on(theme, &away, away.len()..away.len(), base).0, selected] {
                    let style = style_of(&d, "word");
                    let page = if body.contains("kbd") { theme.well.over(well, theme.well.a) } else { well };
                    let ground = style.background_color.map_or(page, |c| Color::from(c).over(page, c.a));
                    assert!(contrast(color(style.color, theme.fg), ground) >= 4.5, "{text} in {name}");
                    assert_ne!(style.background_color, base.background_color, "the head's own ground is not drawn again");
                }
            }
        }
    }
}

#[test]
fn colours_read_on_code_in_a_key_cap_and_while_selected() {
    for (name, theme) in themes() {
        let selected = selection_color(theme).over(theme.paper, selection_color(theme).a);
        let well = theme.well.over(theme.paper, theme.well.a);
        for c in TEXT_COLORS {
            for body in ["<span style=\"color:C\">word</span>", "<mark><span style=\"color:C\">word</span></mark>", "<span style=\"color:C\">`word`</span>", "<mark>word</mark>"] {
                let text = away(&body.replace('C', &c.hex()));
                let at = text.find("word").expect("the word");
                let (d, _) = draw_live_selected(theme, &text, at..at + 4);
                let ink = color(style_of(&d, "word").color, theme.fg);
                assert!(contrast(ink, selected) >= 4.5, "{text} selected in {name}: {ink:?}");
            }
            for (body, ground) in [("<span style=\"color:C\">`word`</span>", well), ("<kbd><span style=\"color:C\">word</span></kbd>", well)] {
                let text = away(&body.replace('C', &c.hex()));
                for d in [draw(theme, &text), draw_live(theme, &text, text.len()).0] {
                    let ink = color(style_of(&d, "word").color, theme.fg);
                    assert!(contrast(ink, ground) >= 4.5, "{text} in {name}: {ink:?}");
                }
            }
        }
    }
}

fn cut_up(text: &str, shaped: &[(Range<usize>, Shape)]) -> Vec<(String, Shape, bool)> {
    pieces(text, shaped, words_of).into_iter().map(|Piece { range, shape, glued }| (text[range].to_owned(), shape, glued)).collect()
}

#[test]
fn raised_and_lowered_text_stays_with_its_word_and_a_key_is_one_piece() {
    let plain = Shape::default();
    let lowered = Shape { lowered: true, ..plain };
    let key = Shape { key: true, ..plain };
    let s = str::to_owned;
    assert_eq!(
        cut_up("of H2O now", &[(4..5, lowered)]),
        [(s("of "), plain, false), (s("H"), plain, false), (s("2"), lowered, true), (s("O "), plain, true), (s("now"), plain, false)]
    );
    assert_eq!(cut_up("Press Page Up now", &[(6..13, key)]), [(s("Press "), plain, false), (s("Page Up"), key, false), (s(" "), plain, false), (s("now"), plain, false)]);
    assert_eq!(cut_up("a b", &[]), [(s("a "), plain, false), (s("b"), plain, false)]);
    assert_eq!(cut_up("ab", &[(0..2, lowered), (1..2, Shape { small: true, ..plain })]), [(s("a"), lowered, false), (s("b"), Shape { small: true, ..lowered }, true)]);
}

#[test]
fn small_and_shifted_text_keeps_the_line_it_is_on() {
    let raised = Shape { raised: true, ..Shape::default() };
    let lowered = Shape { lowered: true, ..Shape::default() };
    let small = Shape { small: true, ..Shape::default() };
    assert!(raised.drop() < 0.0 && lowered.drop() > small.drop() && small.drop() > 0.0);
    assert!(raised.size() < small.size() && small.size() < 1.0);
    assert_eq!((Shape::default().size(), Shape::default().drop()), (1.0, 0.0));
}

#[gpui_kit::test]
fn sub_sup_small_and_keys_are_drawn_in_a_note_that_is_read_and_one_that_is_written(cx: &mut TestAppContext) {
    for can_write in [true, false] {
        let mut o = start(cx, "x\n\nH<sub>2</sub>O and <kbd>Page Up</kbd>\n\n| a |\n|---|\n| <kbd>Esc</kbd> |", can_write);
        assert!(o.bounds("rendered-shaped").is_some(), "writable: {can_write}");
        let key = o.bounds("rendered-key").expect("a key cap");
        assert!(key.size.height < px(20.0) && key.size.width >= px(20.0), "{key:?}");
        o.cx.update(|window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn the_key_underlines_the_selection_saves_it_and_takes_it_away_again(cx: &mut TestAppContext) {
    let mut o = start(cx, "one two three", true);
    o.select_text("two");
    o.keys(&primary("u"));
    assert_eq!(o.text(), "one <u>two</u> three");
    assert_eq!(o.saved(), "one <u>two</u> three");
    o.keys(&primary("u"));
    assert_eq!(o.text(), "one two three");
    o.keys(&primary("z"));
    assert_eq!(o.text(), "one <u>two</u> three", "each is one step to undo");
    o.keys(&primary("z"));
    assert_eq!(o.text(), "one two three");
}

#[gpui_kit::test]
fn the_key_does_nothing_while_the_caret_is_in_another_field(cx: &mut TestAppContext) {
    let mut o = start(cx, "one two three", true);
    o.select_text("two");
    o.run("filter-list");
    o.keys(&primary("u"));
    assert_eq!(o.text(), "one two three");
}

#[gpui_kit::test]
fn the_palette_lists_the_three_commands_only_where_they_can_work(cx: &mut TestAppContext) {
    let mut o = start(cx, "one two three", true);
    let listed = |o: &mut Opened| -> Vec<String> {
        let facts = o.window.update_in(o.cx, |w, window, cx| w.facts(window, cx));
        commands(&facts).into_iter().map(|c| c.id).filter(|id| ["underline", "highlight", "text-colour"].contains(&id.as_str())).collect()
    };
    assert_eq!(listed(&mut o), ["underline", "highlight", "text-colour"]);
    o.select_text("two three");
    o.run("highlight");
    assert_eq!(o.text(), "one <mark>two three</mark>");
    o.cx.update(|window, _| window.remove_window());
    let mut o = start(cx, "one two three", false);
    assert_eq!(listed(&mut o), Vec::<String>::new(), "a note that cannot be changed offers none");
}

#[gpui_kit::test]
fn a_colour_is_picked_by_name_from_a_menu_at_the_selection(cx: &mut TestAppContext) {
    let mut o = start(cx, "one two three", true);
    o.select_text("two");
    let place = o.live().read_with(o.cx, |l, _| l.selection_place()).expect("on screen");
    o.run("text-colour");
    let menu = o.bounds("menu").expect("the menu");
    assert!(menu.top() >= place.bottom() && menu.top() < place.bottom() + px(12.0) && menu.left() - place.left() < px(2.0), "{menu:?} under {place:?}");
    let ids = o.window.read_with(o.cx, |w, cx| w.note_menu().read(cx).ids());
    assert_eq!(ids, TEXT_COLORS.map(|c| c.id));
    o.click("menu-item-color-blue");
    assert_eq!(o.text(), "one <span style=\"color:#1d65c1\">two</span> three");
    o.keys("x");
    assert_eq!(o.text(), "one <span style=\"color:#1d65c1\">x</span> three", "typing goes on in the note");
}

#[gpui_kit::test]
fn the_menu_works_from_the_keyboard_and_closes_without_a_change(cx: &mut TestAppContext) {
    let mut o = start(cx, "one two three", true);
    o.select_text("two");
    o.run("text-colour");
    o.keys("escape");
    assert!(o.bounds("menu").is_none());
    assert_eq!(o.text(), "one two three");
    o.run("text-colour");
    o.keys("home down enter");
    assert_eq!(o.text(), "one <span style=\"color:#b45409\">two</span> three");
}

#[gpui_kit::test]
fn a_command_that_cannot_work_says_so_and_changes_nothing(cx: &mut TestAppContext) {
    let mut o = start(cx, "```\ncode\n```", true);
    o.select_text("code");
    o.keys(&primary("u"));
    assert_eq!(o.text(), "```\ncode\n```");
    assert_eq!(o.message().as_deref(), Some(NOT_TEXT));
}

#[gpui_kit::test]
fn the_source_view_takes_the_same_commands(cx: &mut TestAppContext) {
    let mut o = start(cx, "one two three", true);
    o.keys(&primary("e"));
    let source = o.view().read_with(o.cx, |v, _| v.source().clone());
    let select = |o: &mut Opened| {
        source.update_in(o.cx, |s, window, cx| {
            s.focus(window, cx);
            s.set_selected_range(4..7, cx);
        });
        o.cx.run_until_parked();
    };
    select(&mut o);
    o.keys(&primary("u"));
    assert_eq!(source.read_with(o.cx, |s, _| s.value().to_string()), "one <u>two</u> three");
    o.keys(&primary("u"));
    assert_eq!(source.read_with(o.cx, |s, _| s.value().to_string()), "one two three");
    o.run("text-colour");
    o.click("menu-item-color-red");
    assert_eq!(source.read_with(o.cx, |s, _| s.value().to_string()), "one <span style=\"color:#c62828\">two</span> three");
}

const DETAILS: &str = "before\n\n<details>\n<summary>Title</summary>\n\nhidden one\n\nhidden two\n\n</details>\n\nafter";

fn rows_drawn(o: &mut Opened) -> Vec<usize> {
    (0..8).filter(|i| o.bounds(&format!("rendered-row-{i}")).is_some()).collect()
}

#[gpui_kit::test]
fn details_open_and_close_with_a_click_and_the_note_stays_as_it_was(cx: &mut TestAppContext) {
    for can_write in [true, false] {
        let mut o = start(cx, DETAILS, can_write);
        let toggle = "details-toggle-8";
        assert_eq!(rows_drawn(&mut o), [0, 1, 5], "closed: only the summary, writable: {can_write}");
        let after = o.bounds("rendered-row-5").expect("the row after").top();
        o.click(toggle);
        assert_eq!(rows_drawn(&mut o), [0, 1, 2, 3, 5], "open: all but the closing tag");
        assert!(o.bounds("rendered-row-5").expect("the row after").top() > after + px(40.0));
        o.click(toggle);
        assert_eq!(rows_drawn(&mut o), [0, 1, 5]);
        assert_eq!(o.bounds("rendered-row-5").map(|b| b.top()), Some(after));
        if can_write {
            assert_eq!(o.text(), DETAILS);
        }
        o.cx.update(|window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn details_marked_open_start_open_and_the_caret_never_hides(cx: &mut TestAppContext) {
    let open = DETAILS.replace("<details>", "<details open>");
    let mut o = start(cx, &open, true);
    assert_eq!(rows_drawn(&mut o), [0, 1, 2, 3, 5]);
    o.cx.update(|window, _| window.remove_window());
    let mut o = start(cx, DETAILS, true);
    let inside = DETAILS.find("one").expect("the text");
    o.select(inside..inside);
    assert_eq!(rows_drawn(&mut o), [0, 1, 2, 3, 5], "the caret opens what holds it");
    o.click("details-toggle-8");
    assert_eq!(rows_drawn(&mut o), [0, 1, 5], "a click still closes it");
    o.keys("x");
    assert_eq!(rows_drawn(&mut o), [0, 1, 2, 3, 5], "and typing shows it again");
    let summary = DETAILS.find("Title").expect("the title");
    o.select(summary..summary);
    assert!(o.bounds("details-toggle-8").is_none(), "the tags show while the caret is in them");
    assert!(o.bounds("rendered-source-block").is_some());
    let end = o.text().find("</details>").expect("the end") + 3;
    o.select(end..end);
    assert!(o.bounds("rendered-row-4").is_some(), "so does the closing tag");
}

#[gpui_kit::test]
fn a_closed_part_stays_closed_while_text_above_it_changes(cx: &mut TestAppContext) {
    let open = DETAILS.replace("<details>", "<details open>");
    let mut o = start(cx, &open, true);
    o.click("details-toggle-8");
    assert_eq!(rows_drawn(&mut o), [0, 1, 5]);
    o.select(0..0);
    o.keys("a b c");
    assert_eq!(o.text(), format!("abc{open}"));
    assert_eq!(rows_drawn(&mut o), [0, 1, 5]);
    assert!(o.bounds("details-toggle-11").is_some());
}

#[gpui_kit::test]
fn a_click_on_the_summary_puts_the_caret_in_it(cx: &mut TestAppContext) {
    let mut o = start(cx, DETAILS, true);
    let summary = o.bounds("rendered-summary").expect("the summary");
    o.cx.simulate_click(gpui_kit::point(summary.left() + px(2.0), summary.center().y), Modifiers::default());
    o.cx.run_until_parked();
    let caret = o.live().read_with(o.cx, |l, _| l.selection().end);
    let title = DETAILS.find("Title").expect("the title");
    assert!((title..=title + 5).contains(&caret), "{caret}");
}

#[gpui_kit::test]
fn details_in_one_block_show_their_text_only_when_open(cx: &mut TestAppContext) {
    let mut o = start(cx, "a\n\n<details>\n<summary>Title</summary>\nthe <b>text</b>\n</details>\n\nb", true);
    assert!(o.bounds("rendered-details").is_some() && o.bounds("rendered-details-text").is_none());
    o.click("details-toggle-3");
    assert!(o.bounds("rendered-details-text").is_some());
}

#[test]
fn a_note_to_read_pairs_its_tags_and_keeps_a_formula_inside_one() {
    let rendered = RenderedNote::new("a <mark>b $x$ c</mark>".to_owned(), |names| vec![None; names.len()]);
    assert_eq!(rendered.blocks, parse_with_tags(&rendered.text));
    let d = drawn(&rendered.blocks[0].inlines, &rendered.look(&DARK, None, None), HighlightStyle::default());
    assert_eq!(d.text, "a b $x$ c");
}

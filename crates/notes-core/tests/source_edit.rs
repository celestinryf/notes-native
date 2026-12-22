use std::ops::Range;

use notes_core::source_edit::{Edit, Position, continue_list, front_matter_lines, indent, outdent, position, wrap_selection};
use proptest::prelude::*;

fn applied(text: &str, edit: &Edit) -> (String, Range<usize>) {
    (edit.apply(text), edit.selection.clone())
}

fn marked(text: &str) -> (String, Range<usize>) {
    let start = text.find('«').expect("a selection start");
    let without = text.replacen('«', "", 1);
    let end = without.find('»').expect("a selection end");
    (without.replacen('»', "", 1), start..end)
}

fn shown(text: &str, selection: &Range<usize>) -> String {
    format!("{}«{}»{}", &text[..selection.start], &text[selection.clone()], &text[selection.end..])
}

fn wrapped(input: &str, before: &str, after: &str) -> String {
    let (text, selection) = marked(input);
    let (out, selection) = applied(&text, &wrap_selection(&text, &selection, before, after));
    shown(&out, &selection)
}

#[test]
fn wrap_selection_wraps_the_selected_text_and_keeps_it_selected() {
    assert_eq!(wrapped("say «hello» now", "**", "**"), "say **«hello»** now");
    assert_eq!(wrapped("say «hello» now", "_", "_"), "say _«hello»_ now");
    assert_eq!(wrapped("see «docs»", "[", "](url)"), "see [«docs»](url)");
}

#[test]
fn wrap_selection_unwraps_a_selection_already_wrapped() {
    assert_eq!(wrapped("say **«hello»** now", "**", "**"), "say «hello» now");
    assert_eq!(wrapped("see [«docs»](url)", "[", "](url)"), "see «docs»");
}

#[test]
fn wrap_selection_on_an_empty_selection_puts_the_caret_between_the_marks() {
    assert_eq!(wrapped("a«»b", "**", "**"), "a**«»**b");
    assert_eq!(wrapped("a**«»**b", "**", "**"), "a«»b");
}

#[test]
fn wrap_selection_works_at_the_start_and_end_of_the_text() {
    assert_eq!(wrapped("«start» here", "**", "**"), "**«start»** here");
    assert_eq!(wrapped("here «end»", "**", "**"), "here **«end»**");
    assert_eq!(wrapped("«»", "_", "_"), "_«»_");
    assert_eq!(wrapped("*«x»*", "**", "**"), "***«x»***");
}

#[test]
fn wrap_selection_needs_both_marks_to_unwrap() {
    assert_eq!(wrapped("**«bold» only", "**", "**"), "****«bold»** only");
    assert_eq!(wrapped("only «bold»**", "**", "**"), "only **«bold»****");
}

#[test]
fn wrap_selection_takes_a_backwards_selection() {
    let text = "say hello now";
    let edit = wrap_selection(text, &Range { start: 9, end: 4 }, "**", "**");
    assert_eq!(applied(text, &edit), ("say **hello** now".to_owned(), 6..11));
}

#[test]
fn wrap_selection_respects_wide_characters_next_to_the_marks() {
    assert_eq!(wrapped("é«é»é", "_", "_"), "é_«é»_é");
    assert_eq!(wrapped("_«日本»_", "_", "_"), "«日本»");
}

proptest! {
    #[test]
    fn wrapping_twice_gives_back_the_text_and_the_selection(text in "[a-c* _\\[\\]\\(\\)é\n]{0,24}", a in 0usize..25, b in 0usize..25, mark in 0usize..3) {
        let (before, after) = [("**", "**"), ("_", "_"), ("[", "](url)")][mark];
        let cut = |n: usize| text.char_indices().map(|(at, _)| at).chain(std::iter::once(text.len())).nth(n.min(text.chars().count())).unwrap_or(text.len());
        let selection = cut(a.min(b))..cut(a.max(b));
        let once = wrap_selection(&text, &selection, before, after);
        let (middle, middle_selection) = applied(&text, &once);
        prop_assume!(once.range == selection);
        let twice = wrap_selection(&middle, &middle_selection, before, after);
        prop_assert_eq!(applied(&middle, &twice), (text.clone(), selection));
    }
}

#[test]
fn tab_puts_two_spaces_in_place_of_the_selection() {
    let text = "one two";
    assert_eq!(applied(text, &indent(&(3..3))), ("one   two".to_owned(), 5..5));
    assert_eq!(applied(text, &indent(&(4..7))), ("one   ".to_owned(), 6..6));
}

fn outdented(input: &str) -> Option<String> {
    let (text, selection) = marked(input);
    outdent(&text, &selection).map(|edit| {
        let (out, selection) = applied(&text, &edit);
        shown(&out, &selection)
    })
}

#[test]
fn shift_tab_removes_up_to_two_spaces_or_a_tab_at_the_start_of_the_line() {
    assert_eq!(outdented("top\n    de«»ep"), Some("top\n  de«»ep".to_owned()));
    assert_eq!(outdented("top\n x«»"), Some("top\nx«»".to_owned()));
    assert_eq!(outdented("top\n\t\tx«»"), Some("top\n\tx«»".to_owned()));
    assert_eq!(outdented("top\n\t x«»"), Some("top\n x«»".to_owned()));
}

#[test]
fn shift_tab_does_nothing_on_a_line_with_no_indent() {
    assert_eq!(outdented("top\nx«»"), None);
    assert_eq!(outdented("«»"), None);
}

#[test]
fn shift_tab_keeps_the_caret_on_the_line_when_it_sits_inside_the_indent() {
    assert_eq!(outdented("top\n «» x"), Some("top\n«»x".to_owned()));
    assert_eq!(outdented("top\n«»  x"), Some("top\n«»x".to_owned()));
}

#[test]
fn shift_tab_collapses_a_selection_to_its_start() {
    assert_eq!(outdented("  «ab»c"), Some("«»abc".to_owned()));
}

#[test]
fn shift_tab_with_the_caret_before_a_leading_newline_reads_the_next_line_like_notes_app() {
    assert_eq!(outdented("«»\n  x"), Some("\n«»x".to_owned()));
}

fn entered(input: &str) -> Option<String> {
    let (text, selection) = marked(input);
    continue_list(&text, &selection).map(|edit| {
        let (out, selection) = applied(&text, &edit);
        shown(&out, &selection)
    })
}

#[test]
fn enter_continues_a_list_with_its_marker() {
    assert_eq!(entered("- milk«»"), Some("- milk\n- «»".to_owned()));
    assert_eq!(entered("* milk«»"), Some("* milk\n* «»".to_owned()));
    assert_eq!(entered("  + milk«»"), Some("  + milk\n  + «»".to_owned()));
}

#[test]
fn enter_on_a_task_starts_an_open_task() {
    assert_eq!(entered("- [x] done«»"), Some("- [x] done\n- [ ] «»".to_owned()));
    assert_eq!(entered("- [ ] task«»"), Some("- [ ] task\n- [ ] «»".to_owned()));
}

#[test]
fn enter_counts_on_a_numbered_list() {
    assert_eq!(entered("1. one«»"), Some("1. one\n2. «»".to_owned()));
    assert_eq!(entered("9) nine«»"), Some("9) nine\n10) «»".to_owned()));
    assert_eq!(entered("007. bond«»"), Some("007. bond\n8. «»".to_owned()));
}

#[test]
fn enter_counts_huge_numbers_as_javascript_does() {
    assert_eq!(entered("99999999999999999999. x«»"), Some("99999999999999999999. x\n100000000000000000000. «»".to_owned()));
    assert_eq!(entered("999999999999999999999. x«»"), Some("999999999999999999999. x\n1e+21. «»".to_owned()));
    let long = "9".repeat(400);
    assert_eq!(entered(&format!("{long}. x«»")), Some(format!("{long}. x\nInfinity. «»")));
}

#[test]
fn enter_on_an_empty_item_clears_its_marker() {
    assert_eq!(entered("- milk\n- «»"), Some("- milk\n«»".to_owned()));
    assert_eq!(entered("- milk\n- [ ] «»"), Some("- milk\n«»".to_owned()));
    assert_eq!(entered("1. \t«»"), Some("«»".to_owned()));
}

#[test]
fn enter_reads_only_the_text_before_the_caret() {
    assert_eq!(entered("- mi«»lk"), Some("- mi\n- «»lk".to_owned()));
    assert_eq!(entered("- «»milk"), Some("«»milk".to_owned()));
}

#[test]
fn enter_replaces_a_selection_with_the_new_item() {
    assert_eq!(entered("- mi«lk»"), Some("- mi\n- «»".to_owned()));
}

#[test]
fn enter_leaves_other_lines_to_the_editor() {
    assert_eq!(entered("plain«»"), None);
    assert_eq!(entered("-no space«»"), None);
    assert_eq!(entered("1.no space«»"), None);
    assert_eq!(entered("«»"), None);
    assert_eq!(entered("- a\u{2028}b«»"), None);
}

#[test]
fn the_front_matter_lines_are_the_block_and_its_fences() {
    assert_eq!(front_matter_lines("---\ntags:\n  - work\n---\n## Goals\n"), 4);
    assert_eq!(front_matter_lines("---\ntitle: x\n---"), 3);
    assert_eq!(front_matter_lines("## Goals\n---\ntitle: x\n---\n"), 0);
    assert_eq!(front_matter_lines("---\nnot yaml at all: [\n---\n"), 3);
    assert_eq!(front_matter_lines("---\nthis is prose\n---\n"), 0);
    assert_eq!(front_matter_lines(""), 0);
}

#[test]
fn front_matter_is_looked_for_in_the_first_4000_characters() {
    let inner = "k: v\n".repeat(799);
    let fits = format!("---\n{inner}---\nbody");
    assert_eq!(fits.encode_utf16().count(), 4003 + 4);
    assert_eq!(front_matter_lines(&fits), 0);
    let shorter = format!("---\n{}---\nbody", "k: v\n".repeat(798));
    assert_eq!(front_matter_lines(&shorter), 800);
}

#[test]
fn the_position_counts_lines_from_one_and_columns_in_utf16_units() {
    let text = "ab\nc日😀d\n";
    assert_eq!(position(text, 0), Position { line: 1, col: 1 });
    assert_eq!(position(text, 2), Position { line: 1, col: 3 });
    assert_eq!(position(text, 3), Position { line: 2, col: 1 });
    assert_eq!(position(text, text.find('d').expect("a d")), Position { line: 2, col: 5 });
    assert_eq!(position(text, text.len()), Position { line: 3, col: 1 });
}

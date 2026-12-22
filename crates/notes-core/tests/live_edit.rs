use std::ops::Range;

use notes_core::live_edit::{History, LINE_BREAK, backspace, delete_forward, enter, is_typing, lift, line_break, nest, next_boundary, prev_boundary, replace, shift, word_at};
use notes_core::markdown::parse;
use notes_core::source_edit::Edit;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn run(text: &str, edit: &Edit) -> (String, Range<usize>) {
    (edit.apply(text), edit.selection.clone())
}

fn entered(text: &str, at: usize) -> (String, Range<usize>) {
    run(text, &enter(text, &parse(text), &(at..at)))
}

#[test]
fn moving_goes_by_grapheme() {
    let text = "ae\u{301}🇫🇷b";
    assert_eq!(next_boundary(text, 1), 4, "e with its accent is one step");
    assert_eq!(next_boundary(text, 4), 12, "a flag is one step");
    assert_eq!(prev_boundary(text, 12), 4);
    assert_eq!(prev_boundary(text, 0), 0);
    assert_eq!(next_boundary(text, text.len()), text.len());
}

#[test]
fn a_double_click_selects_the_word_under_the_pointer() {
    let text = "hello wide world";
    assert_eq!(word_at(text, 7), 6..10);
    assert_eq!(word_at(text, 6), 6..10);
    assert_eq!(word_at(text, 16), 11..16, "at the very end the last word");
}

#[test]
fn enter_starts_a_paragraph_continues_a_list_and_breaks_a_line_in_code() {
    assert_eq!(entered("one two", 3), ("one\n\n two".to_owned(), 5..5));
    assert_eq!(entered("- a", 3), ("- a\n- ".to_owned(), 6..6));
    assert_eq!(entered("1. a", 4), ("1. a\n2. ".to_owned(), 8..8));
    assert_eq!(entered("- [x] a", 7), ("- [x] a\n- [ ] ".to_owned(), 14..14));
    assert_eq!(entered("- a\n- ", 6), ("- a\n".to_owned(), 4..4), "an empty item ends the list");
    assert_eq!(entered("```\nx\n```", 5), ("```\nx\n\n```".to_owned(), 6..6));
    assert_eq!(entered("| a |\n|---|\n| 1 |", 2), ("| \na |\n|---|\n| 1 |".to_owned(), 3..3));
}

#[test]
fn shift_enter_writes_a_backslash_break_outside_code() {
    let text = "ab";
    assert_eq!(run(text, &line_break(&parse(text), &(1..1))), (format!("a{LINE_BREAK}b"), 3..3));
    let code = "```\nab\n```";
    assert_eq!(run(code, &line_break(&parse(code), &(5..5))).0, "```\na\nb\n```");
}

#[test]
fn backspace_and_delete_remove_one_grapheme_or_the_selection() {
    let text = "a\n\nb";
    let back = |text: &str, at: Range<usize>| run(text, &backspace(text, &parse(text), &at).expect("an edit"));
    assert_eq!(back(text, 3..3), ("ab".to_owned(), 1..1), "at a block start it joins the block to the one above");
    assert_eq!(back(text, 1..3), ("ab".to_owned(), 1..1));
    assert_eq!(back("ab", 2..2), ("a".to_owned(), 1..1));
    assert_eq!(back("# Title\n\nnext", 9..9), ("# Titlenext".to_owned(), 7..7));
    assert_eq!(back("- a\n- b", 6..6), ("- a\nb".to_owned(), 4..4), "at an item's text it takes the marker away");
    assert_eq!(back("- [ ] a\n- [x] b", 14..14), ("- [ ] a\nb".to_owned(), 8..8));
    assert_eq!(back("1. a", 3..3), ("a".to_owned(), 0..0));
    assert_eq!(back("- ab", 4..4), ("- a".to_owned(), 3..3));
    assert!(backspace(text, &parse(text), &(0..0)).is_none());
    assert!(delete_forward(text, &(4..4)).is_none());
    assert_eq!(run("e\u{301}x", &delete_forward("e\u{301}x", &(0..0)).expect("an edit")).0, "x");
}

#[test]
fn tab_nests_under_the_item_above_by_the_width_notes_app_writes() {
    let text = "- a\n- b\n  more";
    let (out, sel) = run(text, &nest(text, &parse(text), &(7..7)).expect("an edit"));
    assert_eq!(out, "- a\n  - b\n    more");
    assert_eq!(sel, 9..9);
    let numbered = "8. a\n9. b\n10. c";
    assert_eq!(run(numbered, &nest(numbered, &parse(numbered), &(14..14)).expect("an edit")).0, "8. a\n9. b\n    10. c", "the widest number plus two");
    assert!(nest(text, &parse(text), &(3..3)).is_none(), "the first item has nothing above it");
    assert!(nest("plain", &parse("plain"), &(2..2)).is_none());
}

#[test]
fn shift_tab_lifts_a_nested_item_out_by_one_level() {
    let text = "- a\n  - b\n    more";
    let (out, sel) = run(text, &lift(text, &parse(text), &(9..9)).expect("an edit"));
    assert_eq!(out, "- a\n- b\n  more");
    assert_eq!(sel, 7..7);
    assert!(lift("- a\n- b", &parse("- a\n- b"), &(7..7)).is_none(), "a top-level item stays");
}

#[test]
fn shifting_the_tree_moves_ranges_past_the_edit_and_stretches_the_edited_one() {
    let text = "one\n\n**two**";
    let mut blocks = parse(text);
    shift(&mut blocks, &(3..3), 2);
    assert_eq!(blocks[0].range, 0..5, "typing at a block's end stretches it");
    assert_eq!(blocks[1].range, 7..14);
    assert_eq!(blocks[1].inlines[0].marks, vec![7..9, 12..14]);
    let mut blocks = parse(text);
    shift(&mut blocks, &(1..6), 0);
    assert_eq!(blocks[0].range, 0..1);
    assert_eq!(blocks[1].range, 1..7);
}

#[test]
fn a_run_of_typing_undoes_in_one_step_and_restores_the_caret() {
    let mut text = String::from("ab");
    let mut history = History::default();
    let mut caret = 1..1;
    for c in ["x", "y", "z"] {
        let edit = replace(&caret, c);
        history.record(&text, &edit, &caret);
        text = edit.apply(&text);
        caret = edit.selection.clone();
    }
    let enter_edit = replace(&caret, "\n\n");
    history.record(&text, &enter_edit, &caret);
    text = enter_edit.apply(&text);
    assert_eq!(text, "axyz\n\nb");
    let undo = history.undo().expect("a step");
    text = undo.apply(&text);
    assert_eq!((text.as_str(), undo.selection.clone()), ("axyzb", 4..4));
    let undo = history.undo().expect("a step");
    text = undo.apply(&text);
    assert_eq!((text.as_str(), undo.selection.clone()), ("ab", 1..1), "the three letters went as one step");
    assert!(!history.can_undo());
    let redo = history.redo().expect("a step");
    text = redo.apply(&text);
    assert_eq!((text.as_str(), redo.selection.clone()), ("axyzb", 4..4));
    assert!(history.can_redo());
    assert!(is_typing(&replace(&(1..1), "q")) && !is_typing(&replace(&(1..2), "q")) && !is_typing(&replace(&(1..1), "\n")));
}

#[derive(Debug, Clone)]
enum Op {
    Type(String),
    Back,
    Delete,
    Select(usize, usize),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        prop::sample::select(vec!["a", "é", "*", "\n", " ", "🇫🇷", "e\u{301}", "#"]).prop_map(|s| Op::Type(s.to_owned())),
        Just(Op::Back),
        Just(Op::Delete),
        (0usize..64, 0usize..64).prop_map(|(a, b)| Op::Select(a, b)),
    ]
}

fn snap(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

proptest! {
    #![proptest_config(Config { cases: 300, rng_seed: RngSeed::Fixed(20261222), ..Config::default() })]
    #[test]
    fn edits_equal_the_same_edits_on_a_plain_string(ops in prop::collection::vec(op(), 0..40)) {
        let mut text = String::from("start *em* end");
        let mut plain = text.clone();
        let mut sel = 0..0;
        let mut history = History::default();
        let mut snapshots = vec![text.clone()];
        for op in ops {
            let edit = match op {
                Op::Type(s) => Some(replace(&sel, &s)),
                Op::Back => backspace(&text, &parse(&text), &sel),
                Op::Delete => delete_forward(&text, &sel),
                Op::Select(a, b) => {
                    sel = snap(&text, a)..snap(&text, b);
                    None
                }
            };
            if let Some(edit) = edit {
                let r = edit.range.clone();
                plain.replace_range(r, &edit.text);
                history.record(&text, &edit, &sel);
                text = edit.apply(&text);
                sel = edit.selection.clone();
                snapshots.push(text.clone());
                prop_assert_eq!(&text, &plain);
                prop_assert!(text.is_char_boundary(sel.start) && text.is_char_boundary(sel.end));
            }
        }
        while let Some(undo) = history.undo() {
            text = undo.apply(&text);
            prop_assert!(snapshots.contains(&text), "undo lands on a text the note had");
        }
        prop_assert_eq!(text, "start *em* end");
    }
}

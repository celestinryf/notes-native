use std::ops::Range;

use notes_core::live_marks::{Shown, escape_span, inside, line_around, shown, shows_whole_source, touches};
use notes_core::markdown::{Block, BlockKind, Inline, InlineKind, parse};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn at(text: &str, caret: usize) -> Shown {
    shown(text, &parse(text), &(caret..caret))
}

fn marks(text: &str, selection: Range<usize>) -> Vec<&str> {
    let mut found = shown(text, &parse(text), &selection).marks;
    found.sort_by_key(|r| r.start);
    found.into_iter().map(|r| &text[r]).collect()
}

const NOTE: &str = "# Head **b**\n\npara *em* `c` [l](u) [[w]]\n";

#[test]
fn inline_marks_show_while_the_caret_touches_the_span_edges_included() {
    assert!(at(NOTE, 16).marks.is_empty(), "away from every span nothing shows");
    assert_eq!(marks(NOTE, 21..21), ["*", "*"], "inside the emphasis");
    assert_eq!(marks(NOTE, 19..19), ["*", "*"], "at the left edge");
    assert_eq!(marks(NOTE, 23..23), ["*", "*"], "at the right edge");
    assert_eq!(marks(NOTE, 24..24), ["`", "`"]);
    assert_eq!(marks(NOTE, 27..27), ["`", "`"], "the right edge of the code span");
    assert_eq!(marks(NOTE, 31..31), ["[", "](u)"], "a link shows its brackets and target");
    assert_eq!(marks(NOTE, 37..37), ["[[", "]]"], "a wiki link");
    assert_eq!(marks("*a*`b`", 3..3), ["*", "*", "`", "`"], "where one span ends and the next starts, both show");
}

#[test]
fn a_selection_across_two_spans_shows_both() {
    assert_eq!(marks(NOTE, 21..30), ["*", "*", "`", "`", "[", "](u)"]);
    assert_eq!(marks(NOTE, Range { start: 30, end: 21 }), marks(NOTE, 21..30), "a backwards selection is the same");
}

#[test]
fn nested_spans_show_every_level_the_caret_touches() {
    let text = "**a [l](u) b**";
    assert_eq!(marks(text, 6..6), ["**", "[", "](u)", "**"]);
    assert_eq!(marks(text, 2..2), ["**", "**"], "the inner link stays hidden when the caret is not on it");
}

#[test]
fn heading_marks_show_while_the_caret_is_on_its_line() {
    assert!(marks(NOTE, 4..4).contains(&"# "));
    assert!(marks(NOTE, 0..0).contains(&"# "));
    assert!(!marks(NOTE, 14..14).contains(&"# "), "the next paragraph");
    assert_eq!(marks("x\n\n## T ##\n", 7..7), ["## ", " ##"]);
}

#[test]
fn quote_markers_show_per_line() {
    let text = "> q1\n> q2\n";
    assert_eq!(marks(text, 3..3), ["> "]);
    assert_eq!(at(text, 3).marks, vec![0..2]);
    assert_eq!(at(text, 8).marks, vec![5..7]);
    assert_eq!(at(text, 2).marks, vec![0..2]);
}

fn at_range(text: &str, selection: Range<usize>) -> Shown {
    shown(text, &parse(text), &selection)
}

#[test]
fn list_markers_show_only_while_the_caret_is_inside_them() {
    let text = "- a\n- [ ] t\n1. x\n";
    assert!(at(text, 0).marks.is_empty(), "before the bullet");
    assert_eq!(at(text, 1).marks, vec![0..2], "inside the bullet");
    assert!(at(text, 2).marks.is_empty(), "at the text start the bullet stays drawn");
    assert_eq!(at(text, 7).marks, vec![6..9], "inside the task box only the box shows");
    assert_eq!(at(text, 13).marks, vec![12..15], "inside a number");
    assert_eq!(at_range(text, 1..7).marks, vec![0..2, 4..6, 6..9], "a selection over markers shows them");
}

#[test]
fn code_fences_show_while_the_caret_is_in_the_block() {
    let text = "```js\nx\n```\n\nafter\n";
    assert_eq!(marks(text, 6..6), ["```js", "```"]);
    assert_eq!(marks(text, 11..11), ["```js", "```"], "at the block's end");
    assert!(marks(text, 14..14).is_empty());
}

#[test]
fn tables_display_math_raw_html_and_rules_show_whole_while_the_caret_is_inside() {
    let table = "| a | **b** |\n|---|---|\n| 1 | 2 |\n";
    let s = at(table, 7);
    assert_eq!(s.source, vec![0..table.trim_end().len()], "the whole table shows as source");
    assert!(s.marks.is_empty(), "a table's own spans need nothing more");
    assert!(at(&format!("x\n\n{table}"), 0).source.is_empty());
    for text in ["$$\nx\n$$\n", "<div>\nhi\n</div>\n", "---\n"] {
        let blocks = parse(text);
        assert!(shows_whole_source(&blocks[0].kind), "{text:?}");
        assert_eq!(at(text, 1).source, vec![blocks[0].range.clone()], "{text:?}");
        assert!(at(&format!("p\n\n{text}"), 0).source.is_empty(), "{text:?}");
    }
}

#[test]
fn an_escape_shows_its_backslash_while_the_caret_touches_it() {
    let text = "a\\*b\\\nc";
    assert!(at(text, 0).marks.is_empty());
    assert_eq!(at(text, 2).marks, vec![1..2]);
    assert_eq!(at(text, 5).marks, vec![4..5], "a backslash line break");
    assert_eq!(escape_span(text, &(1..2)), 1..3);
}

#[test]
fn the_helpers_follow_their_edges() {
    assert!(touches(&(2..4), &(4..4)) && touches(&(2..4), &(2..2)) && !touches(&(2..4), &(5..5)));
    assert!(inside(&(2..4), &(3..3)) && !inside(&(2..4), &(2..2)) && !inside(&(2..4), &(4..4)));
    assert!(inside(&(2..4), &(0..3)) && !inside(&(2..4), &(4..6)));
    assert_eq!(line_around("ab\ncd\n", 4), 3..5);
    assert_eq!(line_around("ab", 2), 0..2);
}

struct Owner {
    range: Range<usize>,
    marks: Vec<Range<usize>>,
    rule: Rule,
}

#[derive(Clone, Copy, PartialEq)]
enum Rule {
    Touch,
    Inside,
    Line,
    Escape,
}

fn owners(text: &str, blocks: &[Block], out: &mut Vec<Owner>, whole: &mut Vec<Range<usize>>) {
    fn inlines(text: &str, list: &[Inline], out: &mut Vec<Owner>) {
        for i in list {
            match i.kind {
                InlineKind::Text { .. } => {
                    for m in &i.marks {
                        out.push(Owner { range: escape_span(text, m), marks: vec![m.clone()], rule: Rule::Escape });
                    }
                }
                _ => out.push(Owner { range: i.range.clone(), marks: i.marks.clone(), rule: Rule::Touch }),
            }
            inlines(text, &i.children, out);
        }
    }
    for b in blocks {
        if shows_whole_source(&b.kind) {
            whole.push(b.range.clone());
        }
        match b.kind {
            BlockKind::Heading { .. } | BlockKind::CodeFence { .. } => out.push(Owner { range: b.range.clone(), marks: b.marks.clone(), rule: Rule::Touch }),
            BlockKind::Quote => {
                for m in &b.marks {
                    out.push(Owner { range: line_around(text, m.start), marks: vec![m.clone()], rule: Rule::Line });
                }
            }
            BlockKind::ListItem { .. } => {
                for m in &b.marks {
                    out.push(Owner { range: m.clone(), marks: vec![m.clone()], rule: Rule::Inside });
                }
            }
            _ => {}
        }
        inlines(text, &b.inlines, out);
        owners(text, &b.children, out, whole);
    }
}

const PIECES: [&str; 22] = [
    "word",
    " ",
    "**bold**",
    "*em*",
    "_u_",
    "~~s~~",
    "`code`",
    "[l](u)",
    "[[Note]]",
    "\\*",
    "\n",
    "\n\n",
    "# ",
    "> ",
    "- ",
    "1. ",
    "- [ ] ",
    "```\nx\n```\n",
    "| a | b |\n|---|---|\n| 1 | 2 |\n",
    "$$\nm\n$$\n",
    "  ",
    "é",
];

proptest! {
    #![proptest_config(Config { cases: 400, rng_seed: RngSeed::Fixed(20261222), ..Config::default() })]
    #[test]
    fn every_shown_mark_belongs_to_the_carets_span_and_every_touched_span_shows_its_marks(parts in prop::collection::vec(0..PIECES.len(), 0..24), pick in 0usize..10_000) {
        let text: String = parts.iter().map(|&i| PIECES[i]).collect();
        let caret = if text.is_empty() { 0 } else { pick % (text.len() + 1) };
        prop_assume!(text.is_char_boundary(caret));
        let blocks = parse(&text);
        let found = shown(&text, &blocks, &(caret..caret));
        let mut all = Vec::new();
        let mut whole = Vec::new();
        owners(&text, &blocks, &mut all, &mut whole);
        let here = caret..caret;
        let hidden_by_source = |r: &Range<usize>| whole.iter().any(|w| w.start <= r.start && r.end <= w.end && touches(w, &here));
        for mark in &found.marks {
            let owned = all.iter().any(|o| o.marks.contains(mark) && match o.rule {
                Rule::Touch | Rule::Line | Rule::Escape => touches(&o.range, &here),
                Rule::Inside => inside(&o.range, &here),
            });
            prop_assert!(owned, "{mark:?} shows in {text:?} at {caret} without the caret on its span");
        }
        for o in &all {
            let on = match o.rule {
                Rule::Touch | Rule::Line | Rule::Escape => touches(&o.range, &here),
                Rule::Inside => inside(&o.range, &here),
            };
            if on && !hidden_by_source(&o.range) {
                for m in &o.marks {
                    prop_assert!(found.marks.contains(m), "{m:?} of the caret's span stays hidden in {text:?} at {caret}");
                }
            }
        }
        for w in &whole {
            prop_assert_eq!(found.source.contains(w), touches(w, &here));
        }
    }
}
